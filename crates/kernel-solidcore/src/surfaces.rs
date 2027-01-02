//! Surface bodies (open shells) and the operations that turn them into solids: Patch (a face
//! filling a closed loop of edges — planar, or B-spline patches for a loop that is not — or a
//! planar sketch region), Stitch (surfaces sharing edges sewn into one body, a solid when they
//! close), Thicken (a surface offset along its normals into a solid), copying, removing, turning
//! over and taking apart faces of a body, extending a planar surface, and sheets swept from sketch
//! curves (surface extrude, revolve, sweep and loft).
//!
//! Everything works on the body's schema 4 record. Taking faces out of a body, turning them over
//! and making a flat face are exact on the record ([`Parts`] puts any set of faces, edges and
//! vertices into a record's canonical order). Sweeps, stitching and offsets are SMLib's: each piece
//! of a sheet goes to SMLib on its own (a chain of a sweep, a column of a loft, a face of an
//! offset), the pieces' records are joined, and where pieces share edges SMLib stitches them.
//!
//! History is exact. A face taken from a body is that face (Kept), its edges the body's; a sheet's
//! wall comes from the profile segments its edges in the start plane lie along; a stitched or
//! offset face carries the tag of the face it was made from through SMLib.

use cad_geom::det::DetMath;
use cad_geom::near_points::NearPoints;
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

use solidcore_ops::eval_curve::ExactCurve;
use solidcore_record::brep::{self as b, Brep, Curve2};
use solidcore_record::{Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::bspline::{HPoint, NurbsSurface};
use solidcraft_kernel_api::refusals::NoCroppedSlab;

use crate::body::Body;
use crate::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History};
use crate::loft_shape::{self, LoftPoint, LoftShape, LoftShown, Pins};
use crate::{FurtherSide, KernelError, OffsetKeptApart, OtherThere, Result, ShortSides, record};

impl Body {
    /// A surface body: some shell does not close (an edge bounds a face on one side only),
    /// or the body encloses no material region (a closed all-void shell).
    pub fn is_surface(&self) -> bool {
        if let Some(sheet) = self.held_body().and_then(|h| h.is_sheet()) {
            return sheet;
        }
        // Topology only: a placed copy answers from its part's record without moving its own.
        let topo = self.record.topology();
        !self.is_mesh() && (topo.edges.iter().any(|e| e.uses.len() == 1) || topo.material_regions().is_empty())
    }

    /// A copy of a closed body whose non-infinite regions are marked void so STEP and IGES
    /// export it as a closed surface rather than a solid, keeping colour, paint and material.
    /// Returns a shallow clone when the body is already a surface.
    pub fn as_closed_surface(&self) -> Result<Body> {
        if self.is_surface() {
            return Ok(self.clone());
        }
        let mut record = self.try_record()?.clone();
        for reg in record.regions.iter_mut().skip(1) {
            reg.void = true;
        }
        Ok(Body::from_record(record)?.with_color(self.color()).with_paint(self.paint().cloned()).with_material(self.material().cloned()))
    }

    /// The number of open boundary edges, read from exact topology. A face's periodic seam
    /// is used twice and is not open. Mesh bodies and topology the kernel cannot read are errors.
    pub fn open_edge_count(&self) -> Result<usize> {
        self.require_brep("open boundary edges")?;
        let form = self.ops_body().ok_or_else(|| failed("open boundary edges: the body's topology could not be read"))?;
        let (body, _) = &*form;
        solidcore_ops::stitch::open_edges(body).map(|edges| edges.len()).map_err(|e| failed(format!("open boundary edges: {e}")))
    }

    /// The edges of the body, as [`stitch`] made it at `tol`, that lie whole along an edge two
    /// other faces share: where a third face, or a further pair, meets two already sewn, which an
    /// edge of at most two faces leaves apart ([`solidcore_ops::stitch::edges_on_shared_edges`],
    /// proved within the edges' tolerances and, for a free edge, `tol`, the distance the stitch
    /// paired edges at ([`stitch_distance`] of the bodies sewn). For a `tol` that is not positive
    /// it is the working tolerance of this whole body, which can be more. Record edge indices,
    /// ascending.
    ///
    /// # Errors
    /// [`KernelError::Failed`] for a mesh body and the kernel's failure; [`KernelError::Stopped`]
    /// where the work was stopped.
    pub fn edges_on_shared_edges(&self, tol: f64) -> Result<Vec<usize>> {
        Ok(self.shared_edges_lain_on(tol)?.into_iter().map(|on| on.edge).collect())
    }

    /// [`Body::edges_on_shared_edges`], each with the shared edge it lies along.
    fn shared_edges_lain_on(&self, tol: f64) -> Result<Vec<solidcore_ops::stitch::EdgeOnShared>> {
        const WHAT: &str = "edges on shared edges";
        let form = self.ops_body_result(WHAT, || failed(format!("{WHAT}: a mesh body has none")))?;
        let (body, order) = &*form;
        crate::watch::under_stop(|| solidcore_ops::stitch::edges_on_shared_edges(body, order, pairing_distance(self.size(), tol)))
            .map_err(|e| crate::body::ops_failure(WHAT, e))
    }
}

fn invalid(what: impl Into<String>) -> KernelError {
    KernelError::Invalid(what.into())
}

fn failed(what: impl Into<String>) -> KernelError {
    KernelError::Failed(what.into())
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn a3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn index(i: usize) -> Result<u32> {
    u32::try_from(i).map_err(|_| KernelError::TooLarge("a record index".into()))
}

// ---- Records of faces -------------------------------------------------------------------

/// Faces, edges and vertices to be put into one record: each face with whether its shell uses it
/// along its surface's natural normal, its loops naming `edges` and `vertices` by position here.
/// Edges' `uses` are ignored ([`Parts::canonical`] works them out).
#[derive(Clone, Debug, Default)]
pub(crate) struct Parts {
    pub tolerance: f64,
    pub vertices: Vec<b::Vertex>,
    pub edges: Vec<b::Edge>,
    pub faces: Vec<(b::Face, bool)>,
    /// The part faces built with "Certify geometry" off and not proved ([`Body::unchecked_faces`]):
    /// a copy of such a face is as unproved as the face, and a reader that isn't told so refuses
    /// its sampled bound (#38550).
    pub unchecked: Vec<usize>,
}

/// A record made by [`Parts::canonical`], with where each of its faces and edges came from
/// (`faces[i]`: the part face of record face i; `edges` likewise). Parts no face uses are left out.
pub(crate) struct Canonical {
    pub brep: Brep,
    pub faces: Vec<usize>,
    pub edges: Vec<usize>,
    /// The record faces whose part face is unproved ([`Parts::unchecked`]), ascending.
    pub unchecked: Vec<usize>,
}

impl Canonical {
    /// The record as a body, its unproved faces marked.
    fn body(&self) -> Result<Body> {
        Body::from_smlib_record_unchecked(self.brep.clone(), self.unchecked.clone())
    }
}

/// Where the parts of each record [`Parts::joined`] took begin: faces, edges, vertices.
type Offsets = Vec<[usize; 3]>;

/// The record (by index) and its own index of a part numbered by `offsets` (`kind` 0 for faces, 1
/// for edges). The offsets never decrease, so the last one at or before the part is searched for.
fn owner(offsets: &Offsets, part: usize, kind: usize) -> Option<(usize, usize)> {
    let k = offsets.partition_point(|o| o[kind] <= part).checked_sub(1)?;
    Some((k, part - offsets.get(k)?[kind]))
}

impl Parts {
    /// Every face of `records` in one set of parts, each record's faces, edges and vertices after
    /// the ones before it.
    pub(crate) fn joined(records: &[&Brep]) -> Result<(Parts, Offsets)> {
        let mut parts = Parts { tolerance: records.iter().map(|r| r.tolerance).fold(0.0, f64::max), ..Parts::default() };
        let mut offsets = Vec::with_capacity(records.len());
        for r in records {
            offsets.push([parts.faces.len(), parts.edges.len(), parts.vertices.len()]);
            let faces: Vec<(usize, bool)> = (0..r.faces.len()).map(|f| (f, false)).collect();
            parts.add(r, &faces)?;
        }
        Ok((parts, offsets))
    }

    /// The faces `picked` of `r` (each with whether to turn it over), on `r`'s own edges and
    /// vertices.
    pub(crate) fn of(r: &Brep, picked: &[(usize, bool)]) -> Result<Parts> {
        let mut parts = Parts { tolerance: r.tolerance, ..Parts::default() };
        parts.add(r, picked)?;
        Ok(parts)
    }

    /// [`Parts::of`] the body `body` whose record is `r`, its unproved faces marked.
    pub fn of_body(body: &Body, r: &Brep, picked: &[(usize, bool)]) -> Result<Parts> {
        let mut parts = Parts::of(r, picked)?;
        let unchecked = body.unchecked_faces();
        parts.unchecked = picked.iter().enumerate().filter(|(_, (f, _))| unchecked.contains(f)).map(|(part, _)| part).collect();
        Ok(parts)
    }

    /// These parts, [`Parts::joined`] from records whose unproved faces are `unchecked`, record by
    /// record.
    fn with_unchecked(mut self, offsets: &Offsets, unchecked: &[Vec<usize>]) -> Parts {
        self.unchecked = offsets.iter().zip(unchecked).flat_map(|([first, ..], faces)| faces.iter().map(move |f| first + f)).collect();
        self
    }

    /// Adds the faces `picked` of `r` with all of `r`'s edges and vertices, after the ones here.
    fn add(&mut self, r: &Brep, picked: &[(usize, bool)]) -> Result<()> {
        let (e0, v0) = (self.edges.len(), self.vertices.len());
        let sides = face_sides(r);
        let shift = |i: u32, by: usize| index(i as usize + by);
        self.vertices.extend(r.vertices.iter().cloned());
        for e in &r.edges {
            let vertices = [shift(e.vertices[0], v0)?, shift(e.vertices[1], v0)?];
            self.edges.push(b::Edge { vertices, uses: Vec::new(), ..e.clone() });
        }
        for &(f, turn) in picked {
            let face = r.faces.get(f).ok_or_else(|| invalid(format!("no face {f}")))?;
            let forward = sides.get(f).copied().unwrap_or(true) != turn;
            let loops = face
                .loops
                .iter()
                .map(|l| {
                    Ok(match l {
                        b::Loop::Edges { edges } => b::Loop::Edges {
                            edges: edges.iter().map(|u| Ok(b::OrientedEdge { edge: shift(u.edge, e0)?, ..u.clone() })).collect::<Result<_>>()?,
                        },
                        b::Loop::Vertex { vertex } => b::Loop::Vertex { vertex: shift(*vertex, v0)? },
                    })
                })
                .collect::<Result<_>>()?;
            self.faces.push((b::Face { loops, ..face.clone() }, forward));
        }
        Ok(())
    }

    /// The edges a face's loops use, in order.
    fn uses_of(f: &b::Face) -> impl Iterator<Item = u32> + '_ {
        f.loops.iter().flat_map(|l| match l {
            b::Loop::Edges { edges } => edges.iter().map(|u| u.edge).collect::<Vec<_>>(),
            b::Loop::Vertex { .. } => Vec::new(),
        })
    }

    /// The faces in shells: faces joined by an edge are in one shell, shells in the order of their
    /// first face, each shell's faces in part order.
    fn shells(&self) -> Result<Vec<Vec<usize>>> {
        let n = self.faces.len();
        let mut root: Vec<usize> = (0..n).collect();
        let find = |root: &[usize], mut i: usize| {
            while let Some(&g) = root.get(i).filter(|g| **g != i) {
                i = g;
            }
            i
        };
        let mut first: Vec<Option<usize>> = vec![None; self.edges.len()];
        for (fi, (f, _)) in self.faces.iter().enumerate() {
            for e in Parts::uses_of(f) {
                let slot = first.get_mut(e as usize).ok_or_else(|| invalid("an edge reference"))?;
                match *slot {
                    None => *slot = Some(fi),
                    Some(other) => {
                        let (a, c) = (find(&root, other), find(&root, fi));
                        if let Some(g) = root.get_mut(a.max(c)) {
                            *g = a.min(c);
                        }
                    }
                }
            }
        }
        let mut shells: Vec<Vec<usize>> = Vec::new();
        let mut shell_of: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        for fi in 0..n {
            let s = *shell_of.entry(find(&root, fi)).or_insert_with(|| {
                shells.push(Vec::new());
                shells.len() - 1
            });
            if let Some(list) = shells.get_mut(s) {
                list.push(fi);
            }
        }
        Ok(shells)
    }

    /// The parts opened along `opened` (edges here, each used two or more times): every use of
    /// such an edge after its first gets an edge of its own, a copy of it (the use keeps its
    /// pcurve); then each end vertex of an opened edge gets a vertex of its own for each fan of
    /// corners the opening leaves apart. Corners still joined round the vertex through an edge,
    /// and corners that were apart before (a vertex the faces only touched at), keep it. For each
    /// edge here after it: the edge it is, or was copied from.
    fn open(&mut self, opened: &[usize]) -> Result<Vec<usize>> {
        let mut source: Vec<usize> = (0..self.edges.len()).collect();
        let mut met = vec![false; self.edges.len()];
        let mut cut = vec![false; self.edges.len()];
        for &e in opened {
            if let Some(c) = cut.get_mut(e) {
                *c = true;
            }
        }
        let Parts { faces, edges, vertices, .. } = self;
        for (f, _) in faces.iter_mut() {
            for l in &mut f.loops {
                let b::Loop::Edges { edges: uses } = l else { continue };
                for u in uses {
                    let e = u.edge as usize;
                    if !cut.get(e).copied().unwrap_or(false) {
                        continue;
                    }
                    let first = met.get_mut(e).ok_or_else(|| invalid("an edge reference"))?;
                    if !*first {
                        *first = true;
                        continue;
                    }
                    let copy = edges.get(e).cloned().ok_or_else(|| invalid("an edge reference"))?;
                    u.edge = index(edges.len())?;
                    edges.push(copy);
                    source.push(e);
                }
            }
        }
        // Each end of each edge is a node (2 e + k: end k of edge e, at its `vertices[k]`). A corner
        // joins the end of a use to the start of the next use round its loop. `apart` joins the
        // corners alone, `before` also each copy's ends to its source's: the fans as they were.
        let mut apart: Vec<usize> = (0..2 * edges.len()).collect();
        let mut before = apart.clone();
        for (e, &s) in source.iter().enumerate().filter(|(e, s)| e != *s) {
            join(&mut before, 2 * e, 2 * s);
            join(&mut before, 2 * e + 1, 2 * s + 1);
        }
        let mut used = vec![false; edges.len()];
        for (f, _) in faces.iter() {
            for l in &f.loops {
                let b::Loop::Edges { edges: uses } = l else { continue };
                for (u, next) in uses.iter().zip(uses.iter().cycle().skip(1)) {
                    // A use runs from end 0 to end 1 of its edge forward, from end 1 to end 0 back.
                    let head = 2 * u.edge as usize + usize::from(u.forward);
                    let tail = 2 * next.edge as usize + usize::from(!next.forward);
                    join(&mut apart, head, tail);
                    join(&mut before, head, tail);
                    if let Some(x) = used.get_mut(u.edge as usize) {
                        *x = true;
                    }
                }
            }
        }
        let mut ends: Vec<u32> = opened.iter().filter_map(|&e| edges.get(e)).flat_map(|e| e.vertices).collect();
        ends.sort_unstable();
        ends.dedup();
        for v in ends {
            // The nodes at `v`, each fan (by `apart`) in the order of its first node.
            let mut fans: Vec<(usize, usize, Vec<usize>)> = Vec::new();
            for (e, edge) in edges.iter().enumerate().filter(|(e, _)| used.get(*e).copied().unwrap_or(false)) {
                for (k, w) in edge.vertices.iter().enumerate() {
                    if *w != v {
                        continue;
                    }
                    let node = 2 * e + k;
                    let fan = root(&mut apart, node);
                    match fans.iter_mut().find(|(r, ..)| *r == fan) {
                        Some((.., nodes)) => nodes.push(node),
                        None => fans.push((fan, root(&mut before, node), vec![node])),
                    }
                }
            }
            // The first fan of each fan as it was keeps the vertex; the others take a copy each.
            let mut kept: Vec<usize> = Vec::new();
            for (_, was, nodes) in fans {
                if !kept.contains(&was) {
                    kept.push(was);
                    continue;
                }
                let copy = vertices.get(v as usize).cloned().ok_or_else(|| invalid("a vertex reference"))?;
                let w = index(vertices.len())?;
                vertices.push(copy);
                for node in nodes {
                    if let Some(end) = edges.get_mut(node / 2).and_then(|e| e.vertices.get_mut(node % 2)) {
                        *end = w;
                    }
                }
            }
        }
        Ok(source)
    }

    /// The parts as one record in canonical order (docs/native-brep.md, "Canonical order"): shells
    /// as [`Parts::shells`] groups them, a closed shell enclosing a region of its own; edges in
    /// first appearance walking faces, loops and uses (backwards on a face used against its
    /// natural normal), each edge's uses in that order; vertices in first appearance walking
    /// edges, then vertex loops.
    pub(crate) fn canonical(&self) -> Result<Canonical> {
        if self.faces.is_empty() {
            return Err(invalid("no faces"));
        }
        let shells = self.shells()?;
        // The record as the parts stand (shell k as `shells` groups it), then in canonical order.
        let mut regions = vec![b::Region { shells: Vec::new(), void: false }];
        let mut shell_records = Vec::with_capacity(shells.len());
        for (s, members) in shells.iter().enumerate() {
            let mut count: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
            let mut list = Vec::with_capacity(members.len());
            for &fi in members {
                let (f, forward) = self.faces.get(fi).ok_or_else(|| invalid("a face reference"))?;
                for e in Parts::uses_of(f) {
                    *count.entry(e).or_default() += 1;
                }
                list.push(b::OrientedFace { face: index(fi)?, forward: *forward });
            }
            shell_records.push(b::Shell::Faces { faces: list, wires: Vec::new() });
            let s = index(s)?;
            if let Some(infinite) = regions.first_mut() {
                infinite.shells.push(s);
            }
            if count.values().all(|c| *c >= 2) {
                regions.push(b::Region { shells: vec![s], void: false });
            }
        }
        let loose = Brep {
            version: b::VERSION,
            tolerance: self.tolerance,
            regions,
            shells: shell_records,
            faces: self.faces.iter().map(|(f, _)| f.clone()).collect(),
            edges: self.edges.iter().map(|e| b::Edge { uses: Vec::new(), ..e.clone() }).collect(),
            vertices: self.vertices.clone(),
        };
        let part = loose.canonical().map_err(|e| failed(format!("faces into a record: {e}")))?;
        let faces: Vec<usize> = part.faces.iter().map(|f| *f as usize).collect();
        Ok(Canonical {
            brep: part.brep,
            unchecked: unchecked_among(&faces, &self.unchecked),
            faces,
            edges: part.edges.iter().map(|e| *e as usize).collect(),
        })
    }
}

/// The faces whose source, `sources[face]`, is one of `unchecked`, ascending.
fn unchecked_among(sources: &[usize], unchecked: &[usize]) -> Vec<usize> {
    if unchecked.is_empty() {
        return Vec::new();
    }
    let unchecked: BTreeSet<usize> = unchecked.iter().copied().collect();
    sources.iter().enumerate().filter(|(_, source)| unchecked.contains(source)).map(|(face, _)| face).collect()
}

/// Whether each face of `r` is used along its surface's natural normal (by its first oriented
/// face).
pub(crate) fn face_sides(r: &Brep) -> Vec<bool> {
    let mut side = vec![None; r.faces.len()];
    for s in &r.shells {
        if let b::Shell::Faces { faces, .. } = s {
            for f in faces {
                if let Some(slot) = side.get_mut(f.face as usize) {
                    slot.get_or_insert(f.forward);
                }
            }
        }
    }
    side.into_iter().map(|s| s.unwrap_or(true)).collect()
}

/// Face `f` with its surface's u and v swapped (a spline's net the other way round, its box and
/// pcurves swapped to match): the same points in the same edges, the surface's natural normal the
/// other way, so the loops, which run by it, run the other way round. It is what SMLib does to a face
/// an open sheet uses against its surface (`SmFace::SwapUV`), number for number, and undoes it.
/// `None` for a face on any other surface than a spline.
pub(crate) fn uv_swapped(f: &b::Face) -> Option<b::Face> {
    fn across<T: Copy>(net: &[Vec<T>]) -> Option<Vec<Vec<T>>> {
        let columns = net.first()?.len();
        (0..columns).map(|j| net.iter().map(|row| row.get(j).copied()).collect()).collect()
    }
    let surface = match &f.surface {
        b::Surface::Spline { u_knots, v_knots, points } => {
            b::Surface::Spline { u_knots: v_knots.clone(), v_knots: u_knots.clone(), points: across(points)? }
        }
        b::Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
            b::Surface::RationalSpline { u_knots: v_knots.clone(), v_knots: u_knots.clone(), homogeneous: across(homogeneous)? }
        }
        _ => return None,
    };
    if f.nurbs.is_some() {
        return None;
    }
    let mut loops = f.loops.clone();
    for l in &mut loops {
        let b::Loop::Edges { edges } = l else { continue };
        edges.reverse();
        for e in edges {
            e.forward = !e.forward;
            match &mut *e.pcurve {
                Curve2::Spline { points, .. } => points.iter_mut().for_each(|p| p.swap(0, 1)),
                Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter_mut().for_each(|p| p.swap(0, 1)),
            }
        }
    }
    let [u, v] = f.domain;
    Some(b::Face { surface, nurbs: None, domain: [v, u], loops })
}

/// The history of a record over `operands` operands: its faces' `faces`, each edge's origins as
/// `edge` gives them (from the edge's index, the faces it bounds, ascending, and `faces`).
fn record_history(r: &Brep, operands: usize, faces: Vec<FaceProv>, edge: impl Fn(usize, &[usize], &[FaceProv]) -> Vec<EdgeOrigin>) -> History {
    let between = r.edges.iter().map(|e| e.uses.iter().map(|u| u.face as usize).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>());
    let edges = between.enumerate().map(|(i, between)| EdgeProv { origins: edge(i, &between, &faces), faces: between }).collect();
    History { operands, faces, edges }
}

/// The parameter box of a face's loops: the box of its pcurves' control points (each pcurve lies
/// within its control polygon).
pub(crate) fn uv_box(loops: &[b::Loop]) -> Option<[[f64; 2]; 2]> {
    let mut bx = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for l in loops {
        let b::Loop::Edges { edges } = l else { continue };
        for u in edges {
            let pts: Vec<[f64; 2]> = match &*u.pcurve {
                Curve2::Spline { points, .. } => points.clone(),
                Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
            };
            for p in pts {
                for (d, x) in bx.iter_mut().zip(p) {
                    d[0] = d[0].min(x);
                    d[1] = d[1].max(x);
                }
            }
        }
    }
    bx.iter().all(|d| d[0].is_finite() && d[1] > d[0]).then_some(bx)
}

/// A body of a record this module built, and whether it numbers its faces and edges as the
/// record does (so a history in the record's order is the body's): the record is the body's own.
fn record_body(r: &Brep) -> Result<(Body, bool)> {
    Ok((Body::from_record(r.clone())?, true))
}

/// A morph's options, the interface's.
pub use solidcraft_kernel_api::op_values::{MorphMapMode, MorphOptions, MorphProjection};

/// kernel-api's morph options as solidcore's morph takes them.
fn ops_morph(o: &MorphOptions) -> solidcore_ops::morph::MorphOptions {
    use solidcore_ops::morph as m;
    m::MorphOptions {
        projection: match o.projection {
            MorphProjection::Normal => m::MorphProjection::Normal,
            MorphProjection::Direction(d) => m::MorphProjection::Direction(d),
        },
        map_mode: match o.map_mode {
            MorphMapMode::NormalToNormal => m::MorphMapMode::NormalToNormal,
            MorphMapMode::Translate => m::MorphMapMode::Translate,
        },
        scale: o.scale,
        flip_u: o.flip_u,
        flip_v: o.flip_v,
        swap_uv: o.swap_uv,
        tolerance: o.tolerance,
        faces: o.faces.clone(),
    }
}

/// Morph `target` by mapping `base`'s face `base_face` onto `control`'s face `control_face`
/// through [`solidcore_ops::morph::morph_by_surface`].
pub fn morph_surface(target: &Body, base: &Body, base_face: usize, control: &Body, control_face: usize, options: &MorphOptions) -> Result<Body> {
    if crate::watch::cancelled() {
        return Err(crate::watch::cancelled_error("morph"));
    }
    target.require_brep("Morph")?;
    base.require_brep("Morph base surface")?;
    control.require_brep("Morph target surface")?;
    let record = crate::guard("Morph", || {
        // Closed: the result becomes a record here and SolidCraft checks the feature's body itself
        let closed = solidcore_ops::Contract::Closed;
        solidcore_ops::morph::morph_by_surface_with(
            target.record(),
            base.record(),
            base_face,
            control.record(),
            control_face,
            &ops_morph(options),
            closed,
        )
        .map_err(|e| KernelError::Failed(format!("Morph: {e}")))
    })?;
    Body::from_record(record)
}

/// `body` with the history `h` over operands of `counts` faces and edges when its order is the
/// record's, else with none.
fn with_history(body: Body, same_order: bool, h: History, counts: &[(usize, usize)]) -> Result<Body> {
    if same_order { body.with_history_counts(h, counts) } else { Ok(body.without_history()) }
}

/// `bodies` as one body, nothing sewn: each one's faces on its own edges, and for each face its
/// place in the bodies' faces in a row. It has no history.
pub(crate) fn unsewn(bodies: &[&Body]) -> Result<(Body, Vec<usize>)> {
    let records: Vec<&Brep> = bodies.iter().map(|b| b.record()).collect();
    let unchecked: Vec<Vec<usize>> = bodies.iter().map(|b| b.unchecked_faces()).collect();
    let (parts, offsets) = Parts::joined(&records)?;
    let c = parts.with_unchecked(&offsets, &unchecked).canonical()?;
    Ok((c.body()?.without_history(), c.faces))
}

/// A surface body of the record `r` (faces another builder made) with no history.
pub(crate) fn surface_body(r: &Brep) -> Result<Body> {
    record_body(r).map(|(body, _)| body.without_history())
}

/// `body` (made by an operation on `operands`) with the history that every face and edge is new to
/// it.
pub(crate) fn all_new(body: Body, operands: &[&Body]) -> Result<Body> {
    // The operation's own record (solidcore's form of the body it made).
    let r = body.kernel_record();
    let faces = vec![record::generated(Vec::new()); r.faces.len()];
    let h = record_history(r, operands.len(), faces, |_, _, _| Vec::new());
    body.with_history_counts(h, &record::counts(operands))
}

/// The faces `picked` of `body` (its record `r`; each with whether to turn it over) as their own
/// body, each the body's face (Kept), every edge the body's. A face the body holds unproved
/// ([`Body::unchecked_faces`]) is unproved in the copy too.
pub(crate) fn taken(body: &Body, r: &Brep, picked: &[(usize, bool)]) -> Result<Body> {
    let faces: Vec<usize> = picked.iter().map(|(f, _)| *f).collect();
    kept_body(body, &Parts::of_body(body, r, picked)?, &faces, Some)
}

/// `parts` as one body made from `body`: part face i is `body`'s face `faces[i]` (Kept), and each
/// part edge the edge of `body` that `edge` gives (none: an edge with no origin). Its unproved
/// faces ([`Parts::unchecked`]) are unproved in the body too.
fn kept_body(body: &Body, parts: &Parts, faces: &[usize], edge: impl Fn(usize) -> Option<usize>) -> Result<Body> {
    let c = parts.canonical()?;
    let kept = c.faces.iter().map(|p| faces.get(*p).copied().unwrap_or(0)).map(|f| record::from_face(0, f, Change::Kept)).collect();
    let h = record_history(&c.brep, 1, kept, |e, _, _| {
        c.edges.get(e).and_then(|&p| edge(p)).map(|edge| EdgeOrigin::Edge { operand: 0, edge }).into_iter().collect()
    });
    c.body()?.with_history_counts(h, &record::counts(&[body]))
}

// ---- NURBS faces --------------------------------------------------------------------------

/// A NURBS surface as a record surface (a plain B-spline where every weight is 1).
pub(crate) fn spline_surface(n: &NurbsSurface) -> b::Surface {
    let [nu, nv] = n.count();
    let [ku, kv] = n.knots().clone();
    if n.homogeneous().iter().all(|h| h.w == 1.0) {
        let points = (0..nu).map(|i| (0..nv).map(|j| a3(n.point(i, j).xyz())).collect()).collect();
        return b::Surface::Spline { u_knots: ku, v_knots: kv, points };
    }
    let homogeneous = (0..nu).map(|i| (0..nv).map(|j| n.point(i, j)).map(|h| [h.x, h.y, h.z, h.w]).collect()).collect();
    b::Surface::RationalSpline { u_knots: ku, v_knots: kv, homogeneous }
}

/// The NURBS curve of homogeneous control points `ctrl` on `knots` as a record curve, and its
/// parameter interval.
pub(crate) fn spline_curve(ctrl: &[HPoint], knots: Vec<f64>) -> Result<(b::Curve, [f64; 2])> {
    let degree = knots.len().checked_sub(ctrl.len() + 1).filter(|d| *d >= 1).ok_or_else(|| invalid("a spline's knots"))?;
    let interval = [*knots.get(degree).ok_or_else(|| invalid("knots"))?, *knots.get(ctrl.len()).ok_or_else(|| invalid("knots"))?];
    let curve = if ctrl.iter().all(|h| h.w == 1.0) {
        b::Curve::Spline { knots, points: ctrl.iter().map(|h| a3(h.xyz())).collect() }
    } else {
        b::Curve::RationalSpline { knots, homogeneous: ctrl.iter().map(|h| [h.x, h.y, h.z, h.w]).collect() }
    };
    Ok((curve, interval))
}

/// The pcurve of an edge along a straight line of its face's parameters: from `a` at the
/// interval's start to `z` at its end.
pub(crate) fn uv_line(a: [f64; 2], z: [f64; 2], [t0, t1]: [f64; 2]) -> Curve2 {
    Curve2::Spline { knots: vec![t0, t0, t1, t1], points: vec![a, z] }
}

/// One face: the whole of the NURBS surface `n`, bounded by its four boundary curves (each the
/// boundary row or column of its net on its knots, exact for a clamped surface), as a surface
/// body with no history.
pub(crate) fn tensor_sheet(n: &NurbsSurface) -> Result<Body> {
    let [nu, nv] = n.count();
    if nu < 2 || nv < 2 {
        return Err(invalid("a face needs at least 2 x 2 control points"));
    }
    let [ku, kv] = n.knots().clone();
    let [[u0, u1], [v0, v1]] = n.domain();
    let corner = |i: usize, j: usize| n.point(i, j).project().ok_or_else(|| failed("a corner of the surface has no position"));
    let corners = [corner(0, 0)?, corner(nu - 1, 0)?, corner(nu - 1, nv - 1)?, corner(0, nv - 1)?];
    let mut parts = Parts { tolerance: tolerance_of(corners.into_iter()), ..Parts::default() };
    parts.vertices = corners.iter().map(|p| b::Vertex { point: a3(*p), tolerance: parts.tolerance }).collect();
    let row = |j: usize| (0..nu).map(|i| n.point(i, j)).collect::<Vec<_>>();
    let column = |i: usize| (0..nv).map(|j| n.point(i, j)).collect::<Vec<_>>();
    // Bottom (v0) and top (v1) run along u, left (u0) and right (u1) along v; the loop goes bottom,
    // right, top backwards, left backwards: counter-clockwise in (u, v).
    let sides = [
        (row(0), ku.clone(), [0, 1], [[u0, v0], [u1, v0]], true),
        (column(nu - 1), kv.clone(), [1, 2], [[u1, v0], [u1, v1]], true),
        (row(nv - 1), ku, [3, 2], [[u0, v1], [u1, v1]], false),
        (column(0), kv, [0, 3], [[u0, v0], [u0, v1]], false),
    ];
    let mut uses = Vec::with_capacity(4);
    for (i, (ctrl, knots, [a, z], [pa, pz], forward)) in sides.into_iter().enumerate() {
        let (curve, interval) = spline_curve(&ctrl, knots)?;
        parts.edges.push(b::Edge { nurbs: None, curve, interval, vertices: [index(a)?, index(z)?], tolerance: parts.tolerance, uses: Vec::new() });
        uses.push(b::OrientedEdge { edge: index(i)?, forward, pcurve: uv_line(pa, pz, interval).into() });
    }
    let face = b::Face { nurbs: None, surface: spline_surface(n), domain: n.domain(), loops: vec![b::Loop::Edges { edges: uses }] };
    parts.faces.push((face, true));
    surface_body(&parts.canonical()?.brep)
}

// ---- Patches ----------------------------------------------------------------------------

/// A planar surface filling a sketch region. Its history has no operands: the face is new.
pub fn patch_region(plane: &Plane, region: &Region2) -> Result<Body> {
    if !crate::build::frame_ok(plane) {
        return Err(invalid("patch frame is not finite and orthonormal"));
    }
    // The plane and the sketch's curves are exact, so the sheet carries the kernel's working
    // tolerance at any size, as an extruded sheet and a solid do. A tolerance that grew with the
    // size (0.014 mm on a 20000 square) took a later trim's short edges for nothing, and the
    // sheet thickened to walls that did not close (#32867).
    let mut parts = Parts { tolerance: PATCH_TOLERANCE, ..Parts::default() };
    // Seen from the plane's normal the outer loop runs counter-clockwise, holes clockwise.
    let holes = region.holes.iter().map(|h| h.ccw().reversed());
    let loops = std::iter::once(region.outer.ccw()).chain(holes).map(|lp| sketch_loop(&mut parts, plane, &lp.segs)).collect::<Result<Vec<_>>>()?;
    let domain = uv_box(&loops).ok_or_else(|| invalid("the region has no area"))?;
    parts.faces.push((b::Face { nurbs: None, surface: crate::freeform::plane_surface(plane), domain, loops }, true));
    let c = parts.canonical()?;
    let h = record_history(&c.brep, 0, vec![record::generated(Vec::new())], |_, _, _| Vec::new());
    let (body, same) = record_body(&c.brep)?;
    with_history(body, same, h, &[])
}

/// The record tolerance of a sheet whose faces and edges are exact to rounding, a planar patch or
/// an attached, filled or replaced T-spline sheet (mm): the kernel's working tolerance, at any size.
pub(crate) const PATCH_TOLERANCE: f64 = 1e-5;

/// A record tolerance for geometry spanning `points`: 10⁻⁶ of its size, at least 10⁻⁵ mm (the
/// kernel's working tolerance).
pub(crate) fn tolerance_of(points: impl Iterator<Item = Vec3>) -> f64 {
    let mut bx = solidcraft_geom::Aabb3::EMPTY;
    for p in points {
        bx.add(p);
    }
    (bx.diagonal() * 1e-6).max(1e-5)
}

/// One closed loop of sketch segments on `plane` added to `parts` as an edge loop on the plane's
/// surface: one edge per segment, each segment's start a vertex.
fn sketch_loop(parts: &mut Parts, plane: &Plane, segs: &[Seg2]) -> Result<b::Loop> {
    if segs.is_empty() || segs.len() > 100_000 {
        return Err(invalid("a loop needs 1…100000 curves"));
    }
    let v0 = parts.vertices.len();
    for s in segs {
        parts.vertices.push(b::Vertex { point: a3(plane.to_world(s.start())), tolerance: parts.tolerance });
    }
    let mut edges = Vec::with_capacity(segs.len());
    for (i, s) in segs.iter().enumerate() {
        let (curve, pcurve) = crate::freeform::segment(plane, s)?;
        let vertices = [index(v0 + i)?, index(v0 + (i + 1) % segs.len())?];
        let edge = index(parts.edges.len())?;
        parts.edges.push(b::Edge { nurbs: None, curve, interval: crate::freeform::INTERVAL, vertices, tolerance: parts.tolerance, uses: Vec::new() });
        edges.push(b::OrientedEdge { edge, forward: true, pcurve: pcurve.into() });
    }
    Ok(b::Loop::Edges { edges })
}

/// The edge of a body nearest a point, within 5% of the body's size ([`nearest_record_edge`]):
/// its index in the body's edge order.
pub(crate) fn edge_near(body: &Body, p: Vec3) -> Option<usize> {
    nearest_record_edge(body.record(), p, body.size() * 0.05 + 1e-6).map(|(_, e)| e)
}

/// How far the edge of `record` nearest `p` is, within `reach` (a twentieth of the body's size),
/// and its index. The distance is to each edge's own curve over its interval, ends included. A
/// point on several edges, as a corner they share is, takes the first of them. Of edges as near a
/// point off them, one whose nearest point lies inside it comes before one whose nearest point is
/// an end; else the first.
pub(crate) fn nearest_record_edge(record: &Brep, p: Vec3, reach: f64) -> Option<(f64, usize)> {
    nearest_edge(record, p, reach, false)
}

/// [`nearest_record_edge`] for a surface built on a rim (Ruled Surface, Surface Patch, Surface
/// Extend): of edges as near, the seam of a turned or an extruded face
/// ([`crate::smooth_edges::runs_down_its_face`]) comes last. Where a cone's seam meets its rim, the
/// point is the rim's (#41013). The seam of a coil or a bent pipe runs along it, as a path a user
/// may pick, and is taken as any other edge.
pub(crate) fn nearest_rim_edge(record: &Brep, p: Vec3, reach: f64) -> Option<(f64, usize)> {
    nearest_edge(record, p, reach, true)
}

/// [`nearest_record_edge`], or with `rims_first` [`nearest_rim_edge`].
fn nearest_edge(record: &Brep, p: Vec3, reach: f64, rims_first: bool) -> Option<(f64, usize)> {
    // As near: within a billionth of the body's size.
    let on = reach * 2e-8 + 1e-9;
    let mut best: Option<NearEdge> = None;
    for (i, e) in record.edges.iter().enumerate() {
        // An edge whose box is farther than the reach, or than the best so far, is not the nearest:
        // the closest point is solved only for the few edges near `p`.
        let mut held = solidcraft_geom::Aabb3::EMPTY;
        if crate::body::edge_curve_bounds(e.parameters(), e.interval, &mut held).is_some()
            && held.distance_to(p) > best.as_ref().map_or(reach, |b| b.distance.min(reach)) + on
        {
            continue;
        }
        let Some((distance, inside)) = edge_from_point(e, p, on) else { continue };
        let found = NearEdge { distance, inside, index: i };
        if best.as_ref().is_none_or(|b| found.comes_before(b, on, rims_first.then_some(record))) {
            best = Some(found);
        }
    }
    best.filter(|b| b.distance <= reach).map(|b| (b.distance, b.index))
}

/// An edge as [`nearest_edge`] compares it with the others.
struct NearEdge {
    distance: f64,
    /// Whether its nearest point lies inside it, not at an end.
    inside: bool,
    index: usize,
}

impl NearEdge {
    /// Whether this edge is taken over `best`, found before it. Given the `record` they are of,
    /// distances within `on` are equal, and only then is it asked which of the two is a seam.
    fn comes_before(&self, best: &NearEdge, on: f64, record: Option<&Brep>) -> bool {
        if let Some(record) = record.filter(|_| (self.distance - best.distance).abs() <= on) {
            let seam = |e: &NearEdge| crate::smooth_edges::runs_down_its_face(record, e.index);
            let best_is_seam = seam(best);
            if seam(self) != best_is_seam {
                return best_is_seam;
            }
        }
        self.distance < best.distance - on || (self.distance > on && self.distance <= best.distance + on && self.inside && !best.inside)
    }
}

/// The distance from `p` to edge `e`, and whether the nearest point lies inside the edge, not at
/// an end (an edge that closes on itself has none): the kernel's closest point, and
/// for a curve it does not take (a traced intersection) the search of each half of the curve, with the ends.
fn edge_from_point(e: &b::Edge, p: Vec3, on: f64) -> Option<(f64, bool)> {
    let [t0, t1] = e.interval;
    let margin = 1e-9 * (t1 - t0).abs();
    let closed = e.vertices[0] == e.vertices[1];
    let inside = |t: f64| closed || (t > t0.min(t1) + margin && t < t0.max(t1) - margin);
    if let Ok(Some(c)) = solidcore_ops::curve::closest_point_over(e.parameters(), e.interval, p.into(), on) {
        return Some((c.distance, inside(c.parameter)));
    }
    let curve = ExactCurve::read(e.parameters()).ok()?;
    let middle = 0.5 * (t0 + t1);
    let ends = [t0, middle, t1].into_iter().filter_map(|t| Some((curve.point(t)?.dist(p), t)));
    let halves = [[t0, middle], [middle, t1]].into_iter().filter_map(|half| nearest_parameter(&curve, half, p).map(|(t, d)| (d, t)));
    ends.chain(halves).filter(|(d, _)| d.is_finite()).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(d, t)| (d, inside(t)))
}

/// The edges of a body the points `at` pick, one per point: each the edge nearest its point
/// ([`edge_near`]), but at a point where a face's own seam ends on an open edge of the sheet (where a
/// round tube's seam meets its rim, [r, 0, h]) that open edge, as [`rim_at_seam_end`] finds it. Such a
/// point stays on the seam where another of the points picks the same seam along its length or at its other
/// end: the rims at its two ends are no one chain.
pub(crate) fn edges_picked(body: &Body, at: &[Vec3]) -> Vec<Option<usize>> {
    let on = body.size() * 1e-9 + 1e-9;
    let nearest: Vec<Option<usize>> = at.iter().map(|p| edge_near(body, *p)).collect();
    let rims: Vec<Option<usize>> = nearest.iter().zip(at).map(|(e, p)| rim_at_seam_end(body.record(), on, *p, (*e)?)).collect();
    let along = |seam: usize| {
        let mut on_seam = nearest.iter().zip(&rims).zip(at).filter(|((e, _), _)| **e == Some(seam)).map(|((_, rim), p)| (rim, *p));
        let Some((rim, first)) = on_seam.next() else { return false };
        rim.is_none() || on_seam.any(|(rim, p)| rim.is_none() || p.dist(first) > 2.0 * on)
    };
    nearest
        .iter()
        .zip(&rims)
        .map(|(e, rim)| match (*e, *rim) {
            (Some(seam), Some(rim)) if !along(seam) => Some(rim),
            _ => *e,
        })
        .collect()
}

/// The edge of `record` a pick at `p` takes instead of `taken`, the edge found nearest it: where
/// `taken` is a face's own seam and `p` is at its end (within `on`), the first open edge of that face
/// (used once) that ends there too and is not a pole's edge of no length. `None` where the pick stays:
/// also where the seam ends on an edge between two faces, as a coil's does on its end section, since
/// a path along the seam is picked by its end there.
fn rim_at_seam_end(record: &Brep, on: f64, p: Vec3, taken: usize) -> Option<usize> {
    let is_seam = |e: &b::Edge| matches!(e.uses.as_slice(), [first, rest @ ..] if !rest.is_empty() && rest.iter().all(|u| u.face == first.face));
    let is_here = |c: &ExactCurve, t: f64| c.point(t).is_some_and(|q| q.dist(p) <= on);
    // An edge that ends at `p`, and does not lie there whole.
    let ends_here = |e: &b::Edge| {
        let [t0, t1] = e.interval;
        ExactCurve::read(e.parameters()).is_ok_and(|c| (is_here(&c, t0) || is_here(&c, t1)) && !is_here(&c, 0.5 * (t0 + t1)))
    };
    let face = record.edges.get(taken).filter(|e| is_seam(e) && ends_here(e))?.uses.first()?.face;
    // (another sheet of the body can have an edge that ends there too)
    let is_open = |e: &b::Edge| matches!(e.uses.as_slice(), [one] if one.face == face);
    record.edges.iter().position(|e| is_open(e) && ends_here(e))
}

/// A chain of a body's edges: each edge (its index in the body's edge order) and whether the
/// chain runs along it.
pub(crate) type Chain = Vec<(usize, bool)>;

/// A surface filling a closed loop of a body's edges (each picked by a point on it): one face on
/// the body's own edges, the loop's plane when it is certainly planar, else a B-spline patch
/// ([`crate::fill`], with no crown; loops that do not bound one are refused). Its history is over
/// `[body]`: the face is new, its edges the body's own.
pub fn patch_edges(body: &Body, at: &[Vec3]) -> Result<Body> {
    body.require_brep("patch")?;
    crate::checks::patch_edges(at)?;
    crate::fill::patch_loop(body, at, 0.0)
}

/// The edges of `body` picked by points on them, chained end to end (each turned to run along the
/// chain), and whether the chain closes: a closed loop starts with the last edge picked; an open
/// chain runs from the free end met first in pick order. Edges that branch, or form more than one
/// chain, are refused.
pub(crate) fn picked_chain(body: &Body, at: &[Vec3]) -> Result<(Chain, bool)> {
    chained(body, picked_edges(body, at, false)?)
}

/// [`picked_chain`] of rims: a pick where a seam meets a rim is the rim's ([`nearest_rim_edge`]), but
/// the seam's where another of the picks takes that seam along its length (#38869). Picks at both ends of
/// one seam mean the seam where the rims there are not one chain.
pub(crate) fn picked_rim_chain(body: &Body, at: &[Vec3]) -> Result<(Chain, bool)> {
    let (record, reach) = (body.record(), body.size() * 0.05 + 1e-6);
    let picked = at
        .iter()
        .map(|p| nearest_rim_edge(record, *p, reach).map(|(_, e)| e).ok_or_else(|| invalid(format!("no edge at {p}"))))
        .collect::<Result<Vec<usize>>>()?;
    let seams: Vec<usize> = picked.iter().copied().filter(|&e| crate::smooth_edges::runs_down_its_face(record, e)).collect();
    // On an edge: within a billionth of the body's size.
    let on = body.size() * 1e-9 + 1e-9;
    let is_on = |e: usize, p: Vec3| record.edges.get(e).and_then(|e| edge_from_point(e, p, on)).is_some_and(|(d, _)| d <= on);
    let chain = |seams: &[usize]| {
        let mut edges: Vec<usize> = Vec::new();
        for (p, e) in at.iter().zip(&picked) {
            let e = seams.iter().copied().find(|&seam| is_on(seam, *p)).unwrap_or(*e);
            if !edges.contains(&e) {
                edges.push(e);
            }
        }
        chained(body, edges)
    };
    chain(&seams).or_else(|refused| {
        let picked_at = |v: u32| record.vertices.get(v as usize).is_some_and(|v| at.iter().any(|p| v3(v.point).dist(*p) <= on));
        let at_both_ends = |e: &b::Edge| e.vertices[0] != e.vertices[1] && e.vertices.iter().all(|&v| picked_at(v));
        let ends = record.edges.iter().enumerate().filter(|&(i, e)| at_both_ends(e) && crate::smooth_edges::runs_down_its_face(record, i));
        let ends: Vec<usize> = ends.map(|(i, _)| i).collect();
        if ends.is_empty() { Err(refused) } else { chain(&ends).map_err(|_| refused) }
    })
}

/// [`picked_chain`] where a pick takes the whole edge the user sees: every piece a seam of a
/// curved surface cuts the picked edge into ([`crate::topo::whole_edge`] between two faces,
/// [`crate::topo::whole_rim`] on a sheet's rim), so the two halves of a mirrored body give
/// mirrored chains from mirrored picks, wherever the seam lies (#27910).
pub(crate) fn picked_whole_chain(body: &Body, at: &[Vec3]) -> Result<(Chain, bool)> {
    chained(body, picked_edges(body, at, true)?)
}

/// The edges of `body` the points `at` pick ([`edges_picked`]), each once, in pick order; with
/// `whole`, each with the other pieces of the edge the user sees after it. An edge in so many pieces that the
/// gathering stopped at its limit ([`crate::topo::MAX_PIECES`]) may not be whole: only its
/// picked piece is taken.
fn picked_edges(body: &Body, at: &[Vec3], whole: bool) -> Result<Vec<usize>> {
    let mut edges: Vec<usize> = Vec::new();
    for (p, e) in at.iter().zip(edges_picked(body, at)) {
        let e = e.ok_or_else(|| invalid(format!("no edge at {p}")))?;
        let pieces = if whole {
            match crate::topo::whole_edge(body, e) {
                one if one.len() == 1 => crate::topo::whole_rim(body, e),
                pieces => pieces,
            }
        } else {
            Vec::new()
        };
        let pieces = if pieces.len() < crate::topo::MAX_PIECES { pieces } else { Vec::new() };
        for e in std::iter::once(e).chain(pieces) {
            if !edges.contains(&e) {
                edges.push(e);
            }
        }
    }
    Ok(edges)
}

/// [`picked_chain`]'s chain of `edges`, in pick order.
fn chained(body: &Body, edges: Vec<usize>) -> Result<(Chain, bool)> {
    let r = body.record();
    let ends = |e: usize| r.edges.get(e).map(|x| x.vertices);
    let mut uses: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for &e in &edges {
        for v in ends(e).ok_or_else(|| invalid("an edge reference"))? {
            *uses.entry(v).or_default() += 1;
        }
    }
    if uses.values().any(|n| *n > 2) {
        return Err(invalid("the edges branch: pick one chain"));
    }
    let open_end = edges.iter().find_map(|&e| ends(e)?.into_iter().find(|v| uses.get(v) == Some(&1)));
    let mut pool = edges;
    let (first, closed) = match open_end {
        Some(v) => {
            let k = pool.iter().position(|&e| ends(e).is_some_and(|x| x.contains(&v))).ok_or_else(|| invalid("no edges"))?;
            let e = pool.remove(k);
            ((e, ends(e).is_some_and(|x| x[0] == v)), false)
        }
        None => ((pool.pop().ok_or_else(|| invalid("no edges"))?, true), true),
    };
    let head = |(e, forward): (usize, bool)| ends(e).map(|x| if forward { x[1] } else { x[0] });
    let start = ends(first.0).map(|x| if first.1 { x[0] } else { x[1] });
    let mut at_v = head(first);
    let mut chain = vec![first];
    while !(closed && at_v == start) {
        let Some(v) = at_v else { break };
        let Some(k) = pool.iter().position(|&e| ends(e).is_some_and(|x| x.contains(&v))) else { break };
        let e = pool.remove(k);
        let link = (e, ends(e).is_some_and(|x| x[0] == v));
        at_v = head(link);
        chain.push(link);
    }
    if !pool.is_empty() {
        let what = if closed { "the edges form more than one loop" } else { "the edges form more than one chain" };
        return Err(invalid(what));
    }
    Ok((chain, closed))
}

// ---- Faces of a body --------------------------------------------------------------------

/// Index of the face nearest a point, by the exact distance to each trimmed face, as Trim's keep
/// picks are read. A display triangle's corners are no measure of how near its face is: a point
/// on a long face beside its edge lies nearer the corners of the narrow face across that edge. So
/// a pick on a body the kernel can't measure is an error.
pub(crate) fn nearest_face(body: &Body, p: Vec3) -> Result<usize> {
    nearest_face_each(body, &[p])?.first().copied().ok_or_else(|| invalid("no face there"))
}

/// [`nearest_face`] of each of `at`, measured together. A body of one face has no other to pick,
/// so nothing is measured there.
fn nearest_face_each(body: &Body, at: &[Vec3]) -> Result<Vec<usize>> {
    if at.iter().any(|p| !p.is_finite()) {
        return Err(invalid("no face there: the picked point is not finite"));
    }
    if body.face_count() == 1 {
        return Ok(vec![0; at.len()]);
    }
    let exact = crate::surface_trim::exact_nearest_faces(body, at)?;
    // A body another kernel holds may answer where solidcore refuses its record.
    let faces: Option<Vec<usize>> = at.iter().zip(exact).map(|(p, face)| face.or_else(|| body.nearest_face(*p).map(|(_, f)| f))).collect();
    faces.ok_or_else(|| match body.ops_body_result("face pick", || invalid("face pick: a mesh body has no exact faces")) {
        Err(why) => why,
        Ok(_) => KernelError::Failed("no face there: the kernel can't measure the distance from the picked point to the body's faces".into()),
    })
}

/// One closed free rim selected through exact curve evaluations, in record edge order.
fn supported_cap_chain(body: &Body, at: &[Vec3], tolerance: f64) -> Result<Chain> {
    let r = body.record();
    if r.edges.len().saturating_mul(at.len()) > 5_000_000 {
        return Err(KernelError::TooLarge("supported cap edge-pick budget exceeded".into()));
    }
    let mut picked = Vec::new();
    for &point in at {
        let nearest = r
            .edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| edge.uses.len() == 1)
            .filter_map(|(i, edge)| {
                let curve = ExactCurve::read(edge.parameters()).ok()?;
                let distance =
                    [curve.point(edge.interval[0])?, curve.point(edge.interval[1])?].into_iter().map(|p| p.dist(point)).fold(f64::INFINITY, f64::min);
                let distance = nearest_parameter(&curve, edge.interval, point).map_or(distance, |(_, d)| distance.min(d));
                Some((distance, i))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let (_, edge) =
            nearest.filter(|(distance, _)| *distance <= tolerance).ok_or_else(|| invalid("the supported cap pick is not on a free edge"))?;
        if !picked.contains(&edge) {
            picked.push(edge);
        }
    }
    let ends = |i: usize| r.edges.get(i).map(|edge| edge.vertices).ok_or_else(|| invalid("supported cap edge reference"));
    let mut degree = std::collections::BTreeMap::<u32, usize>::new();
    for &edge in &picked {
        for vertex in ends(edge)? {
            *degree.entry(vertex).or_default() += 1;
        }
    }
    if degree.values().any(|&count| count != 2) {
        return Err(invalid("pick one closed unbranched free rim"));
    }
    let first = picked.pop().ok_or_else(|| invalid("the supported cap rim is empty"))?;
    let [start, mut current] = ends(first)?;
    let mut chain = vec![(first, true)];
    while current != start {
        let next = picked
            .iter()
            .position(|&edge| ends(edge).is_ok_and(|vertices| vertices.contains(&current)))
            .ok_or_else(|| invalid("the supported cap rim is disconnected"))?;
        let edge = picked.remove(next);
        let vertices = ends(edge)?;
        let forward = vertices[0] == current;
        current = vertices[usize::from(forward)];
        chain.push((edge, forward));
    }
    if !picked.is_empty() {
        return Err(invalid("pick exactly one free rim for a supported cap"));
    }
    Ok(chain)
}

/// Close one rim on an existing exact support surface, retaining the original
/// rim curves and support surface record. History is over `[body, support]`.
pub fn patch_edges_on_face(body: &Body, at: &[Vec3], support: &Body, face: usize, tolerance: f64) -> Result<Body> {
    body.require_brep("supported cap")?;
    support.require_brep("supported cap")?;
    crate::checks::patch_edges_on_face(at, tolerance)?;
    crate::guard("supported cap", || {
        let original = support.record().faces.get(face).ok_or_else(|| invalid("support face index is outside the body"))?;
        let geometry = crate::face_geometry(support, face)?;
        let boundary = match original.loops.get(geometry.outer) {
            Some(b::Loop::Edges { edges }) => edges,
            _ => return Err(invalid("support outer wire is missing")),
        };
        let mut chain = supported_cap_chain(body, at, tolerance)?;
        let &(first, forward) = chain.first().ok_or_else(|| invalid("the cap rim is empty"))?;
        let edge = body.record().edges.get(first).ok_or_else(|| invalid("supported cap edge reference"))?;
        let curve = ExactCurve::read(edge.parameters()).map_err(|e| invalid(e.to_string()))?;
        let t = (edge.interval[0] + edge.interval[1]) * 0.5;
        let (point, tangent) =
            curve.jet(t).map(|jet| (jet.point, jet.tangent)).ok_or_else(|| invalid("the cap rim has no regular finite tangent"))?;
        let tangent = if forward { tangent } else { -tangent };
        let orientation = boundary
            .iter()
            .filter_map(|use_| {
                let edge = support.record().edges.get(use_.edge as usize)?;
                let curve = ExactCurve::read(edge.parameters()).ok()?;
                let (parameter, gap) = nearest_parameter(&curve, edge.interval, point)?;
                let direction = curve.jet(parameter)?.tangent * if use_.forward { 1.0 } else { -1.0 };
                Some((gap, solidcore_ops::form_curves::component_along(direction, tangent)))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let (gap, orientation) = orientation.ok_or_else(|| invalid("cannot orient the cap against its support boundary"))?;
        if gap > tolerance || !orientation.is_finite() || orientation.abs() < 1e-20 {
            return Err(invalid("the cap rim does not follow the support boundary"));
        }
        if orientation < 0.0 {
            chain = chain.into_iter().rev().map(|(edge, forward)| (edge, !forward)).collect();
        }
        let uses: Vec<_> = chain
            .iter()
            .map(|&(i, forward)| {
                let edge = body.record().edges.get(i).ok_or_else(|| invalid("supported cap edge reference"))?;
                Ok(solidcore_ops::pcurve::EdgeUse {
                    edge: index(i)?,
                    curve: edge.parameters(),
                    interval: edge.interval,
                    forward,
                    tolerance: edge.tolerance,
                    given: None,
                })
            })
            .collect::<Result<_>>()?;
        let mut pcurves = solidcore_ops::pcurve::pcurves_within(&original.surface, &[uses], tolerance, Some(original.domain))
            .map_err(|e| invalid(format!("supported cap pcurves: {e}")))?;
        let pcs = pcurves.pop().ok_or_else(|| invalid("supported cap pcurves are missing"))?;
        let edges = chain
            .iter()
            .zip(pcs)
            .map(|(&(edge, forward), pcurve)| Ok(b::OrientedEdge { edge: index(edge)?, forward, pcurve: pcurve.into() }))
            .collect::<Result<_>>()?;
        let mut cap = original.clone();
        cap.loops = vec![b::Loop::Edges { edges }];
        let mut parts = Parts::of(body.record(), &[])?;
        parts.tolerance = tolerance.max(body.tolerance()).max(support.tolerance());
        let forward = face_sides(support.record()).get(face).copied().ok_or_else(|| invalid("support face orientation is missing"))?;
        parts.faces.push((cap, forward));
        let canonical = parts.canonical()?;
        let made = Body::from_record(canonical.brep)?;
        let origins: Vec<_> = canonical.edges.iter().map(|&edge| record::pieces_of(0, [edge])).collect();
        let history = record::of_faces(made.record(), 2, vec![record::from_face(1, face, Change::Kept)], &origins);
        made.with_history(history, &[body, support])
    })
}

/// The faces picked by points on them (each once, in the order picked); every face when no point
/// is given.
fn picked_faces(body: &Body, at: &[Vec3]) -> Result<Vec<usize>> {
    if at.len() > 10_000 {
        return Err(invalid("too many faces picked"));
    }
    if at.is_empty() {
        return Ok((0..body.face_count()).collect());
    }
    let mut chosen = Vec::new();
    for i in nearest_face_each(body, at)? {
        if !chosen.contains(&i) {
            chosen.push(i);
        }
    }
    Ok(chosen)
}

/// Faces of a body copied out as a surface body (faces picked by points on them). Its history is
/// over `[body]`: the faces and their edges are the body's.
pub fn copy_faces(body: &Body, at: &[Vec3]) -> Result<Body> {
    body.require_brep("copy faces")?;
    crate::checks::copy_faces(at)?;
    let chosen = picked_faces(body, at)?;
    let r = body.record();
    taken(body, r, &chosen.into_iter().map(|f| (f, false)).collect::<Vec<_>>())
}

/// A body's faces as a surface body: the same faces, edges, vertices, shells and regions in the
/// same order, every bounded region empty space (void) instead of material. A closed solid
/// becomes a closed surface, which [`Body::is_surface`] reads by its regions (no material
/// region); a surface body comes back as it is. Its history is over `[body]`: each face and edge
/// the body's, kept.
pub fn as_surface(body: &Body) -> Result<Body> {
    body.require_brep("as surface")?;
    let r = body.record();
    let out = emptied(r).unwrap_or_else(|| r.clone());
    let faces = (0..out.faces.len()).map(|f| record::from_face(0, f, Change::Kept)).collect();
    let h = record_history(&out, 1, faces, |e, _, _| vec![EdgeOrigin::Edge { operand: 0, edge: e }]);
    let result = Body::from_smlib_record_unchecked(out, body.unchecked_faces())?;
    with_history(result, true, h, &record::counts(&[body]))
}

/// `r` with every bounded region empty space, the rest as it is; `None` where no region of it
/// holds material. A closed shell bounds a region on each side, so the regions stay.
fn emptied(r: &Brep) -> Option<Brep> {
    if r.regions.iter().skip(1).all(|region| region.void) {
        return None;
    }
    let mut out = r.clone();
    for region in out.regions.iter_mut().skip(1) {
        region.void = true;
    }
    Some(out)
}

/// `body`, a closed surface with nothing inside ([`as_surface`]), as the solid its outer shell
/// bounds, faces and edges in the same order; `None` for a body that is open or holds material.
fn filled(body: &Body) -> Result<Option<Body>> {
    let r = body.record();
    let closed = r.edges.iter().all(|e| e.uses.len() != 1);
    if !closed || r.regions.len() < 2 || r.regions.iter().skip(1).any(|region| !region.void) {
        return Ok(None);
    }
    let mut out = r.clone();
    if let Some(inside) = out.regions.get_mut(1) {
        inside.void = false;
    }
    Ok(Some(Body::from_smlib_record_unchecked(out, body.unchecked_faces())?))
}

/// [`as_surface`] undone: the same faces, edges, vertices, shells and regions in the same order,
/// the space inside each closed shell material again, or empty where it lies in a shell around
/// material (a cavity), as the kernel holds a closed surface. Open shells stay as they are. Its
/// history is over `[body]`: each face and edge the body's, kept.
pub fn fill_closed_shells(body: &Body) -> Result<Body> {
    body.require_brep("fill closed shells")?;
    let mut out = body.record().clone();
    // A bounded region's first shell is its outer one; the region around it lists it further on
    // (the infinite region lists it anywhere).
    let around: Vec<Option<usize>> = out
        .regions
        .iter()
        .enumerate()
        .map(|(i, region)| {
            let outer = region.shells.first().filter(|_| i > 0)?;
            out.regions.iter().enumerate().position(|(j, r)| j != i && r.shells.iter().skip(usize::from(j > 0)).any(|s| s == outer))
        })
        .collect();
    for (i, region) in out.regions.iter_mut().enumerate().skip(1) {
        // No more shells lie round a region than there are regions.
        let depth = std::iter::successors(around.get(i).copied().flatten(), |j| around.get(*j).copied().flatten()).take(around.len()).count();
        region.void = depth % 2 == 0;
    }
    let faces = (0..out.faces.len()).map(|f| record::from_face(0, f, Change::Kept)).collect();
    let h = record_history(&out, 1, faces, |e, _, _| vec![EdgeOrigin::Edge { operand: 0, edge: e }]);
    let result = Body::from_smlib_record_unchecked(out, body.unchecked_faces())?;
    with_history(result, true, h, &record::counts(&[body]))
}

/// Face `face` of a body alone, as a surface body of one face (its edges and vertices only).
pub(crate) fn face_sheet(body: &Body, face: usize) -> Result<Body> {
    body.require_brep("face sheet")?;
    let r = body.record();
    if face >= r.faces.len() {
        return Err(invalid("the body has no such face"));
    }
    taken(body, r, &[(face, false)])
}

/// The faces of a surface body rounded between two surfaces along one seam or more, as surface
/// bodies: the surface at `a`, then the rounds (the faces the fillet or chamfer made,
/// [`rounds_of`]), rounds that share an edge together as one body (a seam's rounds that meet in a
/// mitre or run on into each other along a chain, the halves of a closed seam split in two, a
/// corner between seams). The surface at `a` is every face joined to the face nearest `a` other
/// than through the rounds ([`Pieces`]): each surface may be any number of faces. The groups are
/// in the order of the seam edges they were made from (the rounded input's edge order), so the
/// same inputs give them in the same order. Their histories are over `[body]`. A point nearer a
/// round than to its own face, two points on one piece and a body whose faces besides the rounds
/// make more than two pieces (a surface cut into several) are refused.
pub fn rounded_parts(body: &Body, a: Vec3, b: Vec3) -> Result<(Body, Vec<Body>)> {
    body.require_brep("rounded parts")?;
    let r = body.record();
    let rounds = rounds_of(body)?;
    let pieces = Pieces::of(r, &rounds);
    let (fa, _) = picks_off_the_rounds(body, a, b, &rounds, &pieces)?;
    if pieces.count > 2 {
        return Err(invalid(format!(
            "the body is not two surfaces and the rounds between them: its faces besides the rounds are {} separate pieces (a surface cut into more than one piece, or a body of separate sheets), which only trim `both` keeps",
            pieces.count
        )));
    }
    let piece = pieces.piece_of(fa).ok_or_else(|| invalid("the face at the first point is a round"))?;
    let faces: Vec<(usize, bool)> = (0..r.faces.len()).filter(|&f| pieces.piece_of(f) == Some(piece)).map(|f| (f, false)).collect();
    let face = taken(body, r, &faces)?;
    let groups = round_groups(body, &rounds)?;
    let groups = groups.iter().map(|g| taken(body, r, &g.iter().map(|&k| (k, false)).collect::<Vec<_>>())).collect::<Result<Vec<_>>>()?;
    Ok((face, groups))
}

/// Whether every contact edge between the rounds of `rounded` and the piece picked by `b`
/// (the solid's extended faces `extended_faces`) lies on `real_faces` (the solid's original
/// unextended faces). Used when a solid's copied face was extended across a tiny gap so a round
/// too small to reach the solid's real face is refused instead of ending in air.
pub fn rounded_parts_land_on_faces(rounded: &Body, a: Vec3, b: Vec3, extended_faces: &Body, real_faces: &Body) -> Result<bool> {
    rounded.require_brep("rounded parts")?;
    extended_faces.require_brep("extended faces")?;
    real_faces.require_brep("real faces")?;
    let r = rounded.record();
    let rounds = rounds_of(rounded)?;
    let pieces = Pieces::of(r, &rounds);
    let (_, fb) = picks_off_the_rounds(rounded, a, b, &rounds, &pieces)?;
    let Some(piece_b) = pieces.piece_of(fb) else {
        return Ok(false);
    };
    let ext_ids: Vec<usize> = (0..extended_faces.face_count()).collect();
    let real_ids: Vec<usize> = (0..real_faces.face_count()).collect();
    let touch = real_faces.size() * 1e-6 + 1e-9;
    let mut found_contact = false;
    for edge in &r.edges {
        let on_round = edge.uses.iter().any(|u| pieces.piece_of(u.face as usize).is_none());
        let on_solid = edge.uses.iter().any(|u| pieces.piece_of(u.face as usize) == Some(piece_b));
        if !(on_round && on_solid) {
            continue;
        }
        found_contact = true;
        let curve = solidcore_ops::eval_curve::ExactCurve::read(edge.parameters())
            .map_err(|err| KernelError::Failed(format!("round contact curve: {err}")))?;
        let [t0, t1] = edge.interval;
        for step in 0..=8 {
            let t = t0 + (t1 - t0) * (step as f64 / 8.0);
            let Some(p) = curve.point(t) else {
                return Ok(false);
            };
            let d_ext = crate::distance::point_closest(p, extended_faces, crate::distance::Members::Faces(&ext_ids))?
                .ok_or_else(|| KernelError::Failed("round contact: could not measure distance to extended face".into()))?
                .distance;
            let d_real = crate::distance::point_closest(p, real_faces, crate::distance::Members::Faces(&real_ids))?
                .ok_or_else(|| KernelError::Failed("round contact: could not measure distance to solid face".into()))?
                .distance;
            if !d_ext.is_finite() || !d_real.is_finite() || d_real > d_ext + touch {
                return Ok(false);
            }
        }
    }
    Ok(found_contact)
}

/// The root of `k`'s set in the union-find forest `up` (each entry its parent, a root its own),
/// halving the path on the way: each step points an entry at its grandparent.
fn root(up: &mut [usize], mut k: usize) -> usize {
    while let Some(&p) = up.get(k).filter(|&&p| p != k) {
        let grand = up.get(p).copied().unwrap_or(p);
        if let Some(slot) = up.get_mut(k) {
            *slot = grand;
        }
        k = grand;
    }
    k
}

/// `i`'s and `j`'s sets in `up` joined, under the smaller root, so each set's root is its
/// smallest member.
fn join(up: &mut [usize], i: usize, j: usize) {
    let (ri, rj) = (root(up, i), root(up, j));
    if let Some(slot) = up.get_mut(ri.max(rj)) {
        *slot = ri.min(rj);
    }
}

/// Faces connected across edges with two uses, leaving out any rounds supplied. A fold stays
/// in one piece, while a shared vertex alone leaves two sheets apart.
struct Pieces {
    /// Each face's piece (numbered from 0 in the order of each piece's first face), `None` for a
    /// round.
    piece: Vec<Option<usize>>,
    /// How many pieces there are.
    count: usize,
}

impl Pieces {
    fn of(r: &Brep, rounds: &[usize]) -> Pieces {
        Pieces::parted(r, rounds, &[])
    }

    /// [`Pieces::of`], with the faces also taken apart along the edges `cut` marks.
    fn parted(r: &Brep, rounds: &[usize], cut: &[bool]) -> Pieces {
        let n = r.faces.len();
        let mut is_round = vec![false; n];
        for &f in rounds {
            if let Some(slot) = is_round.get_mut(f) {
                *slot = true;
            }
        }
        let mut up: Vec<usize> = (0..n).collect();
        let kept = |f: usize| f < n && !is_round.get(f).copied().unwrap_or(true);
        for (e, edge) in r.edges.iter().enumerate() {
            let [u, v] = edge.uses.as_slice() else { continue };
            let (u, v) = (u.face as usize, v.face as usize);
            if u == v || !kept(u) || !kept(v) || cut.get(e) == Some(&true) {
                continue;
            }
            join(&mut up, u, v);
        }
        let mut number: Vec<Option<usize>> = vec![None; n];
        let mut piece = vec![None; n];
        let mut count = 0;
        for f in 0..n {
            if !kept(f) {
                continue;
            }
            let k = root(&mut up, f);
            let id = match number.get(k).copied().flatten() {
                Some(id) => id,
                None => {
                    if let Some(slot) = number.get_mut(k) {
                        *slot = Some(count);
                    }
                    count += 1;
                    count - 1
                }
            };
            if let Some(slot) = piece.get_mut(f) {
                *slot = Some(id);
            }
        }
        Pieces { piece, count }
    }

    /// The piece of face `f`; `None` for a round or a face past the record's.
    fn piece_of(&self, f: usize) -> Option<usize> {
        self.piece.get(f).copied().flatten()
    }
}

/// The body face `face` of `sewn` was sewn from, by the stitch's history; `None` where it does not
/// say.
fn sewn_from(sewn: &Body, face: usize) -> Option<usize> {
    let mut operands = sewn.history()?.faces.get(face)?.origins.iter().filter_map(|o| match o {
        FaceOrigin::Face { operand, .. } => Some(*operand),
        _ => None,
    });
    let first = operands.next()?;
    operands.all(|o| o == first).then_some(first)
}

/// The first edge of a surface body sewn from several (by [`stitch`], whose history it carries,
/// at the distance `tol`) where one of them meets another along an edge that already joins two
/// faces, so that the stitch left the two apart there ([`Body::edges_on_shared_edges`]). `None`
/// where there is none, and where the history does not say which body the faces came from.
pub fn sewn_beside_shared_edge(sewn: &Body, tol: f64) -> Result<Option<usize>> {
    let on = sewn.shared_edges_lain_on(tol)?;
    let edges = &sewn.record().edges;
    let from = |e: usize| -> Vec<usize> {
        edges.get(e).map(|e| e.uses.iter().filter_map(|u| sewn_from(sewn, u.face as usize)).collect()).unwrap_or_default()
    };
    let between = |a: &[usize], b: &[usize]| a.iter().any(|x| b.iter().any(|y| x != y));
    Ok(on.into_iter().find(|on| between(&from(on.edge), &from(on.shared))).map(|on| on.edge))
}

/// The seams of a surface body sewn from two (by [`stitch`], whose history it carries): each
/// seam its edges between a face sewn from the first body and a face sewn from the second (record
/// edge indices, in the body's edge order), edges that meet at a vertex, directly or through
/// other such edges, in one seam; the seams in the order of their first edge. A seam is a chain
/// of face pairs: it runs across as many faces of either body as it meets. Each body's own edges
/// (where two of its faces meet: a crease, sharp or smooth, or a periodic face's own seam) and
/// free edges are no seam's. Seams that meet at a point (two curves where the surfaces meet,
/// touching at a vertex) are one seam. Linear in the body's edges. The stitch's history is
/// best-effort: without it (or where it does not say which body a face was sewn from), a body of
/// two faces, one from each, has every edge between them as its seam, as one face per surface
/// always did; a body of more faces is refused, as its seams can't be told from a surface's own
/// edges.
pub fn sewn_seams(sewn: &Body) -> Result<Vec<Vec<usize>>> {
    sewn.require_brep("sewn seams")?;
    let r = sewn.record();
    let operand = |face: usize| sewn_from(sewn, face);
    let two_faces = r.faces.len() == 2;
    let mut seam_edges = Vec::new();
    for (e, edge) in r.edges.iter().enumerate() {
        let [u, v] = edge.uses.as_slice() else { continue };
        if u.face == v.face {
            continue;
        }
        let across = match (operand(u.face as usize), operand(v.face as usize)) {
            (Some(ou), Some(ov)) => ou != ov,
            _ if two_faces => true,
            _ => {
                return Err(invalid(
                    "the sewn body's history does not say which surface each face was sewn from, so its seams can't be told from a surface's own edges",
                ));
            }
        };
        if across {
            seam_edges.push(e);
        }
    }
    Ok(joined_at_vertices(r, &seam_edges))
}

/// `edges` of `r` in chains: edges that share a vertex, directly or through other such edges, are
/// one, by a union-find over them; the chains in the order of their first edge, each in `edges`'
/// order.
pub(crate) fn joined_at_vertices(r: &Brep, edges: &[usize]) -> Vec<Vec<usize>> {
    let mut up: Vec<usize> = (0..edges.len()).collect();
    let mut at_vertex: std::collections::BTreeMap<u32, usize> = std::collections::BTreeMap::new();
    for (i, &e) in edges.iter().enumerate() {
        let Some(edge) = r.edges.get(e) else { continue };
        for v in edge.vertices {
            match at_vertex.get(&v).copied() {
                Some(j) => join(&mut up, i, j),
                None => {
                    at_vertex.insert(v, i);
                }
            }
        }
    }
    // A chain's root is its smallest index (each union keeps the smaller root), so walking the
    // edges in order meets each chain's first edge first.
    let mut chains: Vec<Vec<usize>> = Vec::new();
    let mut chain_of_root: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for (i, &e) in edges.iter().enumerate() {
        let k = root(&mut up, i);
        match chain_of_root.get(&k).and_then(|&s| chains.get_mut(s)) {
            Some(chain) => chain.push(e),
            None => {
                chain_of_root.insert(k, chains.len());
                chains.push(vec![e]);
            }
        }
    }
    chains
}

/// `rounds` (faces of `body`) in groups that share edges, each group in face order, the groups
/// in the order of the first input edge any of their faces was made from.
fn round_groups(body: &Body, rounds: &[usize]) -> Result<Vec<Vec<usize>>> {
    let history = body.history().ok_or_else(|| invalid("the body has no history to tell its round by"))?;
    let mut group: Vec<usize> = (0..rounds.len()).collect();
    let find = |group: &[usize], mut k: usize| {
        while let Some(&up) = group.get(k).filter(|&&up| up != k) {
            k = up;
        }
        k
    };
    for edge in &body.record().edges {
        let [u, v] = edge.uses.as_slice() else { continue };
        let (Some(i), Some(j)) = (rounds.iter().position(|&f| f == u.face as usize), rounds.iter().position(|&f| f == v.face as usize)) else {
            continue;
        };
        let (gi, gj) = (find(&group, i), find(&group, j));
        if let Some(slot) = group.get_mut(gi.max(gj)) {
            *slot = gi.min(gj);
        }
    }
    let seam_of = |face: usize| {
        history
            .faces
            .get(face)
            .and_then(|f| f.origins.iter().filter_map(|o| if let FaceOrigin::Edge { edge, .. } = o { Some(*edge) } else { None }).min())
    };
    // A set's root is its smallest index (each union keeps the smaller root), so walking the
    // rounds in order meets each group's root first.
    let mut groups: Vec<(Option<usize>, Vec<usize>)> = Vec::new();
    for (i, &face) in rounds.iter().enumerate() {
        let root = find(&group, i);
        let root_face = rounds.get(root).copied().ok_or_else(|| invalid("round group"))?;
        match groups.iter_mut().find(|(_, g)| g.first() == Some(&root_face)) {
            Some((seam, g)) => {
                g.push(face);
                *seam = match (*seam, seam_of(face)) {
                    (Some(x), Some(y)) => Some(x.min(y)),
                    (x, y) => x.or(y),
                };
            }
            None => groups.push((seam_of(face), vec![face])),
        }
    }
    groups.sort_by_key(|(seam, _)| seam.unwrap_or(usize::MAX));
    Ok(groups.into_iter().map(|(_, g)| g).collect())
}

/// Whether two surface bodies sewn into `sewn` (by [`stitch`], whose history it carries) were
/// sewn along whole edges: no edge of either input is sewn in part and left free in part (as a
/// cut edge longer than the edge it meets is, split where the shorter one ends).
pub fn sewn_along_whole_edges(sewn: &Body) -> Result<bool> {
    let history = sewn.history().ok_or_else(|| invalid("the sewn body has no history"))?;
    let r = sewn.record();
    let inputs = |e: usize| {
        history.edges.get(e).into_iter().flat_map(|h| h.origins.iter()).filter_map(|o| match o {
            EdgeOrigin::Edge { operand, edge } => Some((*operand, *edge)),
            EdgeOrigin::Meet { .. } => None,
        })
    };
    let mut sewn_inputs = BTreeSet::new();
    let mut free_inputs = BTreeSet::new();
    for (e, edge) in r.edges.iter().enumerate() {
        match edge.uses.as_slice() {
            [u, v] if u.face != v.face => sewn_inputs.extend(inputs(e)),
            [_] => free_inputs.extend(inputs(e)),
            _ => {}
        }
    }
    Ok(sewn_inputs.is_disjoint(&free_inputs))
}

/// The faces of `solid` that a seam with `sheet` runs across, copied out as one surface body: the
/// face picked at `at` ([`nearest_face`]) and every face joined to it by an edge through faces
/// the sheet cuts through ([`faces_cut`]) or the seam runs straight on into ([`Seam::runs_into`]: a
/// sheet that only rests on the next face of a split one, or ends inside it); a face the sheet only
/// touches (from the side cut away, or along an edge it ends on, as a wall of the pocket the sheet
/// stands in) is not one. `kept` is the point on the part of the
/// sheet that stays. The faces keep `solid`'s order and the history is over `[solid]`, as
/// [`copy_faces`]'s is. `None` where the sheet cuts the picked face alone, or not even that one.
/// With `extend`, a sheet that stops short of the picked face is first extended to it, as
/// [`crate::mutual_trim`] extends it: a face its extension ends on or cuts through is crossed. An
/// arch short of the faces at both its ends comes down to them at both, so the faces under each
/// foot are crossed, not only those under the nearer one, and the first side it is extended at
/// besides the nearest is told with them. With [`ShortSides::Nearest`] it is extended at the
/// nearest alone, for a trim that does so.
pub fn faces_crossed_from(
    solid: &Body,
    sheet: &Body,
    at: Vec3,
    kept: Vec3,
    extend: bool,
    sides: ShortSides,
) -> Result<Option<(Body, Option<FurtherSide>)>> {
    solid.require_brep("faces a seam crosses")?;
    sheet.require_brep("faces a seam crosses")?;
    let start = nearest_face(solid, at)?;
    let rim: Vec<usize> = sheet.record().edges.iter().enumerate().filter(|(_, e)| e.uses.len() == 1).map(|(k, _)| k).collect();
    let touch = (solid.size() + sheet.size()) * 1e-6 + 1e-9;
    // Extended, the sheet ends on the picked face, so its own edges as they were are what a cut
    // must keep clear of, not the ones it grew.
    let clear = Rim { sheet, edges: &rim };
    let picked = face_sheet(solid, start)?;
    let mut grown = if extend { crate::surface_trim::extended_to_face(sheet, &picked)? } else { None };
    let mut further = None;
    // Which other sides of the sheet come down depends on the faces cut, and which faces are
    // crossed on the sides that came down: each pass adds a side and keeps those before, so this
    // ends. (A side that meets none of the faces found adds none; the trim lets it go.) Only the
    // first pass may let the nearest go, where it can't be grown together with the others.
    // What refuses a further side leaves the faces found before it, as the nearest side's stand alone.
    let mut found: Option<Vec<usize>> = None;
    let faces = loop {
        let faces = match (crossed_by(solid, grown.as_ref().map_or(sheet, |g| &g.body), &clear, start, kept, touch), found.take()) {
            (Ok(faces), _) => faces,
            (Err(e), Some(before)) if !crate::surface_trim::halted(&e) => break before,
            (Err(e), _) => return Err(e),
        };
        let Some(g) = grown.as_ref().filter(|_| sides == ShortSides::Every) else { break faces };
        let taken = if faces.len() < 2 { picked.clone() } else { copied(solid, &faces)? };
        let Some((on, first)) = crate::surface_trim::grown_on_for(sheet, g, &picked, &taken, at, further.is_none())? else { break faces };
        found = Some(faces);
        grown = Some(on);
        further =
            further.or(Some(FurtherSide { surface: "first", at: Some(first), left_short: None, nearest_let_go: false, there: OtherThere::Cut }));
    };
    if faces.len() < 2 {
        return Ok(None);
    }
    Ok(Some((copied(solid, &faces)?, further)))
}

/// The faces `faces` of `solid`, in face order, as one surface body, its history over `[solid]`.
fn copied(solid: &Body, faces: &[usize]) -> Result<Body> {
    let picked: Vec<(usize, bool)> = faces.iter().map(|f| (*f, false)).collect();
    taken(solid, solid.record(), &picked)
}

/// The face `start` of `solid` and every face joined to it that the seam with `sheet_now` (the
/// sheet, extended or not) runs across, in face order ([`faces_crossed_from`]); `clear` the open
/// edges of the sheet before it was extended.
fn crossed_by(solid: &Body, sheet_now: &Body, clear: &Rim<'_>, start: usize, kept: Vec3, touch: f64) -> Result<Vec<usize>> {
    let all: Vec<usize> = (0..solid.face_count()).collect();
    let mut cut = vec![false; all.len()];
    for face in 0..sheet_now.face_count() {
        let tool = crate::splitface::SplitTool::Face { body: sheet_now, face };
        match faces_cut(solid, &all, &tool, sheet_now, clear, touch)? {
            Some(by_face) => cut.iter_mut().zip(by_face).for_each(|(c, p)| *c |= p),
            // One face the tool stops inside refuses the split of them all: each face alone.
            None => {
                for f in &all {
                    if let (Some(c), Some(by_face)) = (cut.get_mut(*f), faces_cut(solid, &[*f], &tool, sheet_now, clear, touch)?) {
                        *c |= by_face.get(*f).copied().unwrap_or(false);
                    }
                }
            }
        }
    }
    let seam = Seam::new(solid, sheet_now, start, kept, touch)?;
    let mut met = cut.get(start).copied().unwrap_or(false);
    for e in crate::surface_kind::face_edge_indices(solid, start) {
        met = met || seam.runs_into(e, None, start)?;
    }
    // Where the seam only comes up to the picked face's edge (it ends on a split line, or within
    // the touch distance past it), it is the seam of the face it runs straight on into from there:
    // the picked face alone would take a round of no length to speak of.
    if !met {
        cut.fill(false);
    }
    let mut faces = vec![start];
    let mut next = 0;
    while let Some(&f) = faces.get(next) {
        next += 1;
        for n in crate::surface_kind::face_neighbours(solid, f) {
            if faces.contains(&n) {
                continue;
            }
            let mut on = cut.get(n).copied().unwrap_or(false);
            if !on {
                let beside = crate::surface_kind::face_edge_indices(solid, n);
                for e in crate::surface_kind::face_edge_indices(solid, f).into_iter().filter(|e| beside.contains(e)) {
                    on = on || seam.runs_into(e, Some(f), n)?;
                }
            }
            if on {
                faces.push(n);
            }
        }
    }
    faces.sort_unstable();
    Ok(faces)
}

/// The seam of two faces with a sheet runs straight on where its directions in them are within
/// this angle (radians) of each other: over a split line, or into a face that meets the other
/// tangent.
const STRAIGHT: f64 = 5e-3;

/// A seam of `solid` with `sheet` followed over the solid's edges ([`faces_crossed_from`]).
struct Seam<'a> {
    solid: &'a Body,
    sheet: &'a Body,
    /// 1 where the sheet's kept part stands outside the solid, -1 where it lies inside.
    side: f64,
    touch: f64,
    /// How far into a face the seam is followed: the longest step first, then shorter ones, for a
    /// sheet that ends just past the edge.
    steps: Vec<f64>,
}

impl<'a> Seam<'a> {
    /// The seam from the face `start`, the sheet kept at `kept`.
    fn new(solid: &'a Body, sheet: &'a Body, start: usize, kept: Vec3, touch: f64) -> Result<Self> {
        use crate::distance::{Members, point_closest};
        let foot = point_closest(kept, solid, Members::Faces(&[start]))?.map_or(kept, |c| c.to);
        let inside = Self::normal(solid, start, foot)?.is_some_and(|n| solidcore_ops::seam_ends::lies_behind(kept, foot, n));
        let mut steps = vec![solid.size().min(sheet.size()) * 1e-3];
        while let Some(shorter) = steps.last().map(|s| s * 0.25).filter(|s| *s > touch) {
            steps.push(shorter);
        }
        if steps.last().is_some_and(|s| *s > touch) {
            steps.push(touch);
        }
        Ok(Seam { solid, sheet, side: if inside { -1.0 } else { 1.0 }, touch, steps })
    }

    /// The normal of a face at a point of it; none where it has none (an apex).
    fn normal(body: &Body, face: usize, at: Vec3) -> Result<Option<Vec3>> {
        match body.face_normal_at(face, at) {
            Err(KernelError::Invalid(_)) => Ok(None),
            n => n,
        }
    }

    /// Whether the seam runs from where the sheet meets the edge `edge` on into `face` beside it:
    /// a step on from there along both surfaces is a point of the face, off its edges, and of
    /// the sheet, and the sheet stands there on the side it is kept on (or passes through). The
    /// step is tried down to the touch distance, so a sheet that ends just past the edge counts. A
    /// sheet as wide as the solid touches the solid's sides too, from the side cut away. Coming
    /// from the face `from`, the seam must run straight on across the edge ([`STRAIGHT`]): at a
    /// corner of the solid a sheet that does not cut the next face only rests its side on it.
    fn runs_into(&self, edge: usize, from: Option<usize>, face: usize) -> Result<bool> {
        use crate::distance::{Members, edges_closest, point_closest};
        let all: Vec<usize> = (0..self.sheet.face_count()).collect();
        let Some(meet) = edges_closest(self.solid, &[edge], self.sheet, Members::Faces(&all))?.filter(|c| c.distance <= self.touch) else {
            return Ok(false);
        };
        let Some(normal) = Self::normal(self.solid, face, meet.from)? else { return Ok(false) };
        let left = match from {
            Some(from) => match Self::normal(self.solid, from, meet.from)? {
                Some(n) => Some(n),
                None => return Ok(false),
            },
            None => None,
        };
        let bounds = crate::surface_kind::face_edge_indices(self.solid, face);
        let apart = |p: Vec3, of: &Body, to: Members| -> Result<f64> { Ok(point_closest(p, of, to)?.map_or(f64::INFINITY, |c| c.distance)) };
        for &f in &all {
            if apart(meet.from, self.sheet, Members::Faces(&[f]))? > self.touch {
                continue;
            }
            let Some(across) = Self::normal(self.sheet, f, meet.to)? else { continue };
            let Some(along) = solidcore_ops::seam_ends::seam_direction(across, normal) else { continue };
            if left.is_some_and(|n| !solidcore_ops::seam_ends::seam_runs_straight_on(across, n, normal, STRAIGHT)) {
                continue;
            }
            for (step, way) in self.steps.iter().flat_map(|&s| [(s, s), (s, -s)]) {
                let near = 0.05 * step;
                let p = meet.from + along * way;
                // The sheet may stand off the edge by the distance it meets it within.
                if apart(p, self.solid, Members::Faces(&[face]))? > near
                    || apart(p, self.solid, Members::Edges(&bounds))? <= near
                    || apart(p, self.sheet, Members::Faces(&all))? > near + meet.distance
                {
                    continue;
                }
                let out = normal * (self.side * step);
                if apart(p + out, self.sheet, Members::Faces(&all))? <= apart(p - out, self.sheet, Members::Faces(&all))? + near {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// The open edges of a sheet a seam's cut must keep clear of ([`faces_cut`]).
struct Rim<'a> {
    sheet: &'a Body,
    edges: &'a [usize],
}

/// For each face of `body`, whether `sheet` cuts through it: where the exact split of `faces`
/// by `tool` (a face of `sheet`, as it stands) parts it, the middle of a cut (an edge between two
/// of its pieces) lies on `sheet` and off `rim` (its open edges), within `touch`. A
/// planar tool splits along its whole plane, so a cut that runs past the sheet, or along an edge
/// the sheet only ends on, is no crossing. Every face uncut where the tool misses them all;
/// `None` where the split is refused as bad input (the tool stops inside a face without parting
/// any). Any other failure, a cancel among them, is an error.
fn faces_cut(body: &Body, faces: &[usize], tool: &crate::splitface::SplitTool, sheet: &Body, rim: &Rim<'_>, touch: f64) -> Result<Option<Vec<bool>>> {
    let mut cut = vec![false; body.face_count()];
    let (split, map) = match crate::splitface::split_if_crossed_as_it_is(body, faces, tool) {
        Ok(Some(split)) => split,
        Ok(None) => return Ok(Some(cut)),
        Err(KernelError::Invalid(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let all: Vec<usize> = (0..sheet.face_count()).collect();
    for (e, edge) in split.record().edges.iter().enumerate() {
        let [u, v] = edge.uses.as_slice() else { continue };
        let (Some(&fu), Some(&fv)) = (map.get(u.face as usize), map.get(v.face as usize)) else { continue };
        if u.face == v.face || fu != fv || cut.get(fu).copied().unwrap_or(true) {
            continue;
        }
        let Some(p) = crate::curvature_comb::edge_middle(&split, e)? else { continue };
        let near = |of: &Body, to: crate::distance::Members| -> Result<f64> {
            crate::distance::point_closest(p, of, to)?
                .map(|c| c.distance)
                .ok_or_else(|| KernelError::Failed("faces a seam crosses: the distance to the sheet can't be measured".into()))
        };
        let inside = near(sheet, crate::distance::Members::Faces(&all))? <= touch
            && (rim.edges.is_empty() || near(rim.sheet, crate::distance::Members::Edges(rim.edges))? > touch);
        if inside && let Some(c) = cut.get_mut(fu) {
            *c = true;
        }
    }
    Ok(Some(cut))
}

/// The faces at `a` and `b` of a surface body rounded between two surfaces, refused when either
/// point is nearer a round (a face the fillet or chamfer made, [`rounds_of`]) than to its own
/// face, or both are on one piece (faces joined other than through the rounds, [`Pieces`]): the
/// check [`rounded_parts`] makes, for a body that is kept whole.
pub fn check_round_picks(body: &Body, a: Vec3, b: Vec3) -> Result<()> {
    body.require_brep("rounded picks")?;
    let rounds = rounds_of(body)?;
    picks_off_the_rounds(body, a, b, &rounds, &Pieces::of(body.record(), &rounds)).map(|_| ())
}

/// The faces a fillet or chamfer made, by the body's history (its rounds), in face order: each
/// face made from an edge, and each face that lies on no input face and borders one of those (a
/// corner the rounds meet at); refused when there are none, and when a face that borders no round
/// lies on no input face either (the history lost where it came from: it is neither a round nor
/// one of the surfaces' faces for sure).
fn rounds_of(body: &Body) -> Result<Vec<usize>> {
    let history = body.history().ok_or_else(|| invalid("the body has no history to tell its round by"))?;
    let r = body.record();
    let from_edge = |f: &FaceProv| f.origins.iter().any(|o| matches!(o, FaceOrigin::Edge { .. }));
    let from_face = |f: &FaceProv| f.origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. }));
    let by_edge: Vec<bool> = history.faces.iter().map(from_edge).collect();
    let mut borders_a_round = vec![false; history.faces.len()];
    for edge in &r.edges {
        let [u, v] = edge.uses.as_slice() else { continue };
        let (u, v) = (u.face as usize, v.face as usize);
        for (x, y) in [(u, v), (v, u)] {
            if by_edge.get(y).copied().unwrap_or(false)
                && let Some(slot) = borders_a_round.get_mut(x)
            {
                *slot = true;
            }
        }
    }
    let mut rounds = Vec::new();
    for (k, f) in history.faces.iter().enumerate() {
        if from_edge(f) {
            rounds.push(k);
        } else if !from_face(f) {
            if !borders_a_round.get(k).copied().unwrap_or(false) {
                return Err(invalid("the rounded body's history does not say where one of its faces came from"));
            }
            rounds.push(k);
        }
    }
    if rounds.is_empty() {
        return Err(invalid("the body has no round"));
    }
    Ok(rounds)
}

/// The faces nearest `a` and `b`, when neither is one of `rounds` and they lie on different
/// `pieces`.
fn picks_off_the_rounds(body: &Body, a: Vec3, b: Vec3, rounds: &[usize], pieces: &Pieces) -> Result<(usize, usize)> {
    let (fa, fb) = (nearest_face(body, a)?, nearest_face(body, b)?);
    if rounds.contains(&fa) || rounds.contains(&fb) {
        return Err(invalid("pick a point on each surface that is farther from the seam than the radius"));
    }
    if pieces.piece_of(fa) == pieces.piece_of(fb) {
        return Err(invalid(
            "the body is not two surfaces and the rounds between them: the faces at the two points are joined other than through the rounds (pick a point on each surface)",
        ));
    }
    Ok((fa, fb))
}

/// A body's faces taken apart: each picked face (by points on it; every face when none are given)
/// its own surface body, and the faces left, if any, one surface body. A solid comes apart into
/// surfaces. Histories are over `[body]`: each face is the body's.
pub fn unstitch(body: &Body, at: &[Vec3]) -> Result<(Vec<Body>, Option<Body>)> {
    body.require_brep("unstitch")?;
    let r = body.record();
    if r.faces.len() < 2 {
        return Err(invalid("the body has one face: nothing to unstitch"));
    }
    let chosen = picked_faces(body, at)?;
    let pieces = chosen.iter().map(|f| taken(body, r, &[(*f, false)])).collect::<Result<Vec<_>>>()?;
    let rest: Vec<(usize, bool)> = (0..r.faces.len()).filter(|f| !chosen.contains(f)).map(|f| (f, false)).collect();
    let rest = if rest.is_empty() { None } else { Some(taken(body, r, &rest)?) };
    Ok((pieces, rest))
}

/// A body opened along the picked edges (by points on them, picked as blends pick edges): each
/// picked edge, shared by two or more faces, becomes an open edge of each face, and its ends come
/// apart where the faces round them no longer join ([`Parts::open`]). Nothing else changes: the
/// faces, their surfaces and every curve are the body's own. A solid opened is a surface body. The
/// faces stay one body unless the cuts separate a set of joined faces: each set cut off it (all
/// but the one holding its first face) is a surface body of its own, in the order of its first
/// face, and the faces left are one body. Histories are over `[body]`: each face is the body's,
/// each edge the body's edge it is or was opened from.
///
/// # Errors
/// No point, a point near no edge, an edge that bounds one face only (open already), a solid with
/// a cavity (whose closed inner shell would read as a solid of its own), a mesh body.
pub fn unstitch_edges(body: &Body, at: &[Vec3]) -> Result<(Vec<Body>, Option<Body>)> {
    body.require_brep("unstitch")?;
    if at.is_empty() {
        return Err(invalid("pick the edges to open"));
    }
    if at.len() > 10_000 {
        return Err(invalid("too many edges picked"));
    }
    let r = body.kernel_record();
    if r.regions.iter().skip(1).any(|g| g.shells.len() > 1) {
        return Err(invalid("the body is a solid with a cavity: unstitch its faces first"));
    }
    let (edges, _) = crate::blend_smlib::picked_edges(body, at)?;
    let all: Vec<(usize, bool)> = (0..r.faces.len()).map(|f| (f, false)).collect();
    let mut parts = Parts::of_body(body, r, &all)?;
    let mut uses = vec![0usize; parts.edges.len()];
    for u in parts.faces.iter().flat_map(|(f, _)| Parts::uses_of(f)) {
        if let Some(n) = uses.get_mut(u as usize) {
            *n += 1;
        }
    }
    let mut picked = vec![false; parts.edges.len()];
    let mut opened: Vec<usize> = Vec::new();
    for (&e, p) in edges.iter().zip(at) {
        if uses.get(e).copied().unwrap_or(0) < 2 {
            return Err(invalid(format!("the edge at ({:.3}, {:.3}, {:.3}) bounds one face only: it is open already", p.x, p.y, p.z)));
        }
        if let Some(seen) = picked.get_mut(e).filter(|seen| !**seen) {
            *seen = true;
            opened.push(e);
        }
    }
    let was = parts.shells()?;
    let source = parts.open(&opened)?;
    // The faces left: each set of joined faces holding the first face of a set joined before.
    let firsts: Vec<usize> = was.iter().filter_map(|s| s.first().copied()).collect();
    let (mut left, mut cut_off) = (Vec::new(), Vec::new());
    for set in parts.shells()? {
        if set.iter().any(|f| firsts.contains(f)) {
            left.extend(set);
        } else {
            cut_off.push(set);
        }
    }
    left.sort_unstable();
    let edge = |e: usize| source.get(e).copied();
    let piece = |faces: &[usize]| -> Result<Body> {
        let set = Parts {
            tolerance: parts.tolerance,
            vertices: parts.vertices.clone(),
            edges: parts.edges.clone(),
            faces: faces.iter().map(|f| parts.faces.get(*f).cloned().ok_or_else(|| invalid("a face reference"))).collect::<Result<_>>()?,
            unchecked: faces.iter().enumerate().filter(|(_, f)| parts.unchecked.contains(f)).map(|(part, _)| part).collect(),
        };
        kept_body(body, &set, faces, edge)
    };
    let pieces = cut_off.iter().map(|set| piece(set)).collect::<Result<Vec<_>>>()?;
    Ok((pieces, Some(piece(&left)?)))
}

/// A surface body with the picked faces (by points on them; every face when none are given) turned
/// over: their normals point the other way. A solid is refused (its faces face out). The history
/// is over `[body]`: each face is the body's, turned over or not.
pub fn reverse_faces(body: &Body, at: &[Vec3]) -> Result<Body> {
    body.require_brep("reverse normal")?;
    crate::checks::reverse_faces(body.is_surface())?;
    let chosen = picked_faces(body, at)?;
    let r = body.record();
    taken(body, r, &(0..r.faces.len()).map(|f| (f, chosen.contains(&f))).collect::<Vec<_>>())
}

/// A body with some of its faces (indices in its face order) taken away and the gap left open: a
/// surface body of the faces left. Deleting every face is refused. The history is over `[body]`:
/// each face left is the body's. The lines the body's faces were split along on purpose stay, as
/// through a healed delete, so the pieces of another split face stay apart through a further
/// Delete Face.
pub fn remove_faces(body: &Body, faces: &[usize]) -> Result<Body> {
    Ok(faces_taken_away(body, faces)?.inherit_split_lines(&[body]))
}

/// [`remove_faces`] without the body's split lines: for a step inside another operation whose
/// body carries lines that operation does not keep (a Surface Trim's split, whose new edges are
/// its cut, not lines split on purpose).
pub(crate) fn faces_taken_away(body: &Body, faces: &[usize]) -> Result<Body> {
    body.require_brep("Delete Face")?;
    crate::checks::remove_faces(faces)?;
    // Solidcore's operation, on its own form of the body.
    let r = body.kernel_record();
    let left: Vec<(usize, bool)> = (0..r.faces.len()).filter(|f| !faces.contains(f)).map(|f| (f, false)).collect();
    if left.is_empty() {
        return Err(invalid("that would delete every face of the body: to remove the body, select the body itself (not its faces) and delete it"));
    }
    // The faces left are the body's own: those read from a file still name the file's face.
    Ok(crate::ops::carry_imported_sources(taken(body, r, &left)?, &[body], |_| true))
}

/// `h`, a history over one record whose faces and edges came from the parts `c` numbers, carried
/// to the records `offsets` took them from: each face origin through `face`, each edge origin to
/// the record edge it was (`None` where an origin has no record behind it).
fn carried(h: &History, c: &Canonical, offsets: &Offsets, operands: usize, face: impl Fn(usize, usize) -> FaceOrigin) -> Option<History> {
    let back = |o: FaceOrigin| -> std::result::Result<FaceOrigin, ()> {
        match o {
            FaceOrigin::Face { face: f, .. } => c.faces.get(f).and_then(|p| owner(offsets, *p, 0)).map(|(k, i)| face(k, i)).ok_or(()),
            other => Ok(other),
        }
    };
    let faces = h
        .faces
        .iter()
        .map(|f| Some(FaceProv { origins: f.origins.iter().map(|o| back(*o).ok()).collect::<Option<_>>()?, change: f.change }))
        .collect::<Option<Vec<_>>>()?;
    let edges = h
        .edges
        .iter()
        .map(|e| {
            let origins = e
                .origins
                .iter()
                .map(|o| match o {
                    EdgeOrigin::Edge { edge, .. } => {
                        let (operand, edge) = c.edges.get(*edge).and_then(|p| owner(offsets, *p, 1))?;
                        Some(EdgeOrigin::Edge { operand, edge })
                    }
                    EdgeOrigin::Meet { a, b } => Some(EdgeOrigin::Meet { a: a.try_map(back).ok()?, b: b.try_map(back).ok()? }),
                })
                .collect::<Option<_>>()?;
            Some(EdgeProv { faces: e.faces.clone(), origins })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(History { operands, faces, edges })
}

/// The joined record `c` with each edge of one input split exactly at every vertex of another
/// input that lies on it within `tol` (away from the edge's own ends), so that a sheet's corner
/// on another's edge is a vertex of both and the sheets sew there (`Brep::split_edges`); `c`'s
/// maps carried through.
fn without_t_junctions(c: Canonical, offsets: &Offsets, tol: f64) -> Result<Canonical> {
    without_t_junctions_noted(c, offsets, tol, Lookup::Near).map(|(c, _)| c)
}

/// Which vertices [`without_t_junctions_noted`] measures from an edge; both find the same splits.
#[derive(Clone, Copy)]
enum Lookup {
    /// Those near its box ([`NearPoints`]).
    Near,
    /// Every one.
    #[cfg(test)]
    All,
}

/// [`without_t_junctions`], with each split it made: the edge of `c` it split (its index in `c`
/// as it came in) and the point of the vertex it split it at.
fn without_t_junctions_noted(c: Canonical, offsets: &Offsets, tol: f64, lookup: Lookup) -> Result<(Canonical, Vec<(usize, [f64; 3])>)> {
    let r = &c.brep;
    let input_of_edge: Vec<Option<usize>> = c.edges.iter().map(|p| owner(offsets, *p, 1).map(|(k, _)| k)).collect();
    let mut input_of_vertex: Vec<Option<usize>> = vec![None; r.vertices.len()];
    for (e, k) in r.edges.iter().zip(&input_of_edge) {
        for v in e.vertices {
            if let Some(slot) = input_of_vertex.get_mut(v as usize) {
                *slot = slot.or(*k);
            }
        }
    }
    let point = |v: u32| r.vertices.get(v as usize).map(|x| Vec3::new(x.point[0], x.point[1], x.point[2]));
    let points: Vec<Vec3> = r.vertices.iter().map(|x| v3(x.point)).collect();
    let nearby = NearPoints::new(&points);
    let mut splits: Vec<(u32, f64)> = Vec::new();
    let mut noted: Vec<(usize, [f64; 3])> = Vec::new();
    for (e, (edge, ke)) in r.edges.iter().zip(&input_of_edge).enumerate() {
        if crate::blend::cancelled() {
            return Err(crate::watch::cancelled_error("stitch"));
        }
        let Ok(curve) = ExactCurve::read(edge.parameters()) else { continue };
        let ends: Vec<Vec3> = edge.vertices.iter().filter_map(|v| point(*v)).collect();
        // Only vertices within a chord's reach of the edge's samples can lie on it.
        let [a, z] = edge.interval;
        let samples: Vec<Vec3> = (0..=SAMPLES).filter_map(|k| curve.point(a + (z - a) * k as f64 / SAMPLES as f64)).collect();
        let reach = samples.windows(2).map(|w| w[0].dist(w[1])).fold(0.0, f64::max) + tol;
        // The distance to the enclosing box is a lower bound on the
        // distance to every sample. Retain the same narrow tests and order.
        let envelope =
            (!samples.is_empty() && samples.iter().all(|p| p.is_finite())).then(|| samples.iter().copied().collect::<solidcraft_geom::Aabb3>());
        // Each vertex found on the edge: the search's parameter and the knot it is snapped to.
        let mut found: Vec<(f64, f64)> = Vec::new();
        // The same tests in the same order, on the vertices that can pass the first of them.
        let candidates = match (lookup, &envelope) {
            (Lookup::Near, Some(bounds)) => nearby.near(bounds, reach),
            _ => (0..points.len()).collect(),
        };
        for v in candidates {
            let (Some(&p), Some(kv)) = (points.get(v), input_of_vertex.get(v)) else { continue };
            if kv == ke
                || (p.is_finite() && envelope.is_some_and(|bounds| p.dist(p.max(bounds.min).min(bounds.max)) > reach))
                || ends.iter().any(|q| q.dist(p) <= tol)
                || samples.iter().all(|q| q.dist(p) > reach)
            {
                continue;
            }
            if let Some(t) = nearest_parameter(&curve, edge.interval, p).filter(|(_, d)| *d <= tol).map(|(t, _)| t) {
                found.push((t, on_own_knot(edge, &curve, t, p, tol)));
                if let Some(x) = r.vertices.get(v) {
                    noted.push((e, x.point));
                }
            }
        }
        for t in cut_parameters(&found) {
            splits.push((index(e)?, t));
        }
    }
    if splits.is_empty() {
        return Ok((c, noted));
    }
    let split = solidcraft_geom::brep::split_edges(r, &splits, &crate::record_geometry::RecordGeometry)
        .map_err(|e| failed(format!("stitch: splitting edges at the other sheets' vertices: {e}")))?;
    let unchecked = unchecked_among(&split.faces.iter().map(|f| *f as usize).collect::<Vec<_>>(), &c.unchecked);
    let faces =
        split.faces.iter().map(|f| c.faces.get(*f as usize).copied().ok_or_else(|| failed("stitch: a face reference"))).collect::<Result<_>>()?;
    let edges =
        split.edges.iter().map(|e| c.edges.get(*e as usize).copied().ok_or_else(|| failed("stitch: an edge reference"))).collect::<Result<_>>()?;
    Ok((Canonical { brep: split.brep, faces, edges, unchecked }, noted))
}

/// The parameters to cut one edge at, from each vertex found on it: the search's parameter and
/// the knot [`on_own_knot`] snapped it to. Two vertices apart near one knot would both snap to
/// it and be cut as one: each keeps its own parameter then, so both junctions are cut; a lone
/// vertex at a knot snaps to it.
fn cut_parameters(found: &[(f64, f64)]) -> Vec<f64> {
    found
        .iter()
        .map(|&(t, snapped)| {
            let shared = snapped != t && found.iter().any(|&(u, s)| s == snapped && u != t);
            if shared { t } else { snapped }
        })
        .collect()
}

/// `t`, the parameter the search found for `p` on `edge`, as the curve's own knot when one is
/// as near `p` (within `tol`) and next to `t`: a vertex placed on a knot (a fill's side ending
/// there) splits the edge exactly there, not a search's rounding off it, which SMLib took for
/// a curve of unclamped ends (#27981).
fn on_own_knot(edge: &b::Edge, curve: &ExactCurve, t: f64, p: Vec3, tol: f64) -> f64 {
    let knots = match edge.parameters() {
        b::Curve::Spline { knots, .. } | b::Curve::RationalSpline { knots, .. } => knots.as_slice(),
        _ => return t,
    };
    let [a, z] = edge.interval;
    let near = 1e-6 * (z - a).abs();
    knots
        .iter()
        .copied()
        .filter(|k| *k > a && *k < z && (k - t).abs() <= near)
        .min_by(|x, y| (x - t).abs().total_cmp(&(y - t).abs()))
        .filter(|k| curve.point(*k).is_some_and(|q| q.dist(p) <= tol))
        .unwrap_or(t)
}

/// Samples along an edge for finding the points of it near a vertex.
const SAMPLES: usize = 64;

/// The parameter of the curve's point nearest `p` inside `interval`, and the distance: the
/// nearest of evenly spaced samples, then a golden-section search between its neighbours.
pub(crate) fn nearest_parameter(c: &ExactCurve, interval: [f64; 2], p: Vec3) -> Option<(f64, f64)> {
    nearest_parameter_in(c, interval, p, SAMPLES)
}

/// [`nearest_parameter`] from `samples` evenly spaced samples: a curve of many spans needs
/// several in each, or the search can settle beside the point on the wrong span.
pub(crate) fn nearest_parameter_in(c: &ExactCurve, [a, b]: [f64; 2], p: Vec3, samples: usize) -> Option<(f64, f64)> {
    let samples = samples.max(1);
    let dist = |t: f64| c.point(t).map_or(f64::INFINITY, |q| q.dist(p));
    let at = |k: usize| a + (b - a) * k as f64 / samples as f64;
    // Each sample's distance once: comparing pairs measured the leader again at every step,
    // twice the curve points (an extrusion's history matched seeds to spline edges sampled
    // eight times a span: 3 million span evaluations on a 590 ms extrude, T-7072).
    let best = (0..=samples).map(|k| (k, dist(at(k)))).min_by(|x, y| x.1.total_cmp(&y.1)).map(|(k, _)| k)?;
    let (mut lo, mut hi) = (at(best.saturating_sub(1)), at((best + 1).min(samples)));
    let ratio = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..80 {
        let (x, y) = (hi - ratio * (hi - lo), lo + ratio * (hi - lo));
        if dist(x) < dist(y) {
            hi = y;
        } else {
            lo = x;
        }
    }
    let t = 0.5 * (lo + hi);
    (t > a && t < b).then(|| (t, dist(t)))
}

/// Sew surface bodies along edges that coincide (within `tol`; the bodies' working tolerance when
/// not positive): one body, a solid when the faces close up. SMLib turns the faces so that
/// neighbours agree (outward on a solid). The result's history is over `bodies`: each face the one
/// it was sewn from, each edge the edges sewn into it.
pub fn stitch(bodies: &[&Body], tol: f64) -> Result<Body> {
    stitch_using(bodies, tol, Sew::Construction, false, None)
}

/// [`stitch`] for sheets a user sees each side of (Midsurface's): where more than two end on one
/// seam, two that run on into each other across it are joined there if the order they are picked
/// in left them facing opposite ways (`solidcore_ops::stitch::stitch_sheets`).
pub fn stitch_sheets(bodies: &[&Body], tol: f64) -> Result<Body> {
    stitch_using(bodies, tol, Sew::Sheets, false, None)
}

/// [`stitch_sheets`] with every seam more than two sheets end on joined by one rule, whatever order
/// `bodies` come in: the two that run straightest on into each other
/// (`solidcore_ops::stitch::stitch_sheets_straight_on`). The faces are numbered in the order of
/// `bodies`, those that are joined together: the sewing's own order goes by which sheets it joins
/// first, and that changes with the angle between them.
pub fn stitch_sheets_straight_on(bodies: &[&Body], tol: f64) -> Result<Body> {
    let places: Vec<usize> = (0..bodies.len()).collect();
    stitch_using(bodies, tol, Sew::StraightOn, false, Some(&places))
}

/// Sew for the explicit Sew command, using its requested gap limit in both sewing passes. A gap
/// wider than a body may have is refused ([`within_widest_gap`]). With no limit requested (`tol`
/// not positive) it joins as [`stitch`] does: the working tolerance is this adapter's own choice,
/// not a gap the user asked to keep open, so edges that meet within their own stated tolerances (a
/// tangent Boundary Surface's fitted side on the wall it follows) join.
pub fn stitch_at_requested_tolerance(bodies: &[&Body], tol: f64) -> Result<Body> {
    stitch_using(bodies, tol, Sew::Requested, false, None)
}

/// [`stitch_at_requested_tolerance`], joining sheets at a seam as [`stitch_sheets`] does.
pub fn stitch_sheets_at_requested_tolerance(bodies: &[&Body], tol: f64) -> Result<Body> {
    stitch_using(bodies, tol, Sew::RequestedSheets, false, None)
}

/// [`stitch`] for the faces of a file's solid, as the STEP reader sews them: the sewn body, and
/// SMLib's check of it where it fails for more than the curves the faces brought. It is the
/// reader's to say then that the part needs repair, as it says of a part it did not sew. Nothing
/// is left to the end of the feature that reads the file, so the import is the same inside an
/// evaluation, outside one, and taken from the import store, which reads and sews nothing.
///
/// In a part with very long edges, the long ones are sewn by the sampled distance of their trims,
/// which a proof takes minutes for each.
pub(crate) fn stitch_as_read(bodies: &[&Body], tol: f64) -> Result<(Body, Option<solidcraft_smlib::CheckReport>)> {
    stitch_judged(bodies, tol, Sew::Imported, false, None)
}

/// Which of the kernel's sewings a stitch runs.
#[derive(Clone, Copy)]
enum Sew {
    /// Pieces an operation made, joined in their order.
    Construction,
    /// [`Sew::Construction`] with the body's tolerance left as the stitch gives it.
    Uncovered,
    /// Sheets a user sees each side of ([`stitch_sheets`]).
    Sheets,
    /// Midsurface's ([`stitch_sheets_straight_on`]).
    StraightOn,
    /// The Sew command's ([`stitch_at_requested_tolerance`]).
    Requested,
    /// The Sew command's, for sheets a user sees each side of
    /// ([`stitch_sheets_at_requested_tolerance`]).
    RequestedSheets,
    /// [`Sew::Construction`] for the faces a file's import read ([`stitch_as_read`]), which judges the
    /// check itself.
    Imported,
}

/// [`stitch`], the result's faces numbered by the `rank` of the body each came from (one rank a
/// body, lowest first), as far as the record's order allows: a shell's faces stay together. The
/// sewing numbers them by how the bodies met, which a caller that has to keep an earlier
/// numbering cannot rely on.
pub fn stitch_ranked(bodies: &[&Body], tol: f64, rank: &[usize]) -> Result<Body> {
    stitch_using(bodies, tol, Sew::Construction, false, Some(rank))
}

/// The body each face of `bodies` sewn as [`stitch`] sews them comes from, in the sewn body's
/// face order, whether or not the check would take that body; `None` where the sewing keeps no
/// history. For numbering another body's faces like it ([`stitch_ranked`]).
pub fn stitch_order(bodies: &[&Body], tol: f64) -> Result<Option<Vec<usize>>> {
    let (c, offsets, tol) = joined_for_stitch(bodies, tol)?;
    let (_, h) = imp::stitched_unchecked(&c, tol)?;
    let body_of = |f: &FaceProv| {
        f.origins.iter().find_map(|o| match o {
            FaceOrigin::Face { face, .. } => c.faces.get(*face).and_then(|p| owner(&offsets, *p, 0)).map(|(k, _)| k),
            _ => None,
        })
    };
    Ok(h.and_then(|h| h.faces.iter().map(body_of).collect()))
}

/// The distance [`stitch`] pairs the edges of `bodies` at when asked for `tol`: `tol`, or the
/// working tolerance of the largest of them where that is not positive. What is asked of the sewn
/// body afterwards is asked at this distance: the sewn body itself can be far larger.
#[must_use]
pub fn stitch_distance(bodies: &[&Body], tol: f64) -> f64 {
    pairing_distance(bodies.iter().map(|b| b.size()).fold(0.0, f64::max), tol)
}

/// The distance a stitch asked for `tol` pairs edges at: `tol`, or for bodies of `size` their
/// working tolerance where it is not positive.
fn pairing_distance(size: f64, tol: f64) -> f64 {
    if tol.is_finite() && tol > 0.0 { tol } else { stitch_reach(size) }
}

/// [`stitch`] (with `requested`, [`stitch_at_requested_tolerance`]) for a result that stays a
/// surface: where its shells close it holds nothing, as [`as_surface`] makes a solid, so
/// [`Body::is_surface`] says a surface and its volume is 0. A later stitch of it makes the solid.
/// Its faces, edges and history are the stitch's. With `one_way`, sheets are joined at a seam as
/// [`stitch_sheets`] does.
pub fn stitch_as_surface(bodies: &[&Body], tol: f64, requested: bool, one_way: bool) -> Result<Body> {
    let sew = match (requested, one_way) {
        (false, false) => Sew::Construction,
        (false, true) => Sew::Sheets,
        (true, false) => Sew::Requested,
        (true, true) => Sew::RequestedSheets,
    };
    stitch_using(bodies, tol, sew, true, None)
}

/// A stitch's result `body` with nothing inside ([`emptied`]), in the same order. The stitch's
/// own verdict on it, which reads its faces and edges alone, stands.
fn kept_a_surface(body: Body) -> Result<Body> {
    let Some(record) = emptied(body.record()) else { return Ok(body) };
    let passed = body.known.lock().is_ok_and(|k| k.stitch_passed);
    let out = Body::from_smlib_record_unchecked(record, body.unchecked_faces())?;
    if passed {
        crate::validation::know(&out, |k| k.stitch_passed = true);
    }
    Ok(out)
}

/// How far apart two edges may lie for a stitch asked for no tolerance to sew them, of bodies the
/// largest of which is `size` across.
pub(crate) fn stitch_reach(size: f64) -> f64 {
    size * 1e-6 + 1e-6
}

/// The faces of `bodies` as one record to sew, and the tolerance to sew it at (`tol`, or the
/// bodies' working tolerance when not positive).
fn joined_for_stitch(bodies: &[&Body], tol: f64) -> Result<(Canonical, Offsets, f64)> {
    crate::checks::stitch(bodies.len())?;
    for b in bodies {
        b.require_brep("stitch")?;
    }
    let tol = stitch_distance(bodies, tol);
    let records: Vec<&Brep> = bodies.iter().map(|b| b.kernel_record().as_ref()).collect();
    let (parts, offsets) = Parts::joined(&records)?;
    let parts = parts.with_unchecked(&offsets, &bodies.iter().map(|b| b.unchecked_faces()).collect::<Vec<_>>());
    let c = without_t_junctions(parts.canonical()?, &offsets, tol)?;
    Ok((c, offsets, tol))
}

fn stitch_using(bodies: &[&Body], tol: f64, sew: Sew, stays_surface: bool, rank: Option<&[usize]>) -> Result<Body> {
    stitch_judged(bodies, tol, sew, stays_surface, rank).map(|(body, _)| body)
}

/// The stitch, its check judged as the evaluation's mode says, or by the caller
/// ([`stitch_as_read`]), who alone is given a check that fails.
fn stitch_judged(
    bodies: &[&Body],
    tol: f64,
    sew: Sew,
    stays_surface: bool,
    rank: Option<&[usize]>,
) -> Result<(Body, Option<solidcraft_smlib::CheckReport>)> {
    let command = matches!(sew, Sew::Requested | Sew::RequestedSheets);
    // Only a limit someone gave is a hard one (#38961).
    let given = tol.is_finite() && tol > 0.0;
    let sew = match sew {
        Sew::Requested if !given => Sew::Construction,
        Sew::RequestedSheets if !given => Sew::Sheets,
        sew => sew,
    };
    let (c, offsets, tol) = joined_for_stitch(bodies, tol)?;
    // Each face of the joined record by its body's rank.
    let rank: Option<Vec<usize>> = rank.map(|rank| {
        let of = |part: &usize| owner(&offsets, *part, 0).and_then(|(k, _)| rank.get(k).copied()).unwrap_or(usize::MAX);
        c.faces.iter().map(of).collect()
    });
    // Before the check left to the feature's end is kept with it: that check is of the body kept.
    let kept = |body: Body| if stays_surface { kept_a_surface(body) } else { Ok(body) };
    // Under an evaluation that checks each kept body at its feature's end, the stitch leaves its
    // check there, with its operands: the carried-fault verdict (`check_kept`) needs them, as a
    // sweep's or a boolean's does. The other modes check here.
    let mut fails = None;
    let (body, h) = if matches!(sew, Sew::Imported) {
        let (body, h, check) = imp::stitched_as_read(&c.brep, &c.unchecked, tol, sew)?;
        fails = check;
        (body, h)
    } else if crate::validation::step() == crate::validation::Step::Defer {
        // A result the stitch's check passes as made is kept checked; only one it refuses is left
        // to the feature's end, where the carried-fault verdict judges it with its operands.
        let (body, h, valid) = imp::stitched_deferred(&c, tol, sew, rank.as_deref())?;
        let body = kept(body)?;
        (if valid { body } else { body.left_unchecked("SMLib stitch", bodies) }, h)
    } else {
        let (body, h) = imp::stitched(&c.brep, &c.unchecked, tol, sew, rank.as_deref())?;
        (kept(body)?, h)
    };
    if command {
        within_widest_gap(body.record())?;
    }
    let h = h.and_then(|h| carried(&h, &c, &offsets, bodies.len(), |operand, face| FaceOrigin::Face { operand, face }));
    Ok((body.with_checked_history(h, &record::counts(bodies)), fails))
}

/// Refuses a stitch's result sewn across a wider gap than a body may have: above a tolerance of
/// [`solidcraft_smlib::flat::MAX_TOLERANCE`] nothing can measure the body or work on it. The
/// message names no size, because a tolerance doesn't tell the gap: it is twice the gap where two
/// straight edges meet, four times or more round a corner or a closed seam, and as wide as the
/// sheet where a sheet's own corners were joined.
fn within_widest_gap(record: &Brep) -> Result<()> {
    let mut tolerances = record.edges.iter().map(|e| e.tolerance).chain(record.vertices.iter().map(|v| v.tolerance));
    if tolerances.all(|t| t <= solidcraft_smlib::flat::MAX_TOLERANCE) {
        return Ok(());
    }
    Err(invalid(
        "stitch: a gap that would be joined is too wide to close. Move the surfaces closer together, use a smaller tolerance, or fill the gap with a surface first",
    ))
}

/// [`stitch`] at `tol` exactly, taking a result whose SMLib check fails no more tests than the
/// bodies' own records do, leaving out the tests `exempt` (by SMLib's test number): Repair Part
/// sews parts SMLib's check already finds fault with (an import's edges off their faces), and
/// an edge sewn across a gap carries that gap as its own tolerance. If stitching introduces new
/// `SmBrep::Test #0-#4 Bad Gap` failures curable within `repair_gap` by
/// [`crate::tolerance_heal::repair_bad_gaps`], the post-stitch gap repair is applied before
/// judging the result against the input.
pub(crate) fn stitch_no_worse(bodies: &[&Body], tol: f64, repair_gap: f64, exempt: &[u32]) -> Result<(Body, Option<crate::GapRepair>)> {
    if bodies.is_empty() {
        return Err(invalid("nothing to stitch"));
    }
    for b in bodies {
        b.require_brep("stitch")?;
    }
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("a stitch tolerance must be positive"));
    }
    if !(repair_gap.is_finite() && repair_gap > 0.0) {
        return Err(invalid("a repair gap must be positive"));
    }
    let records: Vec<&Brep> = bodies.iter().map(|b| b.record()).collect();
    let (parts, offsets) = Parts::joined(&records)?;
    let parts = parts.with_unchecked(&offsets, &bodies.iter().map(|b| b.unchecked_faces()).collect::<Vec<_>>());
    let c = without_t_junctions(parts.canonical()?, &offsets, tol)?;
    let (body, h, gap_repair) = imp::stitched_no_worse(&c, tol, repair_gap, exempt)?;
    let h = h.and_then(|h| carried(&h, &c, &offsets, bodies.len(), |operand, face| FaceOrigin::Face { operand, face }));
    Ok((body.with_checked_history(h, &record::counts(bodies)), gap_repair))
}

/// A surface body thickened into a solid: offset along the faces' normals by `thickness`
/// (negative: against them), or by half each way when `symmetric`, by SMLib's thicken
/// ([`crate::offset_backend::thicken`]). A closed single-shell sheet becomes a hollow two-shell
/// solid.
pub fn thicken(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    thicken_walls(body, thickness, symmetric, Walls::default())
}

/// [`thicken`], and where two flat faces of the sheet turn by less than half a degree beside
/// another sheet, their offsets share the edge they meet in ([`Walls::creases_meet`]). A wall that
/// stands on several edges says so at every angle ([`Walls::every_wall`]): two nearly flat faces'
/// walls are made one by one and two others' by SMLib, which leaves theirs without an origin.
///
/// # Errors
/// Those of [`thicken`].
pub fn thicken_creases_meet(body: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
    thicken_walls(body, thickness, symmetric, Walls { creases_meet: true, every_wall: true })
}

/// What [`thicken_walls`] does beyond [`thicken`], which saved designs were made with.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Walls {
    /// A wall that stands on several of the sheet's edges is recorded as made in place of each of
    /// them ([`crate::offset_backend::thicken_walls`]).
    pub(crate) every_wall: bool,
    /// Walls that unite with an edge beside the line its two flat faces meet in
    /// ([`has_misplaced_crease`]) are made again with the edge on it (#43010).
    pub(crate) creases_meet: bool,
}

/// [`thicken`], as `how` says.
pub(crate) fn thicken_walls(body: &Body, thickness: f64, symmetric: bool, how: Walls) -> Result<Body> {
    body.require_brep("thicken")?;
    // SMLib's import gives each face its record's side in its surface, which SMLib thickens along;
    // its thicken grows a sheet one way, so a sheet whose faces face apart is refused by name.
    if let Some([a, b]) = solidcore_ops::record_check::faces_facing_apart(body.kernel_record()) {
        return Err(invalid(format!(
            "not supported yet: thickening a sheet whose faces face different ways (faces {a} and {b}): turn them to one side with Reverse Normal first"
        )));
    }
    // A closed surface that holds nothing is thickened as its solid is: a wall on its shell.
    let solid = filled(body)?;
    let body = solid.as_ref().unwrap_or(body);
    if !body.is_surface() {
        let r = body.kernel_record();
        if r.shells.len() != 1 || r.regions.iter().skip(1).any(|g| g.void) {
            return Err(invalid("thicken: cannot thicken a closed body that has multiple shells or an inner cavity"));
        }
    }
    // SMLib's limit, which it reports only as "invalid argument".
    if thickness.is_finite() && thickness.abs() > 1e6 {
        return Err(invalid("thicken: the thickness must be at most 1000000 mm either way"));
    }
    if body.is_surface() {
        let sheets = Pieces::of(body.record(), &[]);
        let meetings = meetings(body)?;
        if let Some(m) = meetings.iter().find(|m| m.others.iter().any(|&o| sheets.piece_of(o) == sheets.piece_of(m.face))) {
            return Err(refused_where_sheet_comes_back(body, m.at));
        }
        if sheets.count > 1 {
            let walls =
                thicken_sheet_by_sheet(body, &sheets, thickness, symmetric, how).map_err(|refused| with_ways_out(body, symmetric, refused))?;
            // Only a centred wall can recover a mitre across an open seam. Keep
            // junctions (#37023) and walls that stayed apart sheet by sheet.
            if !symmetric || !meetings.is_empty() || walls.material_region_count() >= sheets.count {
                return Ok(walls);
            }
            return match mitred_walls(body, thickness, &walls, how.every_wall) {
                Ok(Some(whole)) => Ok(whole),
                Err(e @ KernelError::Stopped(_)) => Err(e),
                Ok(None) | Err(_) => Ok(walls),
            };
        }
    }
    let in_runs = || match thicken_run_by_run(body, thickness, symmetric, how) {
        Ok(Some(whole)) => Some(Ok(whole)),
        Err(e @ KernelError::Stopped(_)) => Some(Err(e)),
        Ok(None) | Err(_) => None,
    };
    let whole = |wall: Body| with_every_face(body, &|_| thickness, symmetric, wall);
    // (each refusal's code is read at once: what is tried next may fail in the kernel too, with a
    // code of its own)
    let (refused, code, came_short) = match imp::thicken(body, thickness, symmetric, how.every_wall) {
        Ok(wall) => {
            let lost = loses_a_face(body, &wall);
            let missing = match whole(wall) {
                Ok(wall) if !lost => return Ok(wall),
                Ok(_) => failed(
                    "thicken: the wall would come out without some of the sheet's faces, where a fold ends and the sheet runs on flat: \
                     unstitch the sheet, thicken its faces one by one, then join them with Combine",
                ),
                Err(e @ KernelError::Stopped(_)) => return Err(e),
                Err(missing) => missing,
            };
            let code = crate::failure::code_for(&missing);
            if let Some(done) = in_runs() {
                return done;
            }
            (missing, code, true)
        }
        Err(refused) => {
            let code = crate::failure::code_for(&refused);
            (refused, code, false)
        }
    };
    // SMLib may still build with the proofs what it refused without them (a symmetric wall
    // of 0.005 mm): the certified run that follows tries that first, and only what it refuses
    // too is built face by face. Its answer isn't this refusal, so this one isn't final.
    if crate::rigor::certified_retry_follows() {
        crate::rigor::worded_by_rigor();
        return Err(refused);
    }
    match flat_walls(body, thickness, symmetric).map(whole) {
        Some(Err(stopped @ KernelError::Stopped(_))) => return Err(stopped),
        Some(Ok(walls)) => return Ok(walls),
        Some(Err(_)) | None => {}
    }
    // (a wall that came out short was tried so already)
    let runs = if came_short { None } else { in_runs() };
    runs.unwrap_or_else(|| Err(with_ways_out(body, symmetric, crate::failure::with_code(refused, code))))
}

/// Whether `wall`, the thickened `sheet`, has no face left of one of the sheet's faces: neither
/// the face nor its offset (#41938). One of the two may go where a tight bend closes up on its
/// inside; both are gone only where the wall leaves a part of the sheet out. A wall without
/// history says nothing.
fn loses_a_face(sheet: &Body, wall: &Body) -> bool {
    let Some(history) = wall.history() else { return false };
    let mut kept = vec![false; sheet.face_count()];
    for origin in history.faces.iter().flat_map(|f| &f.origins) {
        if let FaceOrigin::Face { operand: 0, face } | FaceOrigin::Offset { operand: 0, face } = *origin
            && let Some(slot) = kept.get_mut(face)
        {
            *slot = true;
        }
    }
    kept.contains(&false)
}

/// [`thicken`] of a sheet in the runs its smooth seams part it into, united (#41938): where a fold
/// ends and the sheet runs on flat past it, the moved sheet comes apart, and the wall lacks what is
/// past the end or doesn't close. Both walls along a smooth seam end on the surface square to the
/// sheet there, so the runs' walls meet on it whole and are together the sheet's wall. Cut first
/// only at the seams that run into the end of a fold, then at every smooth seam. `None` where no
/// fold ends at a smooth seam, or the runs don't unite into one solid that has every face. `how` as
/// [`thicken_walls`] has it.
fn thicken_run_by_run(body: &Body, thickness: f64, symmetric: bool, how: Walls) -> Result<Option<Body>> {
    if !body.is_surface() {
        return Ok(None);
    }
    let smooth = smooth_seams(body)?;
    let at_fold_ends = seams_at_fold_ends(body.record(), &smooth);
    if !at_fold_ends.contains(&true) {
        return Ok(None);
    }
    let mut tried = 1;
    for seams in [at_fold_ends, smooth] {
        let runs = Pieces::parted(body.record(), &[], &seams);
        if runs.count <= tried || runs.count > MOST_RUNS {
            continue;
        }
        tried = runs.count;
        match thicken_sheet_by_sheet(body, &runs, thickness, symmetric, how) {
            Ok(whole) if !whole.is_surface() && whole.material_region_count() == 1 && !loses_a_face(body, &whole) => {
                match with_every_face(body, &|_| thickness, symmetric, whole) {
                    Ok(whole) => return Ok(Some(whole)),
                    Err(e @ KernelError::Stopped(_)) => return Err(e),
                    Err(_) => {}
                }
            }
            Err(e @ KernelError::Stopped(_)) => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(None)
}

/// By edge of `body`: whether it is a seam two faces share smoothly, all along it.
fn smooth_seams(body: &Body) -> Result<Vec<bool>> {
    let r = body.record();
    let shared: Vec<usize> =
        r.edges.iter().enumerate().filter(|(_, e)| matches!(e.uses.as_slice(), [u, v] if u.face != v.face)).map(|(e, _)| e).collect();
    let form = body.ops_body().ok_or_else(|| failed("thicken: the sheet has no kernel form"))?;
    let (ops, order) = &*form;
    let found = solidcore_ops::tangent::edges_smooth_ordered(ops, order, &shared, SMOOTH_SEAM)
        .map_err(|e| crate::body::ops_failure("thicken: the sheet's smooth seams", e))?;
    let mut smooth = vec![false; r.edges.len()];
    for (e, found) in shared.into_iter().zip(found) {
        if let Some(slot) = smooth.get_mut(e) {
            *slot = found == Some(true);
        }
    }
    Ok(smooth)
}

/// Those of the `smooth` seams that run into the end of a fold: a corner where just one of the
/// seams there is sharp, so the fold does not go on past it. A round face's own seam is no fold.
fn seams_at_fold_ends(r: &Brep, smooth: &[bool]) -> Vec<bool> {
    let is_smooth = |e: usize| smooth.get(e).copied().unwrap_or(false);
    let mut folds: BTreeMap<u32, usize> = BTreeMap::new();
    let two_faces = |edge: &b::Edge| matches!(edge.uses.as_slice(), [u, v] if u.face != v.face);
    for (_, edge) in r.edges.iter().enumerate().filter(|(e, edge)| two_faces(edge) && !is_smooth(*e)) {
        for v in edge.vertices {
            *folds.entry(v).or_default() += 1;
        }
    }
    r.edges.iter().enumerate().map(|(e, edge)| is_smooth(e) && edge.vertices.iter().any(|v| folds.get(v) == Some(&1))).collect()
}

/// How many points of each face [`with_every_face`] asks for, taken over the sheet, and how many
/// of a sheet of many faces (each still gives one at least).
const ASKED_A_FACE: usize = 8;
const ASKED_A_SHEET: usize = 2048;

/// `wall`, thickened from `sheet` by `thickness` at each of its points (half each way where
/// `symmetric`; [`crate::thicken_tapered`]'s changes from place to place), or its refusal where
/// part of the sheet is left out of it (#41938: a floor beside one with walls went missing
/// from a valid solid). To one side the sheet is the wall's own skin, half each way it runs through
/// the middle, so no point of it is ever outside a whole wall, however short a face or sharp a
/// fold. Points spread over every face are asked, larger faces more of them, off its rim. One that
/// reads as outside is no proof: on a curved wall the kernel can misread every point of a patch.
/// So the wall's skins are looked for there too, and the part is missing only where they aren't on
/// both sides of it ([`skins_at`]). A wall that can't be asked passes: nothing shows it is wrong.
pub(crate) fn with_every_face(sheet: &Body, thickness: &dyn Fn(Vec3) -> f64, symmetric: bool, wall: Body) -> Result<Body> {
    match missing_part(sheet, thickness, symmetric, &wall) {
        Ok(None) => Ok(wall),
        Ok(Some(at)) => {
            let mm = crate::blend::trimmed_mm;
            Err(failed(format!(
                "thicken: the wall would be missing the part of the sheet at ({}, {}, {}) mm: unstitch the sheet, thicken its faces one by one, then join them with Combine",
                mm(at.x),
                mm(at.y),
                mm(at.z)
            )))
        }
        Err(stopped @ KernelError::Stopped(_)) => Err(stopped),
        Err(_) => Ok(wall),
    }
}

/// A point of `sheet` whose part of it `wall` leaves out, as [`with_every_face`] asks for it.
fn missing_part(sheet: &Body, thickness: &dyn Fn(Vec3) -> f64, symmetric: bool, wall: &Body) -> Result<Option<Vec3>> {
    let most = sheet.face_count().saturating_mul(ASKED_A_FACE).min(ASKED_A_SHEET);
    // (a spacing this small is coarsened to give the most points allowed)
    let samples = sheet.area_samples(1e-3, most, solidcraft_kernel_api::AreaPart::ALL)?;
    let asked: Vec<(usize, Vec3)> = samples.points.into_iter().filter(|p| p.area > 0.0).map(|p| (p.face, v3(p.point))).collect();
    let classes = wall.classify_points(&asked.iter().map(|&(_, at)| at).collect::<Vec<_>>())?;
    let skin: Vec<usize> = (0..wall.face_count()).collect();
    for ((face, at), _) in asked.into_iter().zip(classes).filter(|(_, class)| *class == crate::PointClass::Outside) {
        // (no normal at a pole or an apex: the face's other points say)
        let normal = match sheet.face_normal_at(face, at) {
            Ok(Some(normal)) => normal,
            Err(stopped @ KernelError::Stopped(_)) => return Err(stopped),
            Ok(None) | Err(_) => continue,
        };
        let thickness = thickness(at);
        let near = wall.closest_to_points(&skin, &skins_at(at, normal, thickness, symmetric))?;
        if !near.iter().all(|near| near.is_some_and(|near| near.distance <= 0.1 * thickness.abs())) {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// Where the two skins of a sheet's wall are at its point `at`, where it faces `normal`: on the
/// sheet and `thickness` from it, or half of that to either side of it.
fn skins_at(at: Vec3, normal: Vec3, thickness: f64, symmetric: bool) -> [[f64; 3]; 2] {
    let parts = if symmetric { [0.5, -0.5] } else { [0.0, 1.0] };
    parts.map(|part| a3(at + normal * (part * thickness)))
}

/// `refused`, the kernel's failure to thicken the sheet `body`, with what else to try where it has
/// two faces or more, each flat or a cylinder's. Thickened one by one, half to each side, every
/// face's wall reaches over its neighbours' at the seams, so Combine joins them into one solid
/// (#41784); to one side only, two walls can meet in no more than a line. Where one side of the
/// sheet is refused the other may build. Any other refusal, one that says what to change among
/// them, is left as it is, and so is one that names this way already: from a sheet of `body`
/// thickened by itself, or of a wall that would miss a part ([`with_every_face`]).
fn with_ways_out(body: &Body, symmetric: bool, refused: KernelError) -> KernelError {
    let unsaid = matches!(&refused, KernelError::Wrapper { note, .. } if !note.contains("thicken its faces one by one"));
    if !unsaid || !faces_thicken_one_by_one(body) {
        return refused;
    }
    let other_side = if symmetric { "" } else { ", or try the other side" };
    crate::failure::and_said(refused, &format!("; {ONE_BY_ONE}{other_side}"))
}

/// What to do with a sheet that is refused, where [`faces_thicken_one_by_one`].
const ONE_BY_ONE: &str = "Unstitch the surface, thicken its faces one by one, half to each side (Symmetric), and join the walls with Combine";

/// Whether the sheet `body` has two faces or more, each flat or a cylinder's: each thickens by
/// itself, and [`ONE_BY_ONE`] is a way out.
fn faces_thicken_one_by_one(body: &Body) -> bool {
    let faces = body.face_count();
    let plain = |face: usize| body.planar_face(face).is_some() || crate::topo::cylinder_face(body, face).is_some();
    body.is_surface() && faces >= 2 && (0..faces).all(plain)
}

/// [`thicken`] of a sheet of flat faces SMLib refuses, built face by face as
/// [`cad_geom::sheet_walls::thickened_sheet`] works it out (#38581: where a crease leans against
/// the rims, SMLib leaves the two rim walls open there). `None` for any other sheet, and where the
/// faces don't sew into one solid. Its history is over `[body]`, as [`wall_history`] has it: each rim
/// edge has a wall of its own, so `every_wall` ([`Walls`]) asks for nothing more here.
fn flat_walls(body: &Body, thickness: f64, symmetric: bool) -> Option<Body> {
    use cad_geom::sheet_walls::thickened_sheet;
    use solidcraft_kernel_api::profiles::{ProfileCurve, Profiles as _};

    let faces = flat_faces(body)?;
    let sheet = body.kernel_record();
    let points: Vec<[f64; 3]> = sheet.vertices.iter().map(|v| v.point).collect();
    let mut sides = Vec::new();
    let walls = thickened_sheet(&points, &faces, thickness, symmetric)?;
    for wall in &walls {
        let loops: Vec<ProfileCurve> = wall
            .corners
            .iter()
            .zip(wall.corners.iter().cycle().skip(1))
            .map(|(start, end)| ProfileCurve::Line { start: *start, end: *end })
            .collect();
        sides.push(crate::backend::Solidcore.planar_faces(&loops).ok()?);
    }
    let made = stitch(&sides.iter().collect::<Vec<_>>(), 0.0).ok()?;
    let solid = !made.is_surface() && made.shell_count() == 1 && made.material_region_count() == 1;
    if !solid {
        return None;
    }
    let history = wall_history(sheet, &made, &walls, symmetric);
    Some(made.with_checked_history(history, &record::counts(&[body])))
}

/// The faces of the sheet `body`, each flat with one loop of straight edges, their corners by the
/// sheet's vertices. `None` for any other body.
fn flat_faces(body: &Body) -> Option<Vec<cad_geom::sheet_walls::SheetFace>> {
    use cad_geom::sheet_walls::{SheetFace, runs_along_segment};

    if !body.is_surface() {
        return None;
    }
    let sheet = body.kernel_record();
    // A straight edge by where its curve goes: a loft's edges are B-splines even between two
    // corners, which [`Body::edge_line`] takes for no line.
    let straight = |e: &b::Edge| {
        let [start, end] = e.vertices.map(|v| sheet.vertices.get(v as usize).map(|v| v.point));
        start.zip(end).is_some_and(|(start, end)| {
            crate::point_path::curve_path(e.parameters(), e.interval).is_ok_and(|spans| runs_along_segment(&spans, [start, end]))
        })
    };
    if !sheet.edges.iter().all(straight) {
        return None;
    }
    let mut faces = Vec::new();
    for (index, face) in sheet.faces.iter().enumerate() {
        let [b::Loop::Edges { edges }] = face.loops.as_slice() else { return None };
        let normal = body.planar_face(index)?.normal();
        let corners = edges
            .iter()
            .map(|u| {
                let [start, end] = sheet.edges.get(u.edge as usize)?.vertices;
                Some(if u.forward { start } else { end } as usize)
            })
            .collect::<Option<Vec<_>>>()?;
        faces.push(SheetFace { corners, normal: [normal.x, normal.y, normal.z] });
    }
    Some(faces)
}

/// Whether two flat faces of the sheet `body` meet at a crease the kernel takes for smooth, though
/// their offsets come apart there ([`cad_geom::sheet_walls::has_shallow_crease`]).
fn turns_too_little(body: &Body, thickness: f64, symmetric: bool) -> bool {
    let reach = if symmetric { 0.5 * thickness } else { thickness };
    body.face_count() > 1
        && flat_faces(body).is_some_and(|faces| cad_geom::sheet_walls::has_shallow_crease(&faces, reach, solidcore_ops::stitch::SMOOTH_ANGLE))
}

/// Whether two flat faces of `body` that turn by less than the kernel tells from smooth share an edge
/// that lies beside the line they meet in ([`cad_geom::sheet_walls::beside_shallow_crease`]).
fn has_misplaced_crease(body: &Body) -> bool {
    let record = body.record();
    let planes: Vec<Option<[[f64; 3]; 2]>> =
        (0..body.face_count()).map(|face| body.planar_face(face).map(|plane| [a3(plane.origin), a3(plane.normal())])).collect();
    let plane = |face: u32| planes.get(face as usize).copied().flatten();
    record.edges.iter().any(|edge| {
        let [one, other] = edge.uses.as_slice() else { return false };
        let Some(planes) = plane(one.face).zip(plane(other.face)).filter(|_| one.face != other.face) else { return false };
        let ends = edge.vertices.iter().filter_map(|&v| record.vertices.get(v as usize));
        ends.into_iter().any(|end| cad_geom::sheet_walls::beside_shallow_crease(end.point, planes.into(), solidcore_ops::stitch::SMOOTH_ANGLE))
    })
}

/// The history over the sheet of `made`, sewn by [`stitch`] from `walls` one body each: each skin
/// its face (on the sheet: kept, or moved half way where the wall is symmetric) or that face's
/// offset, each rim wall made from its rim edge, and a closing triangle new, from nothing. On one
/// side only, the skin on the sheet keeps the sheet's edges. `None` where the sewing does not say
/// which wall each face is.
fn wall_history(sheet: &Brep, made: &Body, walls: &[cad_geom::sheet_walls::SheetWall], symmetric: bool) -> Option<History> {
    use cad_geom::sheet_walls::{WallFrom, same_ends};

    // The sheet's edge between two of its points.
    let edge_between = |face: usize, [a, b]: [usize; 2]| -> Option<usize> {
        let [b::Loop::Edges { edges }] = sheet.faces.get(face)?.loops.as_slice() else { return None };
        edges.iter().map(|u| u.edge as usize).find(|&e| {
            sheet.edges.get(e).is_some_and(|edge| {
                let [x, y] = edge.vertices.map(|v| v as usize);
                [x, y] == [a, b] || [x, y] == [b, a]
            })
        })
    };
    let sewn = made.history()?;
    if sewn.faces.len() != walls.len() {
        return None;
    }
    let mut seen = BTreeSet::new();
    let faces = sewn
        .faces
        .iter()
        .map(|f| {
            let [FaceOrigin::Face { operand, .. }] = f.origins[..] else { return None };
            if !seen.insert(operand) {
                return None;
            }
            Some(match walls.get(operand)?.from {
                WallFrom::Skin { face, far: true } => record::generated(vec![FaceOrigin::Offset { operand: 0, face }]),
                WallFrom::Skin { face, far: false } => record::from_face(0, face, if symmetric { Change::Modified } else { Change::Kept }),
                WallFrom::Rim { face, ends } => record::generated(vec![FaceOrigin::Edge { operand: 0, edge: edge_between(face, ends)? }]),
                WallFrom::Closing => record::generated(Vec::new()),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let ends = |r: &Brep, e: &b::Edge| -> Option<[[f64; 3]; 2]> {
        let [a, z] = e.vertices;
        Some([r.vertices.get(a as usize)?.point, r.vertices.get(z as usize)?.point])
    };
    let result = made.kernel_record();
    let edges: Vec<Vec<EdgeOrigin>> = result
        .edges
        .iter()
        .map(|e| {
            let on = (!symmetric).then(|| ends(result, e)).flatten();
            let kept = on.and_then(|on| sheet.edges.iter().position(|s| ends(sheet, s).is_some_and(|s| same_ends(s, on))));
            kept.map(|edge| EdgeOrigin::Edge { operand: 0, edge }).into_iter().collect()
        })
        .collect();
    Some(record::of_faces(result, 1, faces, &edges))
}

/// A place where more than two sheets of a surface body meet.
struct Meeting {
    /// The middle of the edge there.
    at: Vec3,
    /// A face the edge bounds.
    face: usize,
    /// The other faces the edge bounds or lies on; none where two sheets' shared edges lie along
    /// each other, which are two sheets by construction.
    others: Vec<usize>,
}

/// Where more than two sheets of `body` meet: an edge three or more faces share, or a free edge
/// lying along an edge two other faces share or across the inside of another face. Stitch leaves
/// the third sheet of such a meeting unsewn, and the web of a T unsewn to the face under it
/// (#37023). Of four sheets on an edge it may sew two pairs: an edge two faces share lying along
/// an edge two faces of another sheet ([`sheets_of`]) share is listed too. Two free edges lying
/// along each other are two sheets, and are not listed.
fn meetings(body: &Body) -> Result<Vec<Meeting>> {
    let r = body.record();
    let tol = r.edges.iter().map(|e| e.tolerance).fold(r.tolerance.max(1e-6), f64::max);
    let mut free: Vec<Vec<usize>> = vec![Vec::new(); r.faces.len()];
    for (e, edge) in r.edges.iter().enumerate() {
        if let [u] = edge.uses.as_slice()
            && let Some(list) = free.get_mut(u.face as usize)
        {
            list.push(e);
        }
    }
    let boxes = body.face_boxes();
    let near = |face: usize, p: Vec3| {
        boxes.as_ref().and_then(|b| b.get(face)).is_none_or(|b| {
            p.x >= b.min.x - tol
                && p.y >= b.min.y - tol
                && p.z >= b.min.z - tol
                && p.x <= b.max.x + tol
                && p.y <= b.max.y + tol
                && p.z <= b.max.z + tol
        })
    };
    let mut found = Vec::new();
    // Sheets sewn in pairs on one edge leave no edge free and none with three faces. An edge of
    // one sheet that comes back along its own is not listed: a fold that touches itself.
    let sheet = sheets_of(r);
    if sheet.iter().any(|s| Some(s) != sheet.first()) {
        let shared: Vec<(usize, usize)> = r
            .edges
            .iter()
            .enumerate()
            .filter_map(|(e, edge)| if let [u, _] = edge.uses.as_slice() { Some((e, u.face as usize)) } else { None })
            .collect();
        for &(e, face) in &shared {
            let Some(edge) = r.edges.get(e) else { continue };
            let points = crate::heal::curve_points(edge.parameters(), edge.interval);
            let (Some(&start), Some(&at)) = (points.first(), points.get(2)) else { continue };
            if points.iter().all(|p| p.dist(start) <= tol) {
                continue;
            }
            let mut lies = 0;
            for &p in points.iter().skip(1).take(3) {
                let along: Vec<usize> =
                    shared.iter().filter(|&&(_, o)| sheet.get(o) != sheet.get(face) && near(o, p)).map(|&(other, _)| other).collect();
                if !along.is_empty() && body.closest_to_point(&[], &along, a3(p))?.is_some_and(|c| c.distance <= tol) {
                    lies += 1;
                }
            }
            // (two of the three points, as below; every face found there is another sheet's)
            if lies >= 2 {
                found.push(Meeting { at, face, others: Vec::new() });
            }
        }
    }
    // Three points inside each free edge, each paired with every other face near it.
    let mut pairs: Vec<(usize, [f64; 3])> = Vec::new();
    let mut asked: Vec<(usize, usize, usize)> = Vec::new();
    for (e, edge) in r.edges.iter().enumerate() {
        let points = crate::heal::curve_points(edge.parameters(), edge.interval);
        let (Some(&start), Some(&at)) = (points.first(), points.get(2)) else { continue };
        let Some((u, more)) = edge.uses.split_first() else { continue };
        let face = u.face as usize;
        if more.len() > 1 {
            found.push(Meeting { at, face, others: more.iter().map(|m| m.face as usize).collect() });
        }
        // (an edge shrunk to a point, as at a cone's apex, lies along nothing)
        if !more.is_empty() || points.iter().all(|p| p.dist(start) <= tol) {
            continue;
        }
        for (k, &p) in points.iter().enumerate().skip(1).take(3) {
            for other in (0..r.faces.len()).filter(|&o| o != face && near(o, p)) {
                pairs.push((other, a3(p)));
                asked.push((e, k, other));
            }
        }
    }
    if pairs.is_empty() {
        return Ok(found);
    }
    // For each free edge and point, the sheets there besides its own, and their faces: one for
    // a face whose own free edge the point is on, two for a face that runs on past it.
    let mut sheets: std::collections::BTreeMap<(usize, usize), (usize, Vec<usize>)> = std::collections::BTreeMap::new();
    for (&(e, k, other), (hit, &(_, p))) in asked.iter().zip(body.closest_on_faces(&pairs)?.into_iter().zip(&pairs)) {
        if hit.is_none_or(|h| h.distance > tol) {
            continue;
        }
        let rim = free.get(other).map_or(&[][..], Vec::as_slice);
        let on_rim = !rim.is_empty() && body.closest_to_point(&[], rim, p)?.is_some_and(|c| c.distance <= tol);
        let here = sheets.entry((e, k)).or_default();
        here.0 += if on_rim { 1 } else { 2 };
        here.1.push(other);
    }
    for (e, edge) in r.edges.iter().enumerate() {
        let here: Vec<&Vec<usize>> = (1..4).filter_map(|k| sheets.get(&(e, k))).filter(|(n, _)| *n >= 2).map(|(_, faces)| faces).collect();
        // (two of the three points: one alone may be where the edge only crosses a sheet)
        if here.len() < 2 {
            continue;
        }
        let at = crate::heal::curve_points(edge.parameters(), edge.interval).get(2).copied();
        if let (Some(at), Some(u)) = (at, edge.uses.first()) {
            found.push(Meeting { at, face: u.face as usize, others: here.into_iter().flatten().copied().collect() });
        }
    }
    Ok(found)
}

/// The sheet each face of `r` belongs to, as the least face of it: faces joined across edges that
/// two faces share are one sheet.
fn sheets_of(r: &Brep) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..r.faces.len()).collect();
    for edge in &r.edges {
        if let [x, y] = edge.uses.as_slice() {
            join(&mut parent, x.face as usize, y.face as usize);
        }
    }
    (0..r.faces.len()).map(|f| root(&mut parent, f)).collect()
}

/// The refusal of [`thicken`] where more than two sheets meet, at the edge through `at`, and one of
/// them comes back to that edge. Neither the other side nor another thickness helps there.
fn refused_where_sheet_comes_back(body: &Body, at: Vec3) -> KernelError {
    let mm = crate::blend::trimmed_mm;
    let way_out = if faces_thicken_one_by_one(body) { ONE_BY_ONE } else { "thicken each sheet on its own" };
    invalid(format!(
        "not supported yet: thickening a sheet that comes back to the place where more than two sheets meet, at the edge through ({}, {}, {}) mm: {way_out}",
        mm(at.x),
        mm(at.y),
        mm(at.z)
    ))
}

/// Thickening together can fill the notches left by the union, but also lose a wall
/// (#40614) or fill a cavity. Preserve the union's separate solids and cavities, and
/// require both skins of every face, even when the total volume looks right. `every_wall` as
/// [`Walls`] has it.
fn mitred_walls(body: &Body, thickness: f64, walls: &Body, every_wall: bool) -> Result<Option<Body>> {
    let whole = imp::thicken(body, thickness, true, every_wall)?;
    if whole.is_surface() || whole.material_region_count() != walls.material_region_count() || whole.shell_count() != walls.shell_count() {
        return Ok(None);
    }
    // The symmetric offset history names the back skin Face and the front Offset.
    let Some(history) = whole.history() else { return Ok(None) };
    let mut skins = BTreeSet::new();
    for f in &history.faces {
        if let [origin] = f.origins.as_slice() {
            skins.insert(*origin);
        }
    }
    let both = |face| skins.contains(&FaceOrigin::Face { operand: 0, face }) && skins.contains(&FaceOrigin::Offset { operand: 0, face });
    if !(0..body.face_count()).all(both) || whole.validated_volume()? < walls.validated_volume()? || !whole.validity().is_empty() {
        return Ok(None);
    }
    Ok(crate::validation::would_keep("SMLib thicken", &whole, &[body])?.then_some(whole))
}

/// How far from flat two faces may meet at a smooth seam, in radians: as at a fillet's edge.
const SMOOTH_SEAM: f64 = 1e-4;

/// The most runs a sheet is thickened in one by one ([`thicken_run_by_run`]): each costs a wall and
/// a union, on a sheet that was refused or came out short.
const MOST_RUNS: usize = 64;

/// A sheet continues across an edge shared by two faces. Stitch can put several sheets in
/// one shell at a shared vertex. Thickening them together can turn one wall inside out, so
/// thicken each sheet on its own and unite the walls where they overlap. `how` as
/// [`thicken_walls`] has it.
///
/// SMLib takes a crease of less than half a degree for smooth: it leaves the faces' offsets apart
/// there and widens the edge to cover the gap (#43010). The union with the wall that stands on it can
/// fail on that, or leave the edge beside the line the two offsets meet in, and a fillet over it is
/// then refused. Where the walls don't unite, or into a body its check refuses, or, asked for
/// [`Walls::creases_meet`], into one with such an edge ([`has_misplaced_crease`]), the sheets with such a crease are thickened as [`flat_walls`]
/// does it, and the walls united again. What unites into a body with its edges in place stays as it
/// is, in the certified run that follows a fast one's refusal too.
fn thicken_sheet_by_sheet(body: &Body, sheets: &Pieces, thickness: f64, symmetric: bool, how: Walls) -> Result<Body> {
    let r = body.record();
    let mut groups = vec![Vec::new(); sheets.count];
    for (f, piece) in sheets.piece.iter().enumerate() {
        let group = piece.and_then(|i| groups.get_mut(i)).ok_or_else(|| invalid("thicken: a face has no sheet"))?;
        group.push((f, false));
    }
    // The wall's history over `body`, through the sheet taken from it.
    let over_body = |wall: Body, part: &Body| {
        let history = wall.history().cloned().zip(part.history()).and_then(|(mut h, inner)| h.substitute(0, inner).ok().map(|()| h));
        wall.with_checked_history(history, &record::counts(&[body]))
    };
    let parts = groups.iter().map(|picked| taken(body, r, picked)).collect::<Result<Vec<_>>>()?;
    let mut walls = Vec::with_capacity(parts.len());
    for part in &parts {
        walls.push(over_body(thicken_walls(part, thickness, symmetric, how)?, part));
    }
    let shallow: Vec<bool> = parts.iter().map(|part| turns_too_little(part, thickness, symmetric)).collect();
    let checked = shallow.contains(&true) && !crate::validation::skipped();
    let last = !crate::rigor::certified_retry_follows();
    let made = walls_united(body, &walls, last, checked);
    let passes = match &made {
        Err(KernelError::Stopped(_)) => return made.map(|(made, _)| made),
        Ok((whole, true)) if !how.creases_meet || !shallow.contains(&true) || !has_misplaced_crease(whole) => return made.map(|(made, _)| made),
        Ok((_, passes)) => *passes,
        Err(_) => false,
    };
    if !passes && !last {
        crate::rigor::worded_by_rigor();
        return Err(made.err().unwrap_or_else(|| failed("thicken: the check refuses the union of the sheets' walls")));
    }
    let mut mitred = false;
    for ((part, wall), _) in parts.iter().zip(&mut walls).zip(shallow).filter(|(_, shallow)| *shallow) {
        let Some(flat) = flat_walls(part, thickness, symmetric) else { continue };
        match with_every_face(part, &|_| thickness, symmetric, flat) {
            Ok(flat) => (*wall, mitred) = (over_body(flat, part), true),
            Err(stopped @ KernelError::Stopped(_)) => return Err(stopped),
            Err(_) => {}
        }
    }
    if mitred {
        match walls_united(body, &walls, last, checked) {
            Ok((whole, true)) if !passes || !has_misplaced_crease(&whole) => return Ok(whole),
            Err(stopped @ KernelError::Stopped(_)) => return Err(stopped),
            Ok(_) | Err(_) => {}
        }
    }
    // (work cancelled in one of these attempts is no refusal of the walls)
    if crate::blend::cancelled() {
        return Err(KernelError::Stopped("thicken: cancelled".into()));
    }
    // (one its check refuses is refused where the feature ends, with the check's reason)
    made.map(|(made, _)| made)
}

/// The `walls` thickened from the sheets of `body`, united one after the other, and whether the
/// result passes the check it is kept on, asked only where `checked` (else it is taken to pass).
/// Which of two comes first can decide whether they unite, where one stands on the other within
/// the tolerance (#43010): where `either_way`, two that don't are tried the other way round
/// before the refusal stands.
fn walls_united(body: &Body, walls: &[Body], either_way: bool, checked: bool) -> Result<(Body, bool)> {
    let Some((first, rest)) = walls.split_first() else { return Err(invalid("thicken: no faces")) };
    let mut made = (first.clone(), true);
    for (i, wall) in rest.iter().enumerate() {
        let (so_far, _) = made;
        let unite = |one: &Body, other: &Body| -> Result<(Body, bool)> {
            let joined = united(body, one, other)?;
            let passes = !checked || i + 1 < rest.len() || crate::validation::would_keep("SMLib boolean", &joined, &[one, other])?;
            Ok((joined, passes))
        };
        let as_given = unite(&so_far, wall);
        made = if !either_way || matches!(as_given, Ok((_, true)) | Err(KernelError::Stopped(_))) {
            as_given?
        } else {
            match unite(wall, &so_far) {
                Ok(swapped @ (_, true)) => swapped,
                Err(stopped @ KernelError::Stopped(_)) => return Err(stopped),
                Ok(_) | Err(_) => as_given?,
            }
        };
    }
    Ok(made)
}

/// The union of two walls thickened from sheets of `body`, with its history over `body`.
fn united(body: &Body, one: &Body, other: &Body) -> Result<Body> {
    let joined = crate::boolean(one, other, crate::BoolOp::Union)?.ok_or_else(|| invalid("thicken: the union of the sheet walls is empty"))?;
    let history = joined.history().cloned().zip(one.history()).zip(other.history()).and_then(|((mut h, a), b)| {
        h.substitute(1, b).ok()?;
        h.substitute(0, a).ok()?;
        h.renumber(&[Some(0), Some(0)], 1).ok()?;
        Some(h)
    });
    Ok(joined.with_checked_history(history, &record::counts(&[body])))
}

/// Form a symmetric wall by joining two one-sided half walls. Require the join
/// to keep both offset skins whole and remove the common source skin.
pub fn thicken_opposite_sides(body: &Body, thickness: f64) -> Result<(Body, History)> {
    thicken_opposite_sides_with(body, thickness, |b, t| crate::thicken(b, t, false), |a, b| crate::boolean(a, b, crate::BoolOp::Union))
}

/// [`thicken_opposite_sides`], each half wall made by `thicken` (to one side, by a signed
/// thickness) and the two joined by `union` (the router's, for a sheet another kernel holds: that
/// kernel makes them). A kernel whose histories don't tell the offset faces is refused here, as
/// solidcore is.
pub fn thicken_opposite_sides_with(
    body: &Body,
    thickness: f64,
    thicken: impl Fn(&Body, f64) -> Result<Body>,
    union: impl FnOnce(&Body, &Body) -> Result<Option<Body>>,
) -> Result<(Body, History)> {
    use crate::history::BodyHistory as _;

    let half = thickness.abs() / 2.0;
    let front = thicken(body, half)?;
    let back = thicken(body, -half)?;
    let joined = union(&front, &back)?.ok_or_else(|| failed("symmetric Thicken did not join the two half walls"))?;
    if joined.is_surface() || joined.shell_count() != 1 || joined.material_region_count() != 1 {
        return Err(failed("symmetric Thicken did not join the two half walls into one solid"));
    }

    let missing_history = || failed("symmetric Thicken could not retain the offset face history");
    let histories = [front.history().ok_or_else(missing_history)?, back.history().ok_or_else(missing_history)?];
    let join_history = joined.history().ok_or_else(missing_history)?;
    join_history.check(&joined, &[&front, &back])?;

    // Keep the side's operand number until both sets of offset faces have
    // been verified. The common skin must have no descendant in the union.
    let mut history = join_history.clone();
    for (side, half_history) in histories.into_iter().enumerate().rev() {
        history.substitute(side, half_history).map_err(crate::history::history_failed)?;
    }
    history.check(&joined, &[body, body])?;
    let mut skins = BTreeSet::new();
    for (face, joined_face) in history.faces.iter().zip(&join_history.faces) {
        for origin in &face.origins {
            match *origin {
                FaceOrigin::Face { .. } => return Err(failed("symmetric Thicken kept part of the common skin")),
                FaceOrigin::Offset { operand, face } if joined_face.change == Change::Kept => {
                    skins.insert((operand, face));
                }
                _ => {}
            }
        }
    }
    if skins.len() != 2 * body.face_count() {
        return Err(failed("symmetric Thicken could not keep both offset skins whole"));
    }
    // The document needs the side-aware history to distinguish the paired faces
    // by origin even when they share the same source face and neighboring names.
    let mut normalized = history.clone();
    normalized.renumber(&[Some(0), Some(0)], 1).map_err(crate::history::history_failed)?;
    Ok((joined.with_history(normalized, &[body])?, history))
}

/// The faces `picked` of `body` (indices in its face order) offset one by one by SMLib, each onto
/// its surface's offset by `distance` along its normal, and stitched where their offsets meet
/// within `tolerance` (neighbours meeting smoothly stay joined; across a sharp edge they come
/// apart): see [`crate::offset_surface`]. A distance of zero copies the faces. Each face is the
/// offset of the one it came from.
///
/// Two offsets are sewn only along whole edges, and only where the faces they came from share
/// an edge (#33587): one whose moved edge or corner only lands on another's is not welded to it
/// ([`Sewing`]). Where the stitch sews otherwise, the faces are stitched again in the groups its
/// sound seams join, put side by side unsewn; where that fails, the first stitch stands.
///
/// Faces whose sources share no edge are not meant to be sewn. Where the stitch of all the moved
/// faces fails, the picked faces in two or more such components are offset component by
/// component and put side by side unsewn (`components_apart`): a block's top and bottom moved
/// in by half its height land exactly on each other, which the stitch refuses (#34218).
///
/// One face without a seam has no edge to be sewn to. With an edge shorter than `tolerance` it is
/// stitched at its own tolerance ([`has_a_short_edge`]).
pub fn offset_faces(body: &Body, picked: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    offset_faces_sewn(body, picked, distance, tolerance, true, true)
}

/// [`offset_faces`] whose failed stitch is the answer, as before #34218: no component is offset
/// on its own. For [`crate::offset_surface`], whose callers have their own way past a refused
/// offset (Frame Trim's cope moves the member back along itself instead).
pub(crate) fn offset_faces_as_stitched(body: &Body, picked: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    offset_faces_sewn(body, picked, distance, tolerance, true, false)
}

/// [`offset_faces`]; a stitch that sews faces their sources do not join is stitched again in the
/// groups of its sound seams when `regroup`, else face by face. A stitch that fails is an error,
/// or with `apart_on_refusal` the components offset apart ([`components_apart`]).
fn offset_faces_sewn(body: &Body, picked: &[usize], distance: f64, tolerance: f64, regroup: bool, apart_on_refusal: bool) -> Result<Body> {
    let r = body.record();
    if distance == 0.0 {
        return taken(body, r, &picked.iter().map(|f| (*f, false)).collect::<Vec<_>>());
    }
    // SMLib offsets along the surface's normal, which its import turns to the face's side.
    let moved = picked.iter().map(|f| imp::offset_face(body, *f, distance)).collect::<Result<Vec<_>>>()?;
    let (moved, unchecked): (Vec<Brep>, Vec<Vec<usize>>) = moved.into_iter().unzip();
    let (parts, offsets) = Parts::joined(&moved.iter().collect::<Vec<_>>())?;
    let c = parts.with_unchecked(&offsets, &unchecked).canonical()?;
    let tol = tolerance.max(c.brep.tolerance);
    let alone = picked.len() == 1 && !closes_on_itself(r, picked);
    let tol = if alone && has_a_short_edge(&c.brep, tol) { c.brep.tolerance } else { tol };
    let (result, h) = match imp::stitched_offsets(&c, tol) {
        Ok(stitched) => stitched,
        Err(e) if apart_on_refusal => return components_apart(e, body, picked, distance, tolerance),
        Err(e) => return Err(e),
    };
    if picked.len() > 1 {
        let sewing = Sewing::of(body, picked, distance, tol, &c, &offsets, result.record(), h.as_ref());
        if !sewing.faithful {
            let groups = if regroup { sewing.groups(picked.len()) } else { (0..picked.len()).map(|k| vec![k]).collect() };
            match offsets_apart(body, picked, &groups, distance, tolerance) {
                Ok(apart) => return Ok(apart),
                // Where the groups cannot be put apart, the stitch of all of them stands; a stop
                // is passed on.
                Err(e) => {
                    unless_stopped(e)?;
                }
            }
        }
    }
    let offset = |k: usize, _: usize| FaceOrigin::Offset { operand: 0, face: picked.get(k).copied().unwrap_or(0) };
    let faces = h
        .and_then(|h| carried(&h, &c, &offsets, 1, offset))
        .map(|h| h.faces.into_iter().map(|f| FaceProv { change: Change::Generated, ..f }).collect::<Vec<_>>());
    let rec = result.record();
    let h = faces.map(|faces| record_history(rec, 1, faces, |_, between, faces| record::meeting(between, faces)));
    Ok(result.with_checked_history(h, &record::counts(&[body])))
}

/// Whether one of the faces `picked` of `r` meets itself along an edge, as a full cylinder's side does
/// along its seam: its offset is sewn there.
fn closes_on_itself(r: &Brep, picked: &[usize]) -> bool {
    picked.iter().any(|f| r.edges.iter().any(|e| e.uses.iter().filter(|u| u.face as usize == *f).count() > 1))
}

/// Whether an edge of the moved face `r` has its two ends apart, by more than the tolerance the face
/// was made with, and by no more than `tol`. `tol` says how far apart the edges of two faces may lie
/// and still be one edge; within one face such an edge is no gap to close, and a stitch at `tol` would
/// make one vertex of its ends. The point of a flat cone turned part of the way opens into such an edge
/// when it moves outward: by 0.1 at a half angle of 89° into an arc of radius 0.0017. An arc within the
/// face's own tolerance is still a point.
fn has_a_short_edge(r: &Brep, tol: f64) -> bool {
    let end = |v: u32| r.vertices.get(v as usize).map(|v| Vec3::from(v.point));
    let ends = r.edges.iter().filter_map(|e| {
        let [a, b] = e.vertices;
        Some([end(a)?, end(b)?])
    });
    cad_geom::close_points::joined_within(ends, r.tolerance, tol)
}

/// [`offset_faces`] after the stitch of all the moved faces failed on `e`: the picked faces in
/// the components their shared edges join in `body` (as [`offset_faces_joined`] takes them), each
/// component offset on its own and the components put side by side unsewn ([`side_by_side`]). The
/// components share no edge in `body`, so their offsets are not to be sewn; where they lie on each
/// other (exactly, as a block's top and bottom moved in by half its height) SMLib's stitch refuses
/// them all at once (#34218), though each component alone stitches. A component whose own stitch
/// fails gives its own error. A stop or cancel, faces in one component, or faces that can't be
/// grouped give `e`: main's refusal, as before.
fn components_apart(e: KernelError, body: &Body, picked: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    if matches!(e, KernelError::Stopped(_)) {
        return Err(e);
    }
    let components = Parts::of(body.record(), &picked.iter().map(|f| (*f, false)).collect::<Vec<_>>()).and_then(|parts| parts.shells());
    let components = match components {
        Ok(components) if components.len() > 1 => components,
        _ => return Err(e),
    };
    let made = components
        .iter()
        .map(|shell| offset_faces(body, &shell.iter().filter_map(|i| picked.get(*i).copied()).collect::<Vec<_>>(), distance, tolerance))
        .collect::<Result<Vec<_>>>()?;
    side_by_side(body, made)
}

/// The offsets of the faces of `picked` in `groups` (positions in `picked`), each group stitched
/// on its own ([`offset_faces_sewn`], face by face where that stitch sews what the sources do not
/// join either), and the groups put side by side unsewn: no group's faces share an edge with
/// another's in `body` along which they were sewn soundly. A group whose own stitch fails goes
/// face by face; where a face cannot be offset on its own either, or the groups cannot be put side
/// by side, this is an error and the caller keeps the stitch of all the faces, so nothing that
/// stitch built is refused. A stop is passed on at once.
fn offsets_apart(body: &Body, picked: &[usize], groups: &[Vec<usize>], distance: f64, tolerance: f64) -> Result<Body> {
    let mut made = Vec::new();
    for g in groups {
        let faces: Vec<usize> = g.iter().filter_map(|k| picked.get(*k).copied()).collect();
        match offset_faces_sewn(body, &faces, distance, tolerance, false, false) {
            Ok(m) => made.push(m),
            Err(e) if faces.len() > 1 => {
                unless_stopped(e)?;
                for f in &faces {
                    made.push(offset_faces_sewn(body, &[*f], distance, tolerance, false, false)?);
                }
            }
            Err(e) => return Err(e),
        }
    }
    side_by_side(body, made)
}

/// Offsets of faces of `body` that share no edge, put in one body unsewn, each face with its
/// history over `body`; one offset is itself.
fn side_by_side(body: &Body, mut made: Vec<Body>) -> Result<Body> {
    if made.len() == 1 {
        return made.pop().ok_or_else(|| failed("offset: no faces were offset"));
    }
    let unchecked: Vec<Vec<usize>> = made.iter().map(Body::unchecked_faces).collect();
    let pieces: Vec<_> = made.iter().map(|m| (m.record().clone(), m.history().map(|h| h.faces.clone()).unwrap_or_default())).collect();
    sheet_unsewn(&pieces, &unchecked, &[body])
}

/// How SMLib's stitch sewed the moved faces of [`offset_faces`], against the faces they were
/// moved from (#33587). A face-by-face offset joins two moved faces only along a whole edge that
/// is the image of an edge their sources share, where they met smoothly; any other coincidence
/// (a moved free edge lying on another face, a moved corner on another's edge) is the distance's
/// accident, which the stitch, sewing whatever lies within its tolerance, would weld.
///
/// The stitch is faithful when it did no more: it cut no moved edge (no edge of the joined record
/// is in two sewn edges, as the stitch's history says; without a history, the record's edge uses
/// did not grow: a whole-edge seam makes one use on each of two edges two uses of one edge, a cut
/// adds a use), gave no edge more than two uses, sewed no two faces whose sources share no edge
/// that turns gently enough for its two images to lie within the stitch's tolerance (a seam the
/// history does not trace to two moved faces, or no history at all, is not told sound, so it is
/// not kept), and joined no faces into a shell at a vertex alone (each shell's faces are
/// connected through its seams). No tolerance of its own: what coincides is the stitch's call,
/// and the turn allowed follows from that tolerance and the distance; the check only refuses
/// what the sources' topology does not join. Linear in the records' edges and faces, with one
/// smoothness test of the picked faces' shared edges.
struct Sewing {
    faithful: bool,
    /// The pairs of moved faces (positions in `picked`, ascending) sewn along an edge whose
    /// sources share an edge: the sound seams, ascending, each once.
    joined: Vec<[usize; 2]>,
}

impl Sewing {
    /// The stitch `sewn` (with its history `h` over `c`) at `tol` of the faces `picked` of `body`
    /// moved by `distance`, joined in `c` (each moved record's parts where `offsets` says).
    #[allow(clippy::too_many_arguments)]
    fn of(body: &Body, picked: &[usize], distance: f64, tol: f64, c: &Canonical, offsets: &Offsets, sewn: &Brep, h: Option<&History>) -> Sewing {
        let r = body.record();
        let uses = |rec: &Brep| -> usize {
            rec.faces
                .iter()
                .flat_map(|f| &f.loops)
                .map(|l| match l {
                    b::Loop::Edges { edges } => edges.len(),
                    b::Loop::Vertex { .. } => 0,
                })
                .sum()
        };
        // A cut moved edge: one of `c`'s edges in two sewn edges, as the stitch's history says;
        // without one, the uses counted (they don't grow without a cut).
        let mut faithful = match h {
            Some(h) => {
                let mut sewn_into = vec![0usize; c.brep.edges.len()];
                for e in &h.edges {
                    for o in &e.origins {
                        let EdgeOrigin::Edge { edge, .. } = o else { continue };
                        if let Some(n) = sewn_into.get_mut(*edge) {
                            *n += 1;
                        }
                    }
                }
                sewn_into.iter().all(|n| *n <= 1)
            }
            None => uses(sewn) <= uses(&c.brep),
        };
        // Each sewn face's moved face (its position in `picked`), as the stitch's history says.
        let moved = |f: usize| -> Option<usize> {
            match h?.faces.get(f)?.origins.as_slice() {
                [FaceOrigin::Face { face, .. }] => c.faces.get(*face).and_then(|p| owner(offsets, *p, 0)).map(|(k, _)| k),
                _ => None,
            }
        };
        // The pairs of the body's faces that share an edge whose two images can coincide. The
        // images of a point of an edge lie `|distance|` from it along each face's normal, so
        // faces turning by θ there put them 2·|distance|·sin(θ/2) apart: the stitch can sew them
        // only where θ ≤ 2·asin(tol / (2·|distance|)) all along the edge. A shared edge with a
        // sharper turn has images apart, so a seam between those faces is not its image. Where
        // that bound reaches a right angle (|distance| ≤ tol/√2) every turn up to it sews, and
        // the pair is taken as main takes it; so is an edge solidcore leaves undecided.
        let picked_set: BTreeSet<usize> = picked.iter().copied().collect();
        let mut shared: Vec<(usize, (usize, usize))> = Vec::new();
        let mut neighbours: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (k, e) in r.edges.iter().enumerate() {
            let pair = |u: &b::EdgeUseRef, v: &b::EdgeUseRef| (u.face.min(v.face) as usize, u.face.max(v.face) as usize);
            match e.uses.as_slice() {
                [u, v] if u.face != v.face => {
                    let (a, z) = pair(u, v);
                    if picked_set.contains(&a) && picked_set.contains(&z) {
                        shared.push((k, (a, z)));
                    }
                }
                many => {
                    for (i, u) in many.iter().enumerate() {
                        for v in many.iter().skip(i + 1) {
                            let (a, z) = pair(u, v);
                            if a != z {
                                neighbours.insert((a, z));
                            }
                        }
                    }
                }
            }
        }
        let sin_half = tol / (2.0 * distance.abs());
        let turns = if sin_half < std::f64::consts::FRAC_1_SQRT_2 && !shared.is_empty() {
            let angle = 2.0 * sin_half.det_asin();
            // A body solidcore cannot read for the test leaves every edge undecided.
            crate::blend::edges_within(body, &shared.iter().map(|(k, _)| *k).collect::<Vec<_>>(), angle).unwrap_or_else(|_| vec![None; shared.len()])
        } else {
            vec![None; shared.len()]
        };
        for ((_, pair), within) in shared.iter().zip(turns) {
            if within != Some(false) {
                neighbours.insert(*pair);
            }
        }
        let sources_meet = |a: usize, z: usize| match (picked.get(a), picked.get(z)) {
            (Some(&x), Some(&y)) => neighbours.contains(&(x.min(y), x.max(y))),
            _ => false,
        };
        let mut up: Vec<usize> = (0..sewn.faces.len()).collect();
        let mut joined = Vec::new();
        for e in &sewn.edges {
            match e.uses.as_slice() {
                [u, v] if u.face != v.face => {
                    join(&mut up, u.face as usize, v.face as usize);
                    match (moved(u.face as usize), moved(v.face as usize)) {
                        (Some(a), Some(z)) if a == z => {}
                        (Some(a), Some(z)) if sources_meet(a, z) => joined.push([a.min(z), a.max(z)]),
                        // Faces whose sources share no edge the seam can be the image of, or
                        // a seam the history does not trace to its moved faces: not told sound,
                        // so not kept.
                        _ => faithful = false,
                    }
                }
                many if many.len() > 2 => faithful = false,
                _ => {}
            }
        }
        for s in &sewn.shells {
            let b::Shell::Faces { faces, .. } = s else { continue };
            let Some(first) = faces.first().map(|f| root(&mut up, f.face as usize)) else { continue };
            if faces.iter().any(|f| root(&mut up, f.face as usize) != first) {
                faithful = false;
            }
        }
        joined.sort_unstable();
        joined.dedup();
        Sewing { faithful, joined }
    }

    /// The `n` moved faces in the groups the sound seams join, each group in ascending order, the
    /// groups in the order of their first face.
    fn groups(&self, n: usize) -> Vec<Vec<usize>> {
        let mut up: Vec<usize> = (0..n).collect();
        for &[a, z] in &self.joined {
            join(&mut up, a, z);
        }
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut group_of: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
        for k in 0..n {
            let at = *group_of.entry(root(&mut up, k)).or_insert(groups.len());
            match groups.get_mut(at) {
                Some(g) => g.push(k),
                None => groups.push(vec![k]),
            }
        }
        groups
    }
}

/// The faces `picked` of `body` (indices in its face order) offset by `distance` along their
/// normals with their sharp edges joined (tangency-labs/solidcraft#32027): see
/// [`crate::offset_surface_with`]. The picked faces are taken in components joined by the edges
/// they share. A component with an edge its faces turn sharply across moves as one sheet
/// (`imp::offset_sheet_joined`: across the edge its faces are extended until their offsets meet,
/// or trimmed where they cross, each face on its source's offset); the faces of all the others
/// (one face, or faces meeting smoothly) are offset face by face in one [`offset_faces`], sewn
/// within `tolerance`, so with no sharp edge the result is [`offset_faces`]' own.
/// Components stay separate, as they are apart in `body`. A distance of zero copies the faces.
/// Each face is the offset of the one it came from. A component the joined offset cannot be made
/// of (the construction cannot close it, would leave a face out, the faces face different ways
/// or three share an edge, or any other error of its own) is offset face by face with the smooth
/// ones. Each component the stitch leaves apart gives one [`OffsetKeptApart`]. So nothing the
/// face-by-face offset (`corners: "apart"`, 0.66.0) builds is refused (#32959). Only a stop or
/// cancel, or the face-by-face offset's own refusal, is an error.
pub fn offset_faces_joined(body: &Body, picked: &[usize], distance: f64, tolerance: f64) -> Result<(Body, Vec<OffsetKeptApart>)> {
    let r = body.record();
    if distance == 0.0 {
        return Ok((offset_faces(body, picked, distance, tolerance)?, Vec::new()));
    }
    // the picked faces in components joined by the edges they share; where they cannot be
    // grouped, all of them moved apart, said
    let components = Parts::of(r, &picked.iter().map(|f| (*f, false)).collect::<Vec<_>>()).and_then(|parts| parts.shells()).map(|shells| {
        shells.into_iter().map(|shell| shell.into_iter().filter_map(|i| picked.get(i).copied()).collect::<Vec<usize>>()).collect::<Vec<_>>()
    });
    let components = match components {
        Ok(components) => components,
        Err(e) => return apart_after(e, body, picked, distance, tolerance),
    };
    let mut made: Vec<Body> = Vec::with_capacity(components.len());
    let mut smooth: Vec<usize> = Vec::new();
    let mut kept_apart: Vec<OffsetKeptApart> = Vec::new();
    for faces in &components {
        let joined = if faces.len() > 1 { imp::offset_sheet_joined(body, faces, distance) } else { Ok(imp::Joined::Smooth) };
        // the joined sheet as a body with its history over `body`
        let joined = joined.and_then(|joined| match joined {
            imp::Joined::Made(record, unchecked, provenance) => {
                let joined = Body::from_smlib_record_unchecked(record, unchecked)?;
                let h = provenance.map(|faces| record_history(joined.record(), 1, faces, |_, between, faces| record::meeting(between, faces)));
                Ok(Ok(joined.with_checked_history(h, &record::counts(&[body]))))
            }
            imp::Joined::Smooth => Ok(Err(None)),
            imp::Joined::Apart(note) => Ok(Err(Some(note))),
        });
        let note = match joined {
            Ok(Ok(sheet)) => {
                made.push(sheet);
                continue;
            }
            Ok(Err(note)) => note,
            // any error of the joined offset but a stop moves the faces apart, its words said
            Err(e) => Some(unless_stopped(e)?),
        };
        // The face-by-face offset can still sew these faces together.
        if let Some(mut note) = note {
            note.faces.clone_from(faces);
            kept_apart.push(note);
        }
        smooth.extend_from_slice(faces);
    }
    // With no sharp edge joined anywhere, the face-by-face offset of every picked face, exactly
    // as `corners: "apart"` gives it; otherwise the other components' faces in one such offset.
    if made.is_empty() {
        return Ok((offset_faces_noted(body, picked, distance, tolerance, &mut kept_apart)?, kept_apart));
    }
    if !smooth.is_empty() {
        smooth.sort_unstable();
        made.push(offset_faces_noted(body, &smooth, distance, tolerance, &mut kept_apart)?);
    }
    // Each component's faces with their histories over `body`, put side by side unsewn: the
    // components share no edge in `body`, so their offsets share none either. Where they cannot
    // be, every face moved apart, said.
    match side_by_side(body, made) {
        Ok(sheet) => Ok((sheet, kept_apart)),
        Err(e) => apart_after(e, body, picked, distance, tolerance),
    }
}

/// A failed joined offset need not leave a gap: the individual offsets can still sew together
/// (#38604). Drop a component's note only when the stitch's history shows all its faces joined
/// to the same neighbours, once per shared edge. One shell alone can still have an open seam.
fn offset_faces_noted(body: &Body, picked: &[usize], distance: f64, tolerance: f64, notes: &mut Vec<OffsetKeptApart>) -> Result<Body> {
    let moved = offset_faces(body, picked, distance, tolerance)?;
    let Some(history) = moved.history().filter(|_| !notes.is_empty()) else { return Ok(moved) };
    // Each source face's unique offset, or None where a face split.
    let mut offsets = std::collections::BTreeMap::new();
    for (i, f) in history.faces.iter().enumerate() {
        if let [FaceOrigin::Offset { operand: 0, face }] = f.origins.as_slice() {
            offsets.entry(*face).and_modify(|index| *index = None).or_insert(Some(i));
        }
    }
    let neighbours = |b: &Body, face: usize| {
        let r = b.record();
        let mut across = Vec::new();
        for e in crate::face_edge_indices(b, face) {
            match r.edges.get(e)?.uses.as_slice() {
                [u, v] if u.face != v.face => across.push(if u.face as usize == face { v.face as usize } else { u.face as usize }),
                [_, _, _, ..] => return None,
                _ => {}
            }
        }
        Some(across)
    };
    notes.retain(|note| {
        note.faces.iter().any(|&face| {
            let Some(&Some(i)) = offsets.get(&face) else { return true };
            let (Some(before), Some(mut actual)) = (neighbours(body, face), neighbours(&moved, i)) else { return true };
            let mut expected: Vec<_> = before.into_iter().filter_map(|f| offsets.get(&f).copied().flatten()).collect();
            expected.sort_unstable();
            actual.sort_unstable();
            expected.is_empty() || expected != actual
        })
    });
    Ok(moved)
}

/// The faces `picked` of `body` moved apart by `distance` ([`offset_faces`]) after the joined
/// offset of them stopped on `e` outside any one component: one note for all of them with `e`'s
/// words. A stop or cancel passes through.
fn apart_after(e: KernelError, body: &Body, picked: &[usize], distance: f64, tolerance: f64) -> Result<(Body, Vec<OffsetKeptApart>)> {
    let mut note = unless_stopped(e)?;
    note.faces = picked.to_vec();
    let mut notes = vec![note];
    Ok((offset_faces_noted(body, picked, distance, tolerance, &mut notes)?, notes))
}

/// The joined offset's error `e` as the note for faces moved apart ([`OffsetKeptApart::JOIN_FAILED`],
/// its words kept); a stop or cancel ([`KernelError::Stopped`]) is no answer and is passed on.
fn unless_stopped(e: KernelError) -> Result<OffsetKeptApart> {
    match e {
        KernelError::Stopped(_) => Err(e),
        e => Ok(imp::join_failed(&e)),
    }
}

/// A planar surface extended: the chosen straight edges (picked by points on them) move outward in
/// the face's plane by `distance`, their neighbours lengthened to meet them. The result's history
/// is over `[body]`: the face is the body's face rebuilt, each edge the one it was moved from.
pub fn extend(body: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
    body.require_brep("extend")?;
    crate::checks::extend(distance)?;
    let r = body.record();
    let [face] = r.faces.as_slice() else { return Err(invalid("not supported yet: extending a surface of more than one face")) };
    let (origin, du, dv) = match face.surface {
        b::Surface::Plane { origin, u_axis, v_axis } => (v3(origin), v3(u_axis), v3(v_axis)),
        b::Surface::PlaneThrough { origin, u_point, v_point } => (v3(origin), v3(u_point) - v3(origin), v3(v_point) - v3(origin)),
        _ => return Err(invalid("not supported yet: extending a surface that is not planar")),
    };
    // The outer loop runs counter-clockwise about the surface's natural normal.
    let n = du.cross(dv).normalized().ok_or_else(|| invalid("a planar face with no normal"))?;
    let [b::Loop::Edges { edges: rim }] = face.loops.as_slice() else { return Err(invalid("not supported yet: extending a surface with holes")) };
    let chosen: Vec<usize> = at.iter().map(|p| edge_near(body, *p).ok_or_else(|| invalid(format!("no edge at {p}")))).collect::<Result<_>>()?;
    let m = rim.len();
    // Each edge as a line (point, direction along the loop), moved outward when chosen.
    let mut lines = Vec::with_capacity(m);
    for u in rim {
        let e = r.edges.get(u.edge as usize).ok_or_else(|| invalid("an edge reference"))?;
        let b::Curve::Line { start, end } = e.curve else { return Err(invalid("not supported yet: extending a surface with curved edges")) };
        let at_t = |t: f64| v3(start) + (v3(end) - v3(start)) * t;
        let (a, z) = if u.forward { (at_t(e.interval[0]), at_t(e.interval[1])) } else { (at_t(e.interval[1]), at_t(e.interval[0])) };
        let d = (z - a).normalized().ok_or_else(|| invalid("a zero-length edge"))?;
        // Outward: right of the edge seen along the normal (the face is on its left).
        let shift = if chosen.contains(&(u.edge as usize)) { distance } else { 0.0 };
        lines.push((a + d.cross(n) * shift, d));
    }
    // Corners: where consecutive lines meet.
    let meet = |(p, d): (Vec3, Vec3), (q, e): (Vec3, Vec3)| -> Option<Vec3> {
        let c = d.cross(e);
        let cc = c.dot(c);
        (cc >= 1e-24).then(|| p + d * ((q - p).cross(e).dot(c) / cc))
    };
    let mut parts = Parts { tolerance: r.tolerance, ..Parts::default() };
    for i in 0..m {
        let (Some(prev), Some(cur)) = (lines.get((i + m - 1) % m), lines.get(i)) else { continue };
        parts.vertices.push(b::Vertex { point: a3(meet(*prev, *cur).unwrap_or(cur.0)), tolerance: r.tolerance });
    }
    for i in 0..m {
        let (Some(a), Some(z)) = (parts.vertices.get(i), parts.vertices.get((i + 1) % m)) else { continue };
        let curve = b::Curve::Line { start: a.point, end: z.point };
        parts.edges.push(b::Edge {
            nurbs: None,
            curve,
            interval: [0.0, 1.0],
            vertices: [index(i)?, index((i + 1) % m)?],
            tolerance: r.tolerance,
            uses: Vec::new(),
        });
    }
    let uses = parts
        .edges
        .iter()
        .enumerate()
        .map(|(i, e)| {
            Ok(solidcore_ops::pcurve::EdgeUse {
                edge: index(i)?,
                curve: e.parameters(),
                interval: e.interval,
                forward: true,
                tolerance: e.tolerance,
                given: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let surface = b::Surface::Plane { origin: a3(origin), u_axis: a3(du), v_axis: a3(dv) };
    let pcurves = solidcore_ops::pcurve::pcurves(&surface, &[uses], r.tolerance).map_err(|e| failed(format!("extend: {e}")))?;
    let edges = pcurves
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, pcurve)| Ok(b::OrientedEdge { edge: index(i)?, forward: true, pcurve: pcurve.into() }))
        .collect::<Result<Vec<_>>>()?;
    let loops = vec![b::Loop::Edges { edges }];
    let domain = uv_box(&loops).ok_or_else(|| invalid("the extended face has no area"))?;
    let forward = face_sides(r).first().copied().unwrap_or(true);
    parts.faces.push((b::Face { nurbs: None, surface, domain, loops }, forward));
    let c = parts.canonical()?;
    let h = record_history(&c.brep, 1, vec![record::from_face(0, 0, Change::Modified)], |e, _, _| {
        c.edges.get(e).and_then(|p| rim.get(*p)).map(|u| EdgeOrigin::Edge { operand: 0, edge: u.edge as usize }).into_iter().collect()
    });
    let (result, same) = record_body(&c.brep)?;
    with_history(result, same, h, &record::counts(&[body]))
}

// ---- Sheets swept from sketch curves ------------------------------------------------------

/// A sketch segment with its number across all the chains (chain after chain).
type Numbered = (Seg2, usize);

/// The chains' segments, numbered on across the chains.
fn numbered(chains: &[Vec<Seg2>]) -> Vec<Vec<Numbered>> {
    let mut next = 0;
    chains
        .iter()
        .map(|c| {
            c.iter()
                .map(|s| {
                    next += 1;
                    (*s, next - 1)
                })
                .collect()
        })
        .collect()
}

/// How near a point is to the edge `e` of the sweep `r` to be taken as on it: four times the
/// edge's tolerance (or the record's, if larger).
fn edge_nearness(r: &Brep, e: &b::Edge) -> f64 {
    4.0 * e.tolerance.max(r.tolerance)
}

/// The faces of the sheet `r` swept from `pieces` that start on `start`: each face comes from the
/// pieces its edges lying in `start` run along (the edges' middles on the pieces' curves), none
/// where no edge does.
/// A face that comes from a piece of one of the `runs` (the numbers of the pieces swept as one
/// curve) comes from every piece of that run.
fn swept_from(r: &Brep, start: &Plane, pieces: &[Numbered], runs: &[BTreeSet<usize>]) -> Vec<FaceProv> {
    let mut from: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); r.faces.len()];
    for e in &r.edges {
        let Some(mid) = ExactCurve::read(e.parameters()).ok().and_then(|c| c.point(0.5 * (e.interval[0] + e.interval[1]))) else { continue };
        let near = edge_nearness(r, e);
        if start.height(mid).abs() > near {
            continue;
        }
        let o = mid - start.origin;
        let q = Vec2::new(o.dot(start.x), o.dot(start.y));
        for (s, number) in pieces {
            if s.point_at(s.closest_param(q)).dist(q) <= near {
                for u in &e.uses {
                    if let Some(set) = from.get_mut(u.face as usize) {
                        set.insert(*number);
                    }
                }
            }
        }
    }
    // A face swept over a run of one curve comes from all of its pieces, though its edges'
    // middles lie on only one of them.
    for set in &mut from {
        let whole: Vec<usize> = runs.iter().filter(|run| !run.is_disjoint(set)).flatten().copied().collect();
        set.extend(whole);
    }
    from.iter().map(|set| if set.is_empty() { record::generated(Vec::new()) } else { record::profile(set.iter()) }).collect()
}

/// The sheet `r` swept from `pieces` that start on `start`, each face turned where it faces away
/// from the side the curves give it: the curve's direction crossed with `start`'s normal, as
/// [`extrude_sheet`]'s faces face. Each curve is sampled at its middle and solidcore judges the
/// faces through it (`Query::faces_against`); a face no sample lies on keeps its side, and a
/// closed shell (a solid) is left as it is.
fn faced_by_curves(r: Brep, start: &Plane, pieces: &[Numbered]) -> Result<Brep> {
    if r.edges.iter().all(|e| e.uses.len() >= 2) {
        return Ok(r);
    }
    // each curve at its middle, with its direction there
    let samples: Vec<(Vec3, Vec3)> = pieces.iter().map(|(s, _)| (start.to_world(s.point_at(0.5)), start.dir_to_world(s.derivative(0.5)))).collect();
    let accept = 4.0 * r.edges.iter().map(|e| e.tolerance).fold(r.tolerance, f64::max).max(1e-6);
    let against = solidcore_ops::query::Query::new(&r).faces_against(start.normal(), &samples, accept);
    if against.is_empty() {
        return Ok(r);
    }
    let picked: Vec<(usize, bool)> = (0..r.faces.len()).map(|f| (f, against.contains(&f))).collect();
    Ok(Parts::of(&r, &picked)?.canonical()?.brep)
}

/// A sheet of SMLib's pieces (each a record with its faces' history), joined into one record and,
/// with `stitch`, sewn where pieces share edges (at ten times the pieces' tolerance).
pub(crate) fn sheet_of(pieces: Vec<(Brep, Vec<FaceProv>)>, stitch: bool, operands: &[&Body]) -> Result<Body> {
    sheet_of_following(pieces, &[], stitch, operands)
}

/// Edges of a record followed by name, each with what it was: where the faces an edge parts don't
/// tell it (a free edge parts none).
pub(crate) type Followed = BTreeMap<usize, Vec<EdgeOrigin>>;

/// [`sheet_of`], the edges `followed` of each piece (piece by piece; none past its end) named in
/// the result's history as they say.
pub(crate) fn sheet_of_following(pieces: Vec<(Brep, Vec<FaceProv>)>, followed: &[Followed], stitch: bool, operands: &[&Body]) -> Result<Body> {
    let (c, faces, edges) = pieces_joined(&pieces, followed, &[])?;
    let (body, faces, edges) = if stitch { stitch_joined(&c, faces, &edges, 0.0)? } else { (c.body()?, faces, edges) };
    let mut named = vec![Vec::new(); edges.last_key_value().map_or(0, |(e, _)| e + 1)];
    for (e, origins) in edges {
        if let Some(slot) = named.get_mut(e) {
            *slot = origins;
        }
    }
    Ok(record::attach(body, &record::counts(operands), faces, &named))
}

/// [`sheet_of`]'s unsewn body, the faces `unchecked` of each piece unproved in it (piece by piece;
/// empty: none is).
pub(crate) fn sheet_unsewn(pieces: &[(Brep, Vec<FaceProv>)], unchecked: &[Vec<usize>], operands: &[&Body]) -> Result<Body> {
    let (c, faces, _) = pieces_joined(pieces, &[], unchecked)?;
    Ok(record::attach(c.body()?, &record::counts(operands), faces, &[]))
}

/// The pieces in one record, with the history of each of its faces (`None` where one has none) and
/// its edges that `followed` names in the pieces.
fn pieces_joined(
    pieces: &[(Brep, Vec<FaceProv>)],
    followed: &[Followed],
    unchecked: &[Vec<usize>],
) -> Result<(Canonical, Option<Vec<FaceProv>>, Followed)> {
    let records: Vec<&Brep> = pieces.iter().map(|(r, _)| r).collect();
    let (parts, offsets) = Parts::joined(&records)?;
    let c = parts.with_unchecked(&offsets, unchecked).canonical()?;
    let prov = |part: usize| owner(&offsets, part, 0).and_then(|(k, i)| pieces.get(k)?.1.get(i).cloned());
    let faces = c.faces.iter().map(|p| prov(*p)).collect();
    let edges = followed_into(&c, &offsets, followed);
    Ok((c, faces, edges))
}

/// The edges of `c` (made of the records `offsets` number) that `followed` names in those records.
fn followed_into(c: &Canonical, offsets: &Offsets, followed: &[Followed]) -> Followed {
    let named = |part: usize| owner(offsets, part, 1).and_then(|(k, i)| followed.get(k)?.get(&i).cloned());
    c.edges.iter().enumerate().filter_map(|(e, part)| Some((e, named(*part)?))).collect()
}

/// The distance the joined record `r` is sewn within: ten times its tolerance, or `reach` where
/// that is more.
pub(crate) fn sewing_tolerance(r: &Brep, reach: f64) -> f64 {
    (r.tolerance * 10.0).max(reach)
}

/// The joined record `c` sewn where its faces share edges ([`sewing_tolerance`]), each sewn face
/// with the history of the face of the record it was (from `faces`; `None` where that can't be
/// told), and the sewn edges that come from those of the record that `followed` names. The record's
/// unproved faces ([`Canonical::unchecked`]) are unproved in the body too. The gap
/// solidcore keeps between a tube's edges round a turn (`trim_extend::turn`) is worked out from this
/// distance, with a `reach` of zero, which is all Surface Extend passes.
fn stitch_joined(c: &Canonical, faces: Option<Vec<FaceProv>>, followed: &Followed, reach: f64) -> Result<(Body, Option<Vec<FaceProv>>, Followed)> {
    let (body, h) = imp::stitched(&c.brep, &c.unchecked, sewing_tolerance(&c.brep, reach), Sew::Construction, None)?;
    let mut edges = Followed::new();
    for (e, prov) in h.iter().flat_map(|h| h.edges.iter().enumerate()) {
        for o in &prov.origins {
            if let EdgeOrigin::Edge { edge, .. } = o
                && let Some(was) = followed.get(edge)
            {
                edges.entry(e).or_default().extend(was.iter().cloned());
            }
        }
    }
    // A stitched face keeps the tag of the joined record's face it was.
    let sewn = h.zip(faces).and_then(|(h, faces)| {
        h.faces
            .iter()
            .map(|f| match f.origins.as_slice() {
                [FaceOrigin::Face { face, .. }] => faces.get(*face).cloned(),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
    });
    Ok((body, sewn, edges))
}

/// [`sewn_following`] of no edges, each piece's edges first split at every vertex of another piece that lies on them
/// within `tol` ([`without_t_junctions`], as [`stitch`] splits them): a face extended past a
/// corner of the face it was sewn to (its side running on free past the corner), or two faces
/// cut where they meet whose edges along the meeting end at different points, sew again where
/// their edges coincide.
pub(crate) fn sewn_split_within(pieces: Vec<(Brep, Vec<FaceProv>)>, tol: f64) -> Result<(Brep, Vec<FaceProv>)> {
    sewn_following(pieces, &[], Some(tol)).map(|(piece, _)| piece)
}

/// [`sheet_of`]'s sewn pieces as one piece again, to be joined with others unsewn: the pieces
/// joined in canonical order, with each piece's edges split first at the vertices of
/// the others within `split` when given ([`without_t_junctions`]), stitched, each face the face
/// its piece says, and the edges `followed` of each piece as they are in the one.
pub(crate) fn sewn_following(
    pieces: Vec<(Brep, Vec<FaceProv>)>,
    followed: &[Followed],
    split: Option<f64>,
) -> Result<((Brep, Vec<FaceProv>), Followed)> {
    let records: Vec<&Brep> = pieces.iter().map(|(r, _)| r).collect();
    let (parts, offsets) = Parts::joined(&records)?;
    let c = parts.canonical()?;
    let c = match split {
        Some(tol) => without_t_junctions(c, &offsets, tol)?,
        None => c,
    };
    let faces = c.faces.iter().map(|p| owner(&offsets, *p, 0).and_then(|(k, i)| pieces.get(k)?.1.get(i).cloned())).collect();
    let edges = followed_into(&c, &offsets, followed);
    let (body, faces, edges) = stitch_joined(&c, faces, &edges, 0.0)?;
    let faces = faces.ok_or_else(|| invalid("the sewn faces can't be told apart"))?;
    Ok(((body.record().clone(), faces), edges))
}

/// An edge split where another piece's vertex lies inside it, as [`sheet_of_split`] sews: the
/// faces whose edge it was (operand faces, as the pieces' histories name them) and the point of
/// the vertex it was split at.
#[derive(Clone, Debug)]
pub(crate) struct Split {
    pub faces: Vec<usize>,
    pub at: [f64; 3],
}

/// [`sheet_of`] sewn, each piece's edges first split where another piece's vertex lies inside
/// them (within the sewing tolerance), as [`stitch`] splits them, and the splits made: a side
/// sewn along part of a longer edge of another piece (Surface Extend's side lengthened along part
/// of the edge of the face next to it, #30988). Not [`sheet_of`]'s own way: splitting there would
/// sew pieces today's results leave apart where one's corner lies on another's edge. Sewn within
/// `reach` where that is more than the pieces' own sewing tolerance ([`sewing_tolerance`]): edges
/// known to lie that near each other. `unchecked`: each piece's unproved faces, as
/// [`sheet_unsewn`] takes them.
pub(crate) fn sheet_of_split(
    pieces: Vec<(Brep, Vec<FaceProv>)>,
    unchecked: &[Vec<usize>],
    operands: &[&Body],
    reach: f64,
) -> Result<(Body, Vec<Split>)> {
    let counts = record::counts(operands);
    let (c, faces, splits) = split_joined(&pieces, unchecked, reach)?;
    let (body, sewn, _) = stitch_joined(&c, faces, &Followed::new(), reach)?;
    Ok((record::attach(body, &counts, sewn, &[]), splits))
}

/// The pieces sewn as one piece again, with [`sheet_of_split`]'s splits, its `unchecked` and its
/// `reach`; with the piece's own unproved faces.
pub(crate) fn sewn_split(
    pieces: Vec<(Brep, Vec<FaceProv>)>,
    unchecked: &[Vec<usize>],
    reach: f64,
) -> Result<((Brep, Vec<FaceProv>), Vec<usize>, Vec<Split>)> {
    let (c, faces, splits) = split_joined(&pieces, unchecked, reach)?;
    let (body, faces, _) = stitch_joined(&c, faces, &Followed::new(), reach)?;
    let faces = faces.ok_or_else(|| invalid("the sewn faces can't be told apart"))?;
    Ok(((body.record().clone(), faces), body.unchecked_faces(), splits))
}

/// The pieces joined into one record, each edge split where another piece's vertex lies inside
/// it within the tolerance [`stitch_joined`] sews at ([`without_t_junctions`]), the history of
/// each face (`None` where that can't be told) and the splits made.
fn split_joined(pieces: &[(Brep, Vec<FaceProv>)], unchecked: &[Vec<usize>], reach: f64) -> Result<(Canonical, Option<Vec<FaceProv>>, Vec<Split>)> {
    let records: Vec<&Brep> = pieces.iter().map(|(r, _)| r).collect();
    let (parts, offsets) = Parts::joined(&records)?;
    let c = parts.with_unchecked(&offsets, unchecked).canonical()?;
    let tol = sewing_tolerance(&c.brep, reach);
    // Each edge's faces, as the pieces' histories name them, before the splits renumber them.
    let prov = |p: usize| owner(&offsets, p, 0).and_then(|(k, i)| pieces.get(k)?.1.get(i));
    let edge_faces: Vec<Vec<usize>> = c
        .brep
        .edges
        .iter()
        .map(|e| {
            let mut faces: Vec<usize> = e
                .uses
                .iter()
                .filter_map(|u| c.faces.get(u.face as usize).and_then(|p| prov(*p)))
                .flat_map(|h| h.origins.iter())
                .filter_map(|o| match o {
                    FaceOrigin::Face { face, .. } => Some(*face),
                    _ => None,
                })
                .collect();
            faces.sort_unstable();
            faces.dedup();
            faces
        })
        .collect();
    let (c, noted) = without_t_junctions_noted(c, &offsets, tol, Lookup::Near)?;
    let splits = noted.into_iter().map(|(e, at)| Split { faces: edge_faces.get(e).cloned().unwrap_or_default(), at }).collect();
    let faces = c.faces.iter().map(|p| prov(*p).cloned()).collect();
    Ok((c, faces, splits))
}

/// A surface extruded from chains of sketch segments on `plane`: each chain (open, or closed such
/// as a profile's boundary) moved straight from `start` to `end` along the plane normal (offsets in
/// mm). The walls it sweeps form one surface body with no caps. Its history has no operands:
/// every face is new, from the segments it was swept from.
pub fn extrude_sheet(plane: &Plane, chains: &[Vec<Seg2>], start: f64, end: f64) -> Result<Body> {
    let (lo, hi) = crate::checks::extrude_sheet(plane, chains, start, end)?;
    let base = plane.offset(lo);
    let n = plane.normal().normalized().ok_or_else(|| invalid("extrude frame has no normal"))?;
    let pieces = numbered(chains)
        .into_iter()
        .map(|chain| {
            let r = imp::extruded(&base, &chain, n, hi - lo)?;
            let h = swept_from(&r, &base, &chain, &[]);
            Ok((r, h))
        })
        .collect::<Result<Vec<_>>>()?;
    sheet_of(pieces, false, &[])
}

/// [`extrude_sheet`] with each run of free-form segments that `one_curve` says are pieces of one
/// curve (the Bézier spans of one spline or ellipse, of one degree, each starting where the one
/// before ends) swept as that curve into one face, as the solid extrude's walls are
/// ([`crate::extrude_whole_sides`]): a spline through five points is one wall, not one per span.
/// A closed chain starts where such a run starts, so no run wraps round its end; a closed run
/// that turns back on itself at its start is two faces, as the solid's wall is. Each face's
/// history names every segment of its run.
pub fn extrude_sheet_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    start: f64,
    end: f64,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    let (lo, hi) = crate::checks::extrude_sheet(plane, chains, start, end)?;
    let base = plane.offset(lo);
    let n = crate::body::shell_groups::unit(plane.normal()).ok_or_else(|| invalid("extrude frame has no normal"))?;
    let joins = joining(one_curve);
    let pieces = numbered(chains)
        .into_iter()
        .map(|chain| {
            let swept = SweptChain::of(&base, &chain, Some(&joins))?;
            let r = imp::extruded_curves(&swept.curves, n, hi - lo)?;
            let h = swept_from(&r, &base, &swept.numbered, &swept.runs);
            Ok((r, h))
        })
        .collect::<Result<Vec<_>>>()?;
    sheet_of(pieces, false, &[])
}

/// When a sheet sweeps segment `t` after `s` as one curve with it: free-form segments of one
/// degree that `one_curve` says are pieces of one curve (the Bezier spans of one spline or
/// ellipse).
fn joining(one_curve: &dyn Fn(&Seg2, &Seg2) -> bool) -> impl Fn(&Seg2, &Seg2) -> bool + '_ {
    move |s: &Seg2, t: &Seg2| crate::build::free_form_degree(s).is_some_and(|d| crate::build::free_form_degree(t) == Some(d)) && one_curve(s, t)
}

/// One chain of a sheet as SMLib sweeps it: its curves on a plane, its segments in the order the
/// curves run (with their numbers), and the numbers of each run of segments swept as one curve.
struct SweptChain {
    curves: Vec<solidcraft_smlib::sweeps::Curve>,
    numbered: Vec<Numbered>,
    runs: Vec<BTreeSet<usize>>,
}

impl SweptChain {
    /// `chain` placed on `plane`: with `joins`, each run of segments it joins one curve
    /// ([`runs_of`], [`crate::smlib_sweeps::sheet_curves`]); without, a curve a segment, as
    /// sheets were swept before whole curves.
    fn of(plane: &Plane, chain: &[Numbered], joins: Option<&dyn Fn(&Seg2, &Seg2) -> bool>) -> Result<SweptChain> {
        let Some(joins) = joins else {
            return Ok(SweptChain { curves: imp::curves(plane, chain)?, numbered: chain.to_vec(), runs: Vec::new() });
        };
        let (curves, swept) = crate::smlib_sweeps::sheet_curves(plane, &runs_of(chain, joins))?;
        let numbered = swept.iter().filter_map(|x| x.numbers.first().map(|k| (x.seg, *k))).collect();
        Ok(SweptChain { curves, numbered, runs: whole_runs(&swept) })
    }
}

/// The segments of one chain as the pieces a sheet sweeps, each run of segments that `joins` the
/// one before it marked to go in as one curve. A closed chain starts where a run starts, so no run
/// wraps round its end (a chain that is all one run, a closed spline or ellipse, stays as it is).
fn runs_of(chain: &[Numbered], joins: &dyn Fn(&Seg2, &Seg2) -> bool) -> Vec<crate::smlib_sweeps::Piece> {
    let n = chain.len();
    let closed = match (chain.first(), chain.last()) {
        (Some((first, _)), Some((last, _))) => n > 1 && last.end().dist(first.start()) <= 1e-9 * (1.0 + first.start().len()),
        _ => false,
    };
    let joined = |i: usize| -> bool {
        let before = if i == 0 { if closed { n.checked_sub(1) } else { None } } else { Some(i - 1) };
        matches!((before.and_then(|j| chain.get(j)), chain.get(i)), (Some((s, _)), Some((t, _))) if joins(s, t))
    };
    let start = if closed { (0..n).find(|i| !joined(*i)).unwrap_or(0) } else { 0 };
    (0..n)
        .filter_map(|k| {
            let i = (start + k) % n;
            let (seg, number) = chain.get(i)?;
            Some(crate::smlib_sweeps::Piece { seg: *seg, numbers: vec![*number], drawn: *seg, joins_previous: k > 0 && joined(i) })
        })
        .collect()
}

/// The numbers of the pieces of each run of `pieces` (a run starting at a piece that does not
/// join the one before it).
fn whole_runs(pieces: &[crate::smlib_sweeps::Piece]) -> Vec<BTreeSet<usize>> {
    let mut runs: Vec<BTreeSet<usize>> = Vec::new();
    for x in pieces {
        if !x.joins_previous || runs.is_empty() {
            runs.push(BTreeSet::new());
        }
        if let Some(run) = runs.last_mut() {
            run.extend(x.numbers.iter().copied());
        }
    }
    runs
}

/// [`extrude_sheet`] with leaning walls: the side walls of [`crate::extrude_tapered_between`]'s
/// solids, without their caps. Each region stands as drawn on `plane` moved `start` along its
/// normal and is swept from there to `end` (offsets in mm), its walls leaning by `taper` as they
/// go (radians; positive grows the region, so its outer wall leans out and the walls of its holes
/// lean in), its sharp corners closed by its rule in `corners` (one a region, as each solid
/// takes its own). Every loop closes: a wall leans away from the inside of its loop, which an
/// open chain does not have. Each region's solid is built and its caps left out, so what the
/// solid refuses (a taper that closes the region before the far end, a hole that meets the outer
/// wall) is refused here for the same reason. The walls form one surface body facing out of the
/// regions; each face comes from the profile segments the solid's wall does, numbered through
/// the regions in order (each its outer loop, then its holes).
pub fn extrude_sheet_tapered(plane: &Plane, regions: &[Region2], corners: &[crate::DraftCorner], start: f64, end: f64, taper: f64) -> Result<Body> {
    if !crate::build::frame_ok(plane) {
        return Err(invalid("extrude frame is not finite and orthonormal"));
    }
    if !(start.is_finite() && end.is_finite() && start.abs() < 1e7 && end.abs() < 1e7) {
        return Err(invalid("extrude distance is not finite"));
    }
    if regions.is_empty() || regions.len() > crate::checks::MAX_CHAINS {
        return Err(invalid("pick the profiles to extrude"));
    }
    if corners.len() != regions.len() {
        return Err(invalid("a tapered extrude takes one corner rule for each profile"));
    }
    let loops: Vec<Vec<Seg2>> = crate::numbered::profile_loops(regions).map(|l| l.segs.clone()).collect();
    crate::checks::chains(&loops, "extrude")?;
    let closes = |c: &Vec<Seg2>| c.first().zip(c.last()).is_some_and(|(first, last)| last.end().dist(first.start()) <= 1e-6);
    if !loops.iter().all(closes) {
        return Err(invalid("a taper needs closed profiles: a chain of curves is open"));
    }
    let base = plane.offset(start);
    let sign = if end >= start { 1.0 } else { -1.0 };
    let mut pieces = Vec::with_capacity(regions.len());
    // The number of the region's first segment among all the regions' segments.
    let mut first = 0;
    for (region, corner) in regions.iter().zip(corners) {
        let solid = crate::extrude_tapered_between(&base, region, 0.0, (end - start).abs(), 0.0, sign, taper, *corner)?;
        let made = solid.history().ok_or_else(|| failed("surface extrude: the tapered solid has no history"))?;
        let is_cap = |f: &FaceProv| f.origins.iter().any(|o| matches!(o, FaceOrigin::Cap { .. }));
        let walls: Vec<(usize, bool)> = made.faces.iter().enumerate().filter(|(_, f)| !is_cap(f)).map(|(i, _)| (i, false)).collect();
        // A solid stands on its start cap: with none found the caps are not known, and the
        // faces would not be the walls alone.
        if walls.is_empty() || walls.len() == made.faces.len() {
            return Err(failed("surface extrude: the walls of the tapered solid could not be told from its caps"));
        }
        let c = Parts::of(solid.record(), &walls)?.canonical()?;
        // Each wall as the solid's history has it, its segments numbered through the regions.
        let through = |o: &FaceOrigin| match *o {
            FaceOrigin::Profile { segment } => FaceOrigin::Profile { segment: segment + first },
            other => other,
        };
        let from: Option<Vec<FaceProv>> = c
            .faces
            .iter()
            .map(|part| {
                let wall = made.faces.get(walls.get(*part)?.0)?;
                Some(FaceProv { origins: wall.origins.iter().map(through).collect(), change: wall.change })
            })
            .collect();
        pieces.push((c.brep, from.ok_or_else(|| failed("surface extrude: a wall of the tapered solid has no history"))?));
        first += region.loops().map(|l| l.segs.len()).sum::<usize>();
    }
    sheet_of(pieces, false, &[])
}

/// The sheet SMLib revolves from the sketch segments `segs` on `plane` about the axis through
/// `origin` along the unit `axis` (in the plane) by `angle` radians (right-handed, up to a turn),
/// with no caps, as its record: a surface builder's sector.
pub(crate) fn revolved_record(plane: &Plane, segs: &[Seg2], origin: Vec3, axis: Vec3, angle: f64) -> Result<Brep> {
    let chain: Vec<Numbered> = segs.iter().copied().zip(0..).collect();
    imp::revolved(&imp::curves(plane, &chain)?, origin, axis, angle)
}

/// A surface revolved from chains of sketch segments on `plane` about the sketch line through
/// `axis_origin` along `axis_dir`: each chain turned from `start` through `sweep` radians (a full
/// turn at most), positive angles carrying it toward the sketch normal. A chain end on the axis
/// stays put there (a cone's apex, a sphere's pole). The walls form one surface body with no caps,
/// or a solid where they close (a full turn of a closed curve, or of a curve from the axis back to
/// it); its history has no operands: every face is new.
///
/// A sheet's faces face the side [`extrude_sheet`]'s do: the curve's direction crossed with the
/// sketch normal, so out of a profile (its outer loop runs counter-clockwise about the normal, its
/// holes clockwise), and the faces of one chain agree across the edges they share.
pub fn revolve_sheet(plane: &Plane, chains: &[Vec<Seg2>], axis_origin: Vec2, axis_dir: Vec2, start: f64, sweep: f64) -> Result<Body> {
    revolved_sheet(plane, chains, (axis_origin, axis_dir), start, sweep, true, None)
}

/// [`revolve_sheet`] with each run of free-form segments that `one_curve` says are pieces of one
/// curve (the Bezier spans of one spline or ellipse) turned as that curve into one face, as
/// [`extrude_sheet_whole_curves`] extrudes them: a spline through five points is one wall, not
/// one per span. Each face's history names every segment of its run.
pub fn revolve_sheet_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    axis_origin: Vec2,
    axis_dir: Vec2,
    start: f64,
    sweep: f64,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    revolved_sheet(plane, chains, (axis_origin, axis_dir), start, sweep, true, Some(&joining(one_curve)))
}

/// [`revolve_sheet`] as designs saved before it faced its faces built it: each face along its
/// surface's own normal (a plane's, a cylinder's outward one), whichever way the curve runs, so
/// the faces of a profile can disagree.
pub fn revolve_sheet_legacy_sides(plane: &Plane, chains: &[Vec<Seg2>], axis_origin: Vec2, axis_dir: Vec2, start: f64, sweep: f64) -> Result<Body> {
    revolved_sheet(plane, chains, (axis_origin, axis_dir), start, sweep, false, None)
}

fn revolved_sheet(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    (axis_origin, axis_dir): (Vec2, Vec2),
    start: f64,
    sweep: f64,
    faced: bool,
    joins: Option<&dyn Fn(&Seg2, &Seg2) -> bool>,
) -> Result<Body> {
    use std::f64::consts::TAU;
    crate::checks::revolve_sheet(plane, chains, axis_origin, axis_dir, start, sweep)?;
    let d = axis_dir.normalized().ok_or_else(|| invalid("revolve axis has no direction"))?;
    let side = |p: Vec2| d.cross(p - axis_origin);
    let on_axis = |p: Vec2| side(p).abs() < 1e-7;
    let (origin, n) = (plane.to_world(axis_origin), plane.normal());
    let axis = plane.dir_to_world(d).normalized().ok_or_else(|| invalid("revolve frame has no axis"))?;
    let mut pieces = Vec::with_capacity(chains.len());
    for chain in numbered(chains) {
        // On one side of the axis; the point farthest from it fixes the turning sense.
        let pts: Vec<Vec2> = chain.iter().flat_map(|(s, _)| s.polyline(1e-3)).collect();
        if pts.iter().any(|p| side(*p) < -1e-7) && pts.iter().any(|p| side(*p) > 1e-7) {
            return Err(invalid("the curves cross the revolve axis"));
        }
        let far = pts.iter().copied().max_by(|a, c| side(*a).abs().total_cmp(&side(*c).abs())).filter(|p| !on_axis(*p));
        let Some(far) = far else { return Err(invalid("the curves lie on the revolve axis")) };
        let a = if axis.cross(plane.to_world(far) - origin).dot(n) < 0.0 { axis * -1.0 } else { axis };
        let (Some((first, _)), Some((last, _))) = (chain.first(), chain.last()) else { return Err(invalid("an empty curve chain")) };
        if first.start().dist(last.end()) <= 1e-6 && pts.iter().any(|p| on_axis(*p)) {
            return Err(invalid("not supported yet: a closed curve touching the revolve axis"));
        }
        // The chain starts `start` round: its sketch frame turned there.
        let turn = |v: Vec3| crate::build::rotate_about(v, Vec3::ZERO, a, start);
        let turned = Plane { origin: crate::build::rotate_about(plane.origin, origin, a, start), x: turn(plane.x), y: turn(plane.y) };
        let (k, angle) = if sweep < 0.0 { (a * -1.0, -sweep) } else { (a, sweep) };
        let swept = SweptChain::of(&turned, &chain, joins)?;
        let r = imp::revolved(&swept.curves, origin, k, angle.min(TAU))?;
        let r = if faced { faced_by_curves(r, &turned, &swept.numbered)? } else { r };
        let h = swept_from(&r, &turned, &swept.numbered, &swept.runs);
        pieces.push((r, h));
    }
    sheet_of(pieces, false, &[])
}

/// A surface swept from chains of sketch segments on `plane` along a path, the whole of it wherever
/// along it they are drawn, turning with it (SMLib's curve sweep: along lines an extrusion, round arcs about one axis a
/// revolution, exactly); at a corner the walls meet in a mitre, as the solid sweep's do. The
/// walls form one surface body with no caps; its history has no operands: every face is new.
pub fn sweep_sheet(plane: &Plane, chains: &[Vec<Seg2>], path: &[crate::PathSeg]) -> Result<Body> {
    sweep_sheet_with(plane, chains, path, &crate::SweepOptions::default())
}

/// [`sweep_sheet`] with sweep options: orientation, twist, end scale and guide rails place the
/// chains at stations along the path by [`crate::sweep_path`]'s laws (each section the chain's
/// exact image) for SMLib to skin the walls through.
pub fn sweep_sheet_with(plane: &Plane, chains: &[Vec<Seg2>], path: &[crate::PathSeg], ctl: &crate::SweepOptions) -> Result<Body> {
    swept_sheet(plane, chains, path, ctl, None)
}

/// [`sweep_sheet_with`] with each run of free-form segments that `one_curve` says are pieces of
/// one curve (the Bezier spans of one spline or ellipse) swept as that curve into one wall, as
/// [`extrude_sheet_whole_curves`] extrudes them; at a corner of the path the run's walls meet in
/// one mitre. A twist, an end scale, guide rails or an orientation direction place the chains at
/// stations along the path as [`sweep_sheet_with`] does, whatever `one_curve` says, as the solid
/// sweep's walls ([`crate::sweep_whole_sides`]) are.
pub fn sweep_sheet_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    path: &[crate::PathSeg],
    ctl: &crate::SweepOptions,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    swept_sheet(plane, chains, path, ctl, Some(&joining(one_curve)))
}

/// [`sweep_sheet_point_path_with`] with whole curves ([`sweep_sheet_whole_curves`]).
pub fn sweep_sheet_point_path_whole_curves(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    path: &crate::PointPath,
    ctl: &crate::SweepOptions,
    one_curve: &dyn Fn(&Seg2, &Seg2) -> bool,
) -> Result<Body> {
    sweep_sheet_whole_curves(plane, chains, &crate::point_path::path_segs(path)?, ctl, one_curve)
}

fn swept_sheet(
    plane: &Plane,
    chains: &[Vec<Seg2>],
    path: &[crate::PathSeg],
    ctl: &crate::SweepOptions,
    joins: Option<&dyn Fn(&Seg2, &Seg2) -> bool>,
) -> Result<Body> {
    crate::checks::sweep_sheet(plane, chains, path, ctl)?;
    let runs = smooth_runs(path)?;
    let controlled = ctl.varies() || ctl.is_placed();
    if controlled && runs.len() > 1 {
        return Err(imp::refuse(
            "sweep with a twist, an end scale, guide rails or an orientation by a direction or by faces along a path with corners",
        ));
    }
    let translate = ctl.orientation == crate::SweepOrientation::Parallel;
    // Chains drawn away from the path's start are carried there first, as the solid sweep's
    // profile is: the walls follow the whole path and pass through the chains where they lie.
    let plane = &crate::smlib_sweeps::placed_at_path_start(plane, chains.iter().flatten(), path, ctl)?;
    let mut pieces = Vec::with_capacity(chains.len());
    for chain in numbered(chains) {
        if runs.len() > 1 {
            pieces.extend(imp::cornered(plane, &chain, path, &runs, translate, joins)?);
            continue;
        }
        if controlled {
            let r = imp::swept_stations(plane, &chain, path, ctl)?;
            let h = swept_from(&r, plane, &chain, &[]);
            pieces.push((r, h));
            continue;
        }
        let swept = SweptChain::of(plane, &chain, joins)?;
        let r = imp::swept(&swept.curves, path, translate)?;
        let h = swept_from(&r, plane, &swept.numbered, &swept.runs);
        pieces.push((r, h));
    }
    sheet_of(pieces, runs.len() > 1, &[])
}

/// The path's segments in runs along which its direction carries on (within a thousandth of a
/// radian across each joint): a new run starts at each corner.
fn smooth_runs(path: &[crate::PathSeg]) -> Result<Vec<std::ops::Range<usize>>> {
    let ends: Vec<(Vec3, Vec3)> =
        path.iter().map(crate::PathSeg::tangents).collect::<Option<_>>().ok_or_else(|| invalid("a path segment has no direction"))?;
    let mut runs = Vec::new();
    let mut from = 0;
    for (i, w) in ends.windows(2).enumerate() {
        if w[0].1.dot(w[1].0) < (1e-3f64).det_cos() {
            runs.push(from..i + 1);
            from = i + 1;
        }
    }
    runs.push(from..path.len());
    Ok(runs)
}

/// How `path` closes: `None` where it ends away from its start, else whether it turns a corner
/// there (its last direction off its first by more than a run carries on through,
/// [`smooth_runs`]), as [`crate::PathSeg::closes`] finds it.
fn closes(path: &[crate::PathSeg]) -> Option<bool> {
    crate::PathSeg::closes(path, 1e-6, (1e-3f64).det_cos())
}

/// A surface swept from chains of sketch segments on `plane` along a 3D polyline path: along the
/// lines between its points, as [`sweep_sheet`] sweeps them.
pub fn sweep_sheet_points(plane: &Plane, chains: &[Vec<Seg2>], path: &[Vec3]) -> Result<Body> {
    sweep_sheet_points_with(plane, chains, path, &crate::SweepOptions::default())
}

/// [`sweep_sheet_points`] with sweep options (see [`sweep_sheet_with`]).
pub fn sweep_sheet_points_with(plane: &Plane, chains: &[Vec<Seg2>], path: &[Vec3], ctl: &crate::SweepOptions) -> Result<Body> {
    sweep_sheet_with(plane, chains, &crate::adopt::polyline_path(path)?, ctl)
}

/// A surface swept from chains of sketch segments on `plane` along a path through 3D sketch curves
/// ([`crate::PointPath`]): each drawn 3D spline exactly, as its spans, and each polyline as the
/// lines between its points, as the solid sweep follows them ([`crate::sweep_point_path_with`]).
/// A smooth spline is one smooth run, so each chain sweeps to one wall along it (#17828).
pub fn sweep_sheet_point_path_with(plane: &Plane, chains: &[Vec<Seg2>], path: &crate::PointPath, ctl: &crate::SweepOptions) -> Result<Body> {
    sweep_sheet_with(plane, chains, &crate::point_path::path_segs(path)?, ctl)
}

/// A surface lofted through two or more sections, each a chain of sketch segments on its plane,
/// all open or all closed: ruled between two sections, smooth through three or more. Closed
/// sections are matched as the solid loft matches them; open ones are split to the same number of
/// segments (longest first) and each turned to run the way the one before it does. Walls only, no
/// caps; the history has no operands: every face is new.
///
/// The faces face the side [`extrude_sheet`]'s do at the first section: its curve's direction
/// crossed with its plane's normal. A closed section's direction is counted counter-clockwise
/// about the normal, so the walls face out of the region the sections bound, as a solid loft's
/// faces do; an open one's is the way it runs.
pub fn loft_sheet(sections: &[(Plane, Vec<Seg2>)]) -> Result<Body> {
    loft_sheet_with_rails(sections, &[], crate::RailFit::Scale)
}

/// [`loft_sheet`] following 1…16 guide rails (polylines from the first section to the last,
/// through every section's curve; see [`crate::loft_rails`]), `fit` saying how they reshape the
/// sections between. Without rails, the plain sheet loft.
///
/// The k-th segments of every section make a column: one skin runs through every column, so the
/// walls share their seams (#14048), each wall named by its column's segments.
pub fn loft_sheet_with_rails(sections: &[(Plane, Vec<Seg2>)], rails: &[Vec<Vec3>], fit: crate::RailFit) -> Result<Body> {
    lofted_sheet(sections, None, rails, fit, true, &LoftShape::default())
}

/// [`loft_sheet_with_rails`] where the pieces of one drawn curve are one curve for the loft
/// (#17014): `joins[s][i]` says that piece `i` of section `s` comes from the same sketch curve as
/// piece `i - 1` (for a closed section, piece 0 as the last). Each open section is cut into runs
/// where its pieces do not, and at corners; each run is lofted as one curve, its pieces joined at
/// the speed they meet with, so points pair across the sections by that curve's own parameter
/// and the walls are as smooth as the sections (solidcore's `loft_runs`). Only corners and the
/// joints between separately drawn curves give edges. [`loft_sheet_with_rails`] takes every
/// piece as a curve of its own, as designs saved before this did.
pub fn loft_sheet_with_rails_joined(sections: &[(Plane, Vec<Seg2>)], joins: &[Vec<bool>], rails: &[Vec<Vec3>], fit: crate::RailFit) -> Result<Body> {
    lofted_sheet(sections, Some(joins), rails, fit, true, &LoftShape::default())
}

/// [`loft_sheet_with_rails_joined`] as designs saved before it faced its faces built it: each wall
/// along the normal of the surface SMLib skins it with, whichever way the sections run.
pub fn loft_sheet_with_rails_legacy_sides(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
) -> Result<Body> {
    lofted_sheet(sections, Some(joins), rails, fit, false, &LoftShape::default())
}

/// [`loft_sheet_with_rails_joined`] (or, with `faced` false, [`loft_sheet_with_rails_legacy_sides`])
/// with its shape control (#16528): `shape`'s connectors pair across the sections (on closed
/// sections in the matching, on open ones as boundaries of strips that pair), and its ends leave
/// as it says (refused with rails). With one or two rails on closed sections, each rail's point
/// on a section pairs with its point on the next. A plain [`LoftShape`] is the loft without it.
pub fn loft_sheet_shaped(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    faced: bool,
    shape: &LoftShape,
) -> Result<Body> {
    lofted_sheet(sections, Some(joins), rails, fit, faced, shape)
}

/// [`loft_sheet_shaped`] whose ends meet the straight extrusion of their section square to its
/// plane (#20545), as a solid loft's do ([`LoftShape::continuity`]): `continuity[e]` `g0` passes
/// through that section, `g1` leaves it square to its plane, `g2` also with no bend across it,
/// `g3` also with no change of that bend, all exactly (solidcore's square ends,
/// `solidcore_ops::sweep::loft_sheet_with_ends`). `crown[e]` (−0.9 to 3) scales how fast a square
/// end leaves, as the sampled blend's crown does: 0 at the speed of the straight way to the next
/// section. The sections are planar sketch chains, joined as [`loft_sheet_shaped`] takes them, with
/// no rails, connectors or end angles; at least one end is above `g0`.
/// `homogeneous_spacing` as [`LoftShape::homogeneous_spacing`], `control_point_ends` as
/// [`LoftShape::control_point_ends`], `steady` as [`LoftShape::steady_halves`].
///
/// # Errors
/// Both ends `g0`, an end past `g3`, a crown outside −0.9 to 3, and what [`loft_sheet_shaped`]
/// refuses.
pub fn loft_sheet_square_ends(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    faced: bool,
    continuity: [crate::Continuity; 2],
    crown: [f64; 2],
    homogeneous_spacing: bool,
    control_point_ends: bool,
    steady: bool,
) -> Result<Body> {
    use crate::continuity_order::Construction;
    use solidcore_ops::sweep::LoftEnd;
    if continuity == [crate::Continuity::G0; 2] {
        return Err(invalid("a surface loft with square ends needs an end above g0"));
    }
    let mut ends = [LoftEnd::Free; 2];
    for ((end, g), c) in ends.iter_mut().zip(continuity).zip(crown) {
        let g = crate::continuity_order::built_by(g, Construction::LoftEnds)?;
        if !(-0.9..=3.0).contains(&c) {
            return Err(invalid("a surface loft's crown must be within -0.9 and 3"));
        }
        if g != crate::Continuity::G0 {
            *end = LoftEnd::Square { weight: 1.0 + c, order: g.order(), by_control_points: control_point_ends };
        }
    }
    let shape = LoftShape { steady_halves: steady, ..LoftShape::default() };
    let (all_closed, matched, reversed) = sheet_matched(sections, Some(joins), &[], &shape)?;
    // An end square to the plane draws the sheet off the ring its sections bound (#33031).
    if all_closed && in_one_plane(&matched) {
        return Err(KernelError::Failed(
            "not supported yet: an end above g0 on a surface loft between closed sections in one plane: set both ends to g0".into(),
        ));
    }
    let lofted = sheet_rows(&matched, all_closed, reversed, &[], crate::RailFit::default(), homogeneous_spacing)?;
    // The rows run as the sections were matched: last section first when `reversed`.
    let [a, b] = ends;
    let (r, sources) = imp::lofted_with_ends(&lofted.curves, if reversed { [b, a] } else { [a, b] }, homogeneous_spacing)?;
    named_sheet(r, sources, &matched, all_closed, faced)
}

/// The lofted sheet `body` kept between two of the sections it runs through: `sections` are all of
/// them as the loft was given them, in its order (which tells them apart where the loft passes
/// one place twice), `keep` the indices of the two, and each wall's surface is
/// cut back, exactly, to the lines of it those sections lie along (solidcore's
/// `loft_relimit::relimit_between_sections`). Each wall stays the face it was (its history over
/// `[body]` modified, carried back to what `body` was made from), so it keeps its name; the
/// walls are sewn again where they met.
///
/// # Errors
/// A wall that is neither one untrimmed spline face nor a flat one of three or four edges (a
/// blended or a trimmed loft), a section that does not run across a wall along one line of its surface, both on one line, or sections whose
/// order does not tell which of several lines is theirs: all refused as invalid input, naming the
/// reason. Stopped work is [`KernelError::Stopped`].
pub fn loft_sheet_relimited(body: &Body, sections: &[SpaceLoftSection], keep: [usize; 2]) -> Result<Body> {
    // A loft through sketch sections is made from no operand bodies: its history names profile
    // segments, which the composed history keeps.
    Ok(record::after(loft_sheet_cut_back(body, sections, keep)?, body, &[]))
}

/// [`loft_sheet_relimited`] with its history over `[body]`, not carried back to what `body` was
/// made from.
pub(crate) fn loft_sheet_cut_back(body: &Body, sections: &[SpaceLoftSection], keep: [usize; 2]) -> Result<Body> {
    let curves = sections.iter().map(section_curves).collect::<Result<Vec<_>>>()?;
    // A section's curves by `steps` steps along each.
    let sample = |section: usize, steps: usize| {
        curves
            .get(section)
            .into_iter()
            .flatten()
            .flat_map(|c| (0..=steps).filter_map(move |k| crate::loft_rails::point_at(c, k as f64 / steps.max(1) as f64)))
            .map(|p| [p.x, p.y, p.z])
            .collect()
    };
    let walls = solidcore_ops::loft_relimit::relimit_between_sections(body.record(), sections.len(), keep, &sample).map_err(relimit_failure)?;
    // One wall has nothing to be sewn to: sewn all the same, a part that ends where it starts (the
    // loft runs out and back through one place) would be sewn to itself there, which is refused.
    let sew = walls.len() > 1;
    let pieces = walls.into_iter().enumerate().map(|(i, wall)| (wall, vec![record::from_face(0, i, Change::Modified)])).collect();
    sheet_of(pieces, sew, &[body])
}

/// solidcore's error at [`loft_sheet_relimited`]: a loft that cannot stop at the sections is
/// invalid input, in solidcore's words; the rest as [`crate::body::ops_failure`], so stopped work
/// stays a stop.
fn relimit_failure(e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Unsupported(why) => KernelError::Invalid(format!("the loft cannot stop at those sections: {why}")),
        solidcore_ops::Error::Argument => KernelError::Invalid(format!("the loft cannot stop at those sections: {e}")),
        e => crate::body::ops_failure("stopping the loft at its sections", e),
    }
}

/// A loft section's pieces as exact curves.
fn section_curves(sec: &SpaceLoftSection) -> Result<Vec<solidcraft_geom::bspline::CurveN<4>>> {
    match sec {
        SpaceLoftSection::Planar { plane, segs } => {
            checked_planar_space_section(plane, segs)?;
            segs.iter().map(|s| crate::loft_rails::nurbs(&crate::freeform::segment(plane, s)?.0)).collect()
        }
        SpaceLoftSection::Space(path) => crate::point_path::path_segs(path)?.iter().map(crate::loft_rails::path_seg_nurbs).collect(),
    }
}

pub use solidcraft_kernel_api::op_values::{SpaceLoftPoint, SpaceLoftSection};

/// [`loft_sheet_with_rails`] for sections that include 3D sketch curves (or mixed planar and 3D
/// sketch sections), all open, following up to 16 guide rails (`fit` saying how they reshape the
/// sections between). Without rails the skin runs through the sections' own curves, exactly, as
/// the plain [`loft_sheet`] does through planar ones (#32055). Closed sections, all of them
/// closed and with no rails, are paired in a frame of each (its mean plane) and lofted through
/// their own curves too (#32025).
///
/// # Errors
/// [`KernelError::TooLarge`] for a section of more than 4096 pieces, or more curves in all the
/// sections and stations than the skin takes (`solidcore_ops::sweep::MAX_CURVES`);
/// [`KernelError::DegenerateStrip`] for two curves of next open sections on one straight line (a
/// strip with no area), without rails; invalid input for sections with such strips only, and
/// for fewer than 2 or more than 50 sections, an empty one, open and closed sections together,
/// or a closed one with no area; not supported yet ([`KernelError::Failed`]): closed sections
/// with rails, and a closed 3D section with a curve square to its mean plane or a rational
/// curve of degree 3 or more.
pub fn loft_sheet_space_with_rails(sections: &[SpaceLoftSection], rails: &[Vec<Vec3>], fit: crate::RailFit) -> Result<Body> {
    lofted_sheet_space(sections, None, rails, fit, true, false, false)
}

/// [`loft_sheet_space_with_rails`] where the pieces of one drawn curve are one curve for the loft,
/// as [`loft_sheet_with_rails_joined`]: `joins[s]` says which pieces of a planar section `s` come
/// from the sketch curve of the piece before them; a 3D section's pieces are joined within each
/// 3D sketch curve of its path ([`crate::PointPath`]'s pieces). `homogeneous_spacing` as
/// [`LoftShape::homogeneous_spacing`], `steady` as [`LoftShape::steady_halves`].
pub fn loft_sheet_space_with_rails_joined(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    lofted_sheet_space(sections, Some(joins), rails, fit, true, homogeneous_spacing, steady)
}

/// [`loft_sheet_space_with_rails_joined`] as designs saved before `faced` built it: each wall
/// along the normal of the surface SMLib skins it with.
pub fn loft_sheet_space_with_rails_legacy_sides(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    lofted_sheet_space(sections, Some(joins), rails, fit, false, homogeneous_spacing, steady)
}

/// Whether the ends of an ordered planar section meet, at the sketch chain's join tolerance.
/// This distinguishes a loop from an open chain; it does not validate the section.
#[must_use]
pub fn loft_section_closed(chain: &[Seg2]) -> bool {
    solidcore_ops::sweep::loft_section_closed(chain, 1e-6)
}

/// Whether a planar sketch chain spans a plane of its own (solidcore's
/// `loft_section_spans_plane`): a section [`loft_sheet_square_ends`] can be square to.
#[must_use]
pub fn loft_section_spans_plane(chain: &[Seg2]) -> bool {
    solidcore_ops::sweep::loft_section_spans_plane(chain)
}

/// An uncapped loft through two closed planar sketch sections with a single G1 end. The
/// original segments are the position constraints and name the walls; `tangent_at` selects
/// section 0 or 1, `crown` shapes that end, and `faced` sets the side of the sheet as in
/// [`loft_sheet_with_rails`].
pub fn loft_sheet_planar_g1(sections: &[(Plane, Vec<Seg2>); 2], tangent_at: usize, crown: f64, faced: bool) -> Result<Body> {
    let sections = sections.each_ref().map(|(plane, chain)| solidcore_ops::sweep::LoftSection { plane: *plane, segs: chain.clone() });
    let ops = |e| failed(format!("surface loft: {e}"));
    let (r, sources) = solidcore_ops::sweep::loft_sheet_planar_g1(&sections, tangent_at, crown, faced).map_err(ops)?;
    let h = sources.iter().map(record::profile).collect();
    sheet_of(vec![(r, h)], false, &[])
}

/// Whether a sheet loft's `sections` are all closed (`true`) or all open, checked as a loft takes
/// them: 2 to 50 sections, each with curves, on a frame, its chain valid.
fn sheet_sections_closed(sections: &[(Plane, Vec<Seg2>)]) -> Result<bool> {
    if sections.len() < 2 || sections.len() > 50 {
        return Err(invalid("a loft needs 2…50 sections"));
    }
    let closed: Vec<bool> = sections
        .iter()
        .map(|(_, c)| match (c.first(), c.last()) {
            (Some(_), Some(_)) if c.len() <= 4096 => Ok(loft_section_closed(c)),
            _ => Err(invalid("a loft section has no curves, or too many")),
        })
        .collect::<Result<_>>()?;
    let all_closed = closed.iter().all(|c| *c);
    if !all_closed && closed.iter().any(|c| *c) {
        return Err(invalid("the loft sections must be all open or all closed"));
    }
    for (plane, chain) in sections {
        if !crate::build::frame_ok(plane) {
            return Err(invalid("a loft section's frame is not finite and orthonormal"));
        }
        crate::checks::chains(std::slice::from_ref(chain), "loft")?;
    }
    Ok(all_closed)
}

/// A sheet loft's sections, checked, as its skin pairs them ([`closed_sections`],
/// [`open_sections`]) with `shape`'s connectors: whether they are closed, the matched sections,
/// and whether they run from the section given last.
fn sheet_matched(
    sections: &[(Plane, Vec<Seg2>)],
    joins: Option<&[Vec<bool>]>,
    rails: &[Vec<Vec3>],
    shape: &LoftShape,
) -> Result<(bool, Vec<crate::loft_rails::Section>, bool)> {
    let all_closed = sheet_sections_closed(sections)?;
    // No joins given: every piece a curve of its own.
    let joins = joins.filter(|j| !j.is_empty());
    if joins.is_none() && !shape.is_plain() {
        return Err(invalid("a loft's connectors and end angles need its sections' runs of one curve"));
    }
    loft_shape::refuse_leave_with_rails(shape, rails.len())?;
    if rails.len() > 2 && !shape.connectors.is_empty() {
        return Err(loft_shape::refuse_many_rails());
    }
    let (matched, reversed) = if all_closed {
        // Sections in one plane bound a flat ring where nothing draws the sheet off it (#33031).
        let ring = loft_shape::makes_ring(rails, shape);
        closed_sections(sections, joins, rails, &shape.connectors, ring)?
    } else {
        (open_sections(sections, joins, &shape.connectors, shape.steady_halves)?, false)
    };
    Ok((all_closed, matched, reversed))
}

/// The rows a sheet loft along one or two `rails` (or none) skins: the matched sections and the
/// stations between them. `homogeneous_spacing` as [`LoftShape::homogeneous_spacing`].
fn sheet_rows(
    matched: &[crate::loft_rails::Section],
    all_closed: bool,
    reversed: bool,
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    homogeneous_spacing: bool,
) -> Result<crate::loft_rails::RailedRows> {
    let lofted = crate::loft_rails::railed_with_contacts(matched, all_closed, reversed, rails, fit, homogeneous_spacing)?;
    let curves: usize = lofted.curves.iter().map(Vec::len).sum();
    if curves > solidcore_ops::sweep::MAX_CURVES {
        return Err(invalid(format!(
            "a surface loft takes at most {} curves in all its sections and stations, this one has {curves}",
            solidcore_ops::sweep::MAX_CURVES
        )));
    }
    Ok(lofted)
}

/// The end frames of the sheet [`loft_sheet_shaped`] builds ([`crate::loft_sheet_end_frames`]):
/// matched and skinned through the same rows, the frames in the order the sections are given.
pub fn loft_sheet_end_frames(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    shape: &LoftShape,
) -> Result<[crate::LoftEndFrame; 2]> {
    let (all_closed, matched, reversed) = sheet_matched(sections, Some(joins), rails, shape)?;
    if rails.len() > 2 {
        return Err(invalid("a surface loft along three or more guide rails has no end frames"));
    }
    let lofted = sheet_rows(&matched, all_closed, reversed, rails, fit, shape.homogeneous_spacing)?;
    Ok(loft_shape::frames_given(imp::lofted_end_frames(&lofted, shape.homogeneous_spacing)?, reversed))
}

fn lofted_sheet(
    sections: &[(Plane, Vec<Seg2>)],
    joins: Option<&[Vec<bool>]>,
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    faced: bool,
    shape: &LoftShape,
) -> Result<Body> {
    let (all_closed, matched, reversed) = sheet_matched(sections, joins, rails, shape)?;
    if rails.len() > 2 {
        // solidcore's skin is open, so a closed loop's sheet is not built along three or more rails.
        if all_closed {
            return Err(KernelError::Failed("not supported yet: a sheet loft of closed sections along three or more guide rails".into()));
        }
        let skin = crate::smlib_sweeps::skin_sections(&matched)?;
        return all_new(Body::from_record(crate::smlib_sweeps::railed_skin(&skin, rails, fit, false, shape.homogeneous_spacing)?)?, &[]);
    }
    let lofted = sheet_rows(&matched, all_closed, reversed, rails, fit, shape.homogeneous_spacing)?;
    let ring = all_closed && in_one_plane(&matched);
    // The rows run as the sections were matched: last section first when `reversed`.
    let leaves = loft_shape::leaves(shape, reversed)?;
    let skin = if lofted.contacts.is_empty() {
        imp::lofted(&lofted.curves, leaves, reversed, shape.homogeneous_spacing)
    } else {
        imp::lofted_contacts(&lofted, leaves, shape.homogeneous_spacing)
    };
    if ring {
        let (r, sources) = skin?;
        return flat_ring(named_sheet(r, sources, &matched, all_closed, false)?, &matched, faced);
    }
    // (a skin refused for its walls is named by its sections too)
    lofted.refuse_crossed(skin.and_then(|(r, sources)| named_sheet(r, sources, &matched, all_closed, faced)), true)
}

/// Whether the matched closed sections all lie in one plane, a 3D section's its mean plane.
fn in_one_plane(matched: &[crate::loft_rails::Section]) -> bool {
    let loops: Option<Vec<_>> = matched.iter().map(|s| Some((s.plane?, solidcore_record::Loop2 { segs: s.segs.clone() }))).collect();
    loops.is_some_and(|loops| crate::build::all_in_one_plane(&loops))
}

/// The flat sheet between closed sections `matched` in one plane (#33031), facing the way the
/// first section's plane does when `faced`; refused where it lies over itself.
///
/// The outlines are nested ([`crate::build::closed_loft_reversed`]), so what can fold is the
/// pairing: a stretch of one outline joined to a stretch of the other it does not face. The
/// skin's area, counted negative where it is turned over, is the difference of the areas the
/// outlines enclose. Its faces' area is that only where no part is turned over, provided no face
/// has an outline that crosses itself, half of which a flat face counts negative too.
fn flat_ring(sheet: Body, matched: &[crate::loft_rails::Section], faced: bool) -> Result<Body> {
    let encloses = |s: Option<&crate::loft_rails::Section>| s.map_or(0.0, |s| solidcore_record::Loop2 { segs: s.segs.clone() }.signed_area().abs());
    let (first, last) = (encloses(matched.first()), encloses(matched.last()));
    let covered = crate::measure(&sheet)?.area;
    if !((covered - (first - last).abs()).abs() <= RING_AREA * first.max(last)) || sheet.crossed_face_loops()? > 0 {
        return Err(folded_ring());
    }
    let Some((plane, segs)) = matched.first().and_then(|s| Some((s.plane?, &s.segs))).filter(|_| faced) else {
        return Ok(sheet);
    };
    let r = sheet.record();
    // Asked at the middle of each piece of the first outline: x crossed with y is the normal.
    let samples: Vec<(Vec3, Vec3)> = segs.iter().map(|s| (plane.to_world(s.point_at(0.5)), plane.x)).collect();
    let accept = 4.0 * r.edges.iter().map(|e| e.tolerance).fold(r.tolerance, f64::max).max(1e-6);
    if solidcore_ops::query::Query::new(r).faces_against(plane.y, &samples, accept).is_empty() {
        return Ok(sheet);
    }
    // One skin faces one way: all of it is turned.
    let all: Vec<(usize, bool)> = (0..r.faces.len()).map(|f| (f, true)).collect();
    taken(&sheet, r, &all).map(|t| record::after(t, &sheet, &[]))
}

/// The refusal of a sheet between nested sections in one plane whose pairing folds it.
fn folded_ring() -> KernelError {
    invalid(
        "the closed loft sections lie in one plane and the sheet between them would lie over itself: a part of one section is joined to points of the next that it does not face (connectors choose those)",
    )
}

/// The refusal of a band between loops about one mean plane that runs through itself.
fn crossed_band() -> KernelError {
    invalid(
        "the closed loft sections lie about one plane and the sheet between them would pass through itself: a part of one section is joined to points of the next that it does not face",
    )
}

/// How far the area of a flat ring's faces may be from the difference of its outlines' areas, as a
/// part of the larger outline's: what a curved outline's area is measured to.
const RING_AREA: f64 = 1e-6;

/// The sheet a planar loft's skin `r` makes, each face named by the section curves `sources` says
/// it is skinned from, and faced as [`lofted_sheet`] faces it.
fn named_sheet(r: Brep, sources: Option<Vec<Vec<usize>>>, matched: &[crate::loft_rails::Section], all_closed: bool, faced: bool) -> Result<Body> {
    let h = match sources {
        // each face named by the curves of every section in the columns of its curves (curve k
        // of a section of n is any s n + k)
        Some(faces) => {
            let n = matched.first().map_or(0, |s| s.curves.len());
            faces
                .iter()
                .map(|cs| {
                    let ks: BTreeSet<usize> = cs.iter().filter_map(|c| c.checked_rem(n)).collect();
                    record::profile(ks.iter().flat_map(|k| matched.iter().filter_map(|s| s.numbers.get(*k)).flatten()))
                })
                .collect()
        }
        // a skin the kernel did not trace: its faces are named from their geometry
        None => vec![record::generated(Vec::new()); r.faces.len()],
    };
    let sheet = sheet_of(vec![(r, h)], false, &[])?;
    match matched.first() {
        Some(first) if faced => faced_at_section(sheet, first, all_closed),
        _ => Ok(sheet),
    }
}

fn lofted_sheet_space(
    sections: &[SpaceLoftSection],
    joins: Option<&[Vec<bool>]>,
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    faced: bool,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    if sections.len() < 2 || sections.len() > 50 {
        return Err(invalid("a loft needs 2…50 sections"));
    }
    // No joins given: every piece a curve of its own.
    let joins = joins.filter(|j| !j.is_empty());
    let closed: Vec<bool> = sections.iter().map(space_loft_section_closed).collect();
    let all_closed = closed.iter().all(|c| *c);
    if closed.iter().any(|c| *c) {
        if !rails.is_empty() {
            return Err(KernelError::Failed("not supported yet: guide rails on a closed section in a loft through 3D sketch curves".into()));
        }
        let empty = |sec: &SpaceLoftSection| -> Result<bool> {
            Ok(match sec {
                SpaceLoftSection::Planar { segs, .. } => segs.is_empty(),
                SpaceLoftSection::Space(path) => crate::point_path::path_segs_by_piece(path)?.is_empty(),
            })
        };
        for sec in sections {
            if empty(sec)? {
                return Err(invalid("a loft section has no curves"));
            }
        }
        if !all_closed {
            return Err(invalid("the loft sections must be all open or all closed"));
        }
    }
    let (matched, reversed) =
        if all_closed { closed_space_sections(sections, joins)? } else { (open_space_sections(sections, joins, steady)?, false) };
    if rails.len() > 2 {
        let skin = crate::smlib_sweeps::skin_sections(&matched)?;
        return all_new(Body::from_record(crate::smlib_sweeps::railed_skin(&skin, rails, fit, false, homogeneous_spacing)?)?, &[]);
    }
    let mut lofted = crate::loft_rails::railed_with_contacts(&matched, all_closed, reversed, rails, fit, homogeneous_spacing)?;
    let ring = all_closed && in_one_plane(&matched);
    let flat = ring && all_flat(sections)?;
    // Loops flat to FLAT_LOOP are taken as flat, as a solid loft takes them: their curves are moved
    // onto the one plane, so the ring is flat and [`flat_ring`] can tell a fold by its area.
    if let Some(plane) = matched.first().and_then(|s| s.plane).filter(|_| flat) {
        for curve in lofted.curves.iter_mut().flatten() {
            cad_geom::space_section::onto_plane(&mut curve.ctrl, &plane);
        }
    }
    let curves: usize = lofted.curves.iter().map(Vec::len).sum();
    if curves > solidcore_ops::sweep::MAX_CURVES {
        return Err(KernelError::TooLarge(format!(
            "a surface loft takes at most {} curves in all its sections and stations, this one has {curves}",
            solidcore_ops::sweep::MAX_CURVES
        )));
    }
    // A strip whose two curves lie on one line (a section moved along its own straight piece) has
    // no area, and the skin leaves it out (#32998). Open sections without rails are refused by
    // its kind instead: a caller blends those, and designs keep that blend (#32055).
    if rails.is_empty()
        && !all_closed
        && let Some((section, curve, column)) = imp::strip_without_area(&lofted.curves)?
    {
        return Err(KernelError::DegenerateStrip { section, curve, column });
    }
    // The rows run as the sections were matched: last section first when `reversed`.
    let skin = if lofted.contacts.is_empty() {
        imp::lofted(&lofted.curves, [Default::default(); 2], reversed, homogeneous_spacing)
    } else {
        imp::lofted_contacts(&lofted, [Default::default(); 2], homogeneous_spacing)
    };
    if flat {
        let (r, sources) = skin?;
        return flat_ring(named_sheet(r, sources, &matched, all_closed, false)?, &matched, faced);
    }
    if ring {
        // Loops about one mean plane that are not flat, one inside the next seen square to it: a
        // band that may run up and down, through itself only where its pairing folds. What is looked
        // for is an edge of one face through another; faces that cross clear of every edge, or a
        // face through itself, are not found.
        let (r, sources) = skin?;
        let band = named_sheet(r, sources, &matched, all_closed, faced)?;
        let crossed = crate::watch::under_stop(|| crate::validity::sheet_crossing(&band));
        // (a stop comes back as the check's own error, in words)
        if crossed.is_err() && crate::watch::stopped() {
            return Err(KernelError::Stopped("surface loft: cancelled".into()));
        }
        return match crossed {
            Ok(false) => Ok(band),
            Ok(true) => Err(crossed_band()),
            Err(why) => Err(failed(format!("surface loft: the sheet could not be checked for passing through itself: {why}"))),
        };
    }
    // (a skin refused for its walls is named by its sections too)
    lofted.refuse_crossed(skin.and_then(|(r, sources)| named_sheet(r, sources, &matched, all_closed, faced)), true)
}

/// Whether every closed section is flat: a planar one is, a 3D one where it lies within
/// [`FLAT_LOOP`] of its mean plane.
fn all_flat(sections: &[SpaceLoftSection]) -> Result<bool> {
    use cad_geom::space_section::{farthest_off, section_frame};
    for sec in sections {
        let SpaceLoftSection::Space(path) = sec else { continue };
        let spans: Vec<crate::PathSeg> = crate::point_path::path_segs_by_piece(path)?.iter().map(|(s, _)| *s).collect();
        let off = section_frame(&spans).and_then(|plane| farthest_off(&spans, &plane, FLAT_LOOP));
        if !off.is_some_and(|off| off <= FLAT_LOOP) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a section of a loft through 3D sketch curves ([`loft_sheet_space_with_rails`]) is
/// closed: a planar one whose ends meet at the sketch chain's join tolerance
/// ([`loft_section_closed`]), a 3D one whose path ends within 1e-6 mm of where it starts. A
/// section with no curves, or a path that does not read, is not.
#[must_use]
pub fn space_loft_section_closed(sec: &SpaceLoftSection) -> bool {
    match sec {
        SpaceLoftSection::Planar { segs, .. } => !segs.is_empty() && loft_section_closed(segs),
        SpaceLoftSection::Space(path) => crate::point_path::path_segs_by_piece(path)
            .ok()
            .and_then(|segs| Some(segs.first()?.0.start().dist(segs.last()?.0.end()) <= 1e-6))
            .unwrap_or(false),
    }
}

/// Whether a section's ends meet as its curves meet each other: a 3D path's within
/// [`solidcraft_kernel_api::PATH_JOIN`], where the path goes further from its start than that; a
/// planar one's as [`space_loft_section_closed`] says. Wider than that for a path: for a loft
/// whose other sections say it is one of closed sections, so that a loft of open sections stays
/// one.
#[must_use]
pub fn space_loft_section_meets(sec: &SpaceLoftSection) -> bool {
    let SpaceLoftSection::Space(path) = sec else { return space_loft_section_closed(sec) };
    if space_loft_section_closed(sec) {
        return true;
    }
    let Ok(segs) = crate::point_path::path_segs_by_piece(path) else { return false };
    let (Some((first, _)), Some((last, _))) = (segs.first(), segs.last()) else { return false };
    let start = first.start();
    let near = |p: Vec3| p.dist(start) <= solidcraft_kernel_api::PATH_JOIN;
    near(last.end()) && segs.iter().any(|(s, _)| s.along(0.5).is_some_and(|(p, _)| !near(p)))
}

/// How far (mm) a control point of a 3D sketch loop may lie off its plane for the loop to be
/// flat: the tolerance a sketch's planar 3D loops are found to (`profiles_3d`).
const FLAT_LOOP: f64 = 1e-5;

/// How far apart (mm) the ends of two curves of a 3D sketch loop may be and still meet: two ends
/// each within the 1e-5 a sketch's planar 3D loops merge ends to of the point they meet at.
const LOOP_JOINT: f64 = 2e-5;

/// The flat region a closed 3D sketch loop `outer` and the loops `holes` inside it bound
/// (#32026): their plane (the outer loop's own, [`cad_geom::space_section::section_frame`]), the
/// region there with its outline counter-clockwise and its holes clockwise, each segment the
/// loop's exact curve in that plane (`cad_geom::space_section::section_in_frame`), joints no
/// wider than 2e-5 mm closed; which segments run on from the one before as one curve, outline
/// then holes, round each loop's seam too ([`drawn_runs`]); and for each
/// loop the path piece (drawn curve) each of its segments comes from.
///
/// # Errors
/// [`KernelError::Invalid`] for a loop that is not closed, has a gap between two curves wider
/// than 2e-5 mm, encloses no area (a hole too, and once its joints are closed too), does not
/// evaluate, has a curve shorter than 1e-6 mm (once its joints are closed too), or lies off the
/// outline's plane by more than 1e-5 mm;
/// [`KernelError::Failed`] ("not supported yet") for a rational curve of degree 3 or more;
/// [`KernelError::TooLarge`] past 4096 pieces.
pub fn flat_space_region(outer: &crate::PointPath, holes: &[crate::PointPath]) -> Result<(Plane, Region2, Vec<bool>, Vec<Vec<usize>>)> {
    use cad_geom::space_section::{FrameRefusal, close_joints, farthest_off, has_rational, section_frame, section_in_frame, short_segment};
    let loops = std::iter::once(outer).chain(holes).map(crate::point_path::path_segs_by_piece).collect::<Result<Vec<_>>>()?;
    // The points reader starts each piece it reads as points (a polyline) where the piece before
    // it ends, however far apart they are: such a joint is taken only within LOOP_JOINT, as the
    // joints between curves read exactly are (`close_joints` below).
    for (l, path) in loops.iter().zip(std::iter::once(outer).chain(holes)) {
        for (k, piece) in path.pieces.iter().enumerate().skip(1) {
            if crate::point_path::piece_spans(piece)?.is_some() {
                continue;
            }
            let before = l.iter().rev().find(|(_, c)| *c < k).map(|(s, _)| s.end());
            let first = crate::point_path::piece_points(piece).first().copied();
            if let (Some(end), Some(first)) = (before, first)
                && !(end.dist(first) <= LOOP_JOINT)
            {
                return Err(invalid("a 3D sketch loop of a loft section has a gap: its curves must run end to end"));
            }
        }
    }
    let spans_of = |l: &[(crate::PathSeg, usize)]| -> Vec<crate::PathSeg> { l.iter().map(|(s, _)| *s).collect() };
    for l in &loops {
        if l.len() > MAX_SPACE_SECTION_PIECES {
            return Err(too_many_pieces(l.len()));
        }
        let closed = l.first().zip(l.last()).is_some_and(|(a, b)| a.0.start().dist(b.0.end()) <= LOOP_JOINT);
        if !closed {
            return Err(invalid("a 3D sketch loop of a loft section is not closed"));
        }
    }
    // A rational curve of degree 3 or more is refused by its kind first: its area and how far
    // it lies off a plane have no bound here.
    if loops.iter().any(|l| has_rational(&spans_of(l))) {
        return Err(KernelError::Failed("not supported yet: a rational curve of degree 3 or more in a 3D sketch loop of a loft section".into()));
    }
    let first = spans_of(loops.first().map_or(&[][..], Vec::as_slice));
    let plane = section_frame(&first).ok_or_else(|| invalid("a 3D sketch loop of a loft section encloses no area"))?;
    let mut lps = Vec::with_capacity(loops.len());
    let mut joins = Vec::new();
    let mut pieces = Vec::with_capacity(loops.len());
    for (k, (l, path)) in loops.iter().zip(std::iter::once(outer).chain(holes)).enumerate() {
        let spans = spans_of(l);
        // A hole encloses an area of its own, as the outline does (two lines there and back do
        // not).
        if k > 0 && section_frame(&spans).is_none() {
            return Err(invalid("a hole of a 3D sketch loop of a loft section encloses no area"));
        }
        let off = farthest_off(&spans, &plane, FLAT_LOOP).ok_or_else(|| invalid("a 3D sketch loop of a loft section does not evaluate"))?;
        if off > FLAT_LOOP {
            return Err(invalid(format!(
                "a 3D sketch loop of a loft section is not flat: it lies up to {off:.2e} mm off its plane, and a solid loft takes flat ones"
            )));
        }
        let f = section_in_frame(&spans, &plane).map_err(|e| match e {
            FrameRefusal::Rational => {
                KernelError::Failed("not supported yet: a rational curve of degree 3 or more in a 3D sketch loop of a loft section".into())
            }
            FrameRefusal::Square(i) => {
                invalid(format!("curve {} of a 3D sketch loop of a loft section is shorter than 1e-6 mm", l.get(i).map_or(i, |(_, c)| *c) + 1))
            }
            FrameRefusal::NoArea | FrameRefusal::NotFinite => invalid("a 3D sketch loop of a loft section does not evaluate"),
        })?;
        let mut segs = f.segs;
        if !close_joints(&mut segs, LOOP_JOINT) {
            return Err(invalid("a 3D sketch loop of a loft section has a gap: its curves must run end to end"));
        }
        // Closing the joints can flatten a thin loop onto a line: it must enclose an area still.
        // (Judged in the plane's own coordinates, where the segments are exact.)
        let closed: Vec<crate::PathSeg> = segs.iter().map(|s| crate::PathSeg::of_sketch(&Plane::XY, s)).collect();
        if section_frame(&closed).is_none() {
            let which = if k == 0 { "a 3D sketch loop" } else { "a hole of a 3D sketch loop" };
            return Err(invalid(format!("{which} of a loft section encloses no area once its joints are closed")));
        }
        // A joint closed by moving a short curve's end can leave it no length.
        if let Some(i) = short_segment(&segs) {
            let curve = f.of.get(i).and_then(|g| l.get(*g)).map_or(i, |(_, c)| *c);
            return Err(invalid(format!("curve {} of a 3D sketch loop of a loft section is shorter than 1e-6 mm", curve + 1)));
        }
        let mut of: Vec<usize> =
            f.of.iter()
                .map(|g| l.get(*g).map(|(_, c)| *c))
                .collect::<Option<_>>()
                .ok_or_else(|| invalid("a 3D sketch loop of a loft section lost a curve"))?;
        let mut lp = solidcore_record::Loop2 { segs };
        // The outline counter-clockwise, the holes clockwise, as a sketch profile's.
        if (lp.signed_area() > 0.0) != (k == 0) {
            lp = lp.reversed();
            of.reverse();
        }
        crate::checks::chains(std::slice::from_ref(&lp.segs), "loft")?;
        joins.extend(drawn_runs(&of, path));
        lps.push(lp);
        pieces.push(of);
    }
    let mut lps = lps.into_iter();
    let outer = lps.next().ok_or_else(|| invalid("a loft section has no curves"))?;
    Ok((plane, Region2 { outer, holes: lps.collect() }, joins, pieces))
}

/// For each segment of a closed loop through `path`, `of` giving the path piece (drawn curve)
/// each comes from: whether it runs on from the segment before it (the last, before the first)
/// as one curve. It does when both are parts of one drawn curve that is not a polyline: a
/// spline's spans, an arc's pieces. A polyline's corners stay corners, as a planar section's
/// lines do. A lone segment runs on from nothing.
fn drawn_runs(of: &[usize], path: &crate::PointPath) -> Vec<bool> {
    let n = of.len();
    let curve = |k: usize| path.pieces.get(k).is_some_and(|p| !matches!(p, crate::PointPiece::Polyline(_)));
    (0..n).map(|i| n > 1 && of.get(i).is_some_and(|c| of.get((i + n - 1) % n) == Some(c) && curve(*c))).collect()
}

/// The places `ats` of a closed loop of `n` segments, distinct and each next to the one before,
/// in the loop's order, round its seam when they run across it: `[5, 0, 1]` of six; and whether
/// they are the whole loop (then where a piece across them sets off is the piece's to say, not
/// theirs: [`cad_geom::space_section::span_parts`]' `round`). `None` when they do not make one
/// run.
fn in_loop_order(ats: &[usize], n: usize) -> Option<(Vec<usize>, bool)> {
    let mut sorted = ats.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.len() != ats.len() || sorted.iter().any(|a| *a >= n) {
        return None;
    }
    let m = sorted.len();
    // The run starts after the one gap between neighbours (none: it starts at the first).
    let gaps: Vec<usize> =
        (0..m).filter(|i| sorted.get((i + 1) % m).zip(sorted.get(*i)).is_some_and(|(next, here)| *next != (here + 1) % n)).collect();
    let start = match gaps[..] {
        [] if m == n => 0,
        [g] => (g + 1) % m,
        _ => return None,
    };
    Some(((0..m).filter_map(|i| sorted.get((start + i) % m).copied()).collect(), m == n))
}

/// A planar section of a loft through 3D sketch curves, checked: its frame orthonormal, 1…4096
/// curves running end to end.
fn checked_planar_space_section(plane: &Plane, segs: &[Seg2]) -> Result<()> {
    if !crate::build::frame_ok(plane) {
        return Err(invalid("a loft section's frame is not finite and orthonormal"));
    }
    if segs.is_empty() {
        return Err(invalid("a loft section has no curves"));
    }
    if segs.len() > MAX_SPACE_SECTION_PIECES {
        return Err(too_many_pieces(segs.len()));
    }
    crate::checks::chains(&[segs.to_vec()], "loft")
}

/// Closed sections of a loft through 3D sketch curves (planar ones beside them, #32025), matched
/// as a loft's planar closed sections are ([`closed_runs`]), each in a frame of its own: a planar
/// section's plane, a 3D section's mean plane, where its curves project on their own parameter
/// (`cad_geom::space_section`). The pairing (winding, seam, the vertices the sections share) is
/// decided there, by the one matcher; the loft's curves are the sections' own, each matched
/// piece of a 3D section the part of its exact curve under that piece. In loft order, and
/// whether that is the sections' given last first.
fn closed_space_sections(sections: &[SpaceLoftSection], joins: Option<&[Vec<bool>]>) -> Result<(Vec<crate::loft_rails::Section>, bool)> {
    use cad_geom::space_section::{FrameRefusal, FramedSection, frame_section, span_part};
    // Each section in its frame; a 3D one with its exact spans; and for every piece, numbered
    // section after section, whether it goes on the run of one drawn curve of the piece before
    // (piece 0 of a closed section: of its last piece).
    let mut loops: Vec<(Plane, solidcore_record::Loop2)> = Vec::with_capacity(sections.len());
    let mut framed: Vec<Option<FramedSection>> = Vec::with_capacity(sections.len());
    let mut flat: Vec<bool> = Vec::new();
    for (k, sec) in sections.iter().enumerate() {
        match sec {
            SpaceLoftSection::Planar { plane, segs } => {
                checked_planar_space_section(plane, segs)?;
                flat.extend((0..segs.len()).map(|i| joins.and_then(|j| j.get(k)).and_then(|j| j.get(i)).copied().unwrap_or(false)));
                loops.push((*plane, solidcore_record::Loop2 { segs: segs.clone() }));
                framed.push(None);
            }
            SpaceLoftSection::Space(path) => {
                let pieces = crate::point_path::path_segs_by_piece(path)?;
                if pieces.len() > MAX_SPACE_SECTION_PIECES {
                    return Err(too_many_pieces(pieces.len()));
                }
                let spans: Vec<crate::PathSeg> = pieces.iter().map(|(s, _)| *s).collect();
                // The drawn curve a given span is a piece of.
                let drawn = |i: usize| pieces.get(i).map_or(i, |(_, c)| *c);
                let f = frame_section(&spans).map_err(|e| match e {
                    FrameRefusal::NoArea => invalid(format!("loft section {} is closed and encloses no area", k + 1)),
                    FrameRefusal::NotFinite => invalid(format!("loft section {} has a curve that does not evaluate", k + 1)),
                    FrameRefusal::Rational => KernelError::Failed(format!(
                        "not supported yet: loft section {} has a rational curve of degree 3 or more, closed in a 3D sketch",
                        k + 1
                    )),
                    FrameRefusal::Square(i) => KernelError::Failed(format!(
                        "not supported yet: curve {} of closed loft section {} stands square to the section's mean plane",
                        drawn(i) + 1,
                        k + 1
                    )),
                })?;
                if f.segs.len() > MAX_SPACE_SECTION_PIECES {
                    return Err(too_many_pieces(f.segs.len()));
                }
                // The projected loop is a chain as a planar section's is.
                crate::checks::chains(std::slice::from_ref(&f.segs), "loft")?;
                // With joins, pieces of one drawn 3D sketch curve run on as one curve, round the
                // seam too.
                let n = f.segs.len();
                let curve_of = |i: usize| f.of.get(i).map(|g| drawn(*g));
                flat.extend((0..n).map(|i| joins.is_some() && n > 1 && curve_of(i).is_some() && curve_of(i) == curve_of((i + n - 1) % n)));
                loops.push((f.frame, solidcore_record::Loop2 { segs: f.segs.clone() }));
                framed.push(Some(f));
            }
        }
    }
    // Where each numbered piece is: its section and its place there.
    let starts: Vec<usize> = loops
        .iter()
        .scan(0usize, |n, (_, l)| {
            let at = *n;
            *n += l.segs.len();
            Some(at)
        })
        .collect();
    let locate = |g: usize| -> Option<(usize, usize)> {
        let k = starts.partition_point(|s| *s <= g).checked_sub(1)?;
        Some((k, g.checked_sub(*starts.get(k)?)?))
    };
    let unpaired = || failed("surface loft: the closed sections could not be paired");
    let reversed = crate::build::closed_loft_reversed(&mut loops, true)?;
    // The spans' projections as the matcher gets them.
    for (f, (_, l)) in framed.iter_mut().zip(&loops) {
        if let Some(f) = f {
            f.segs.clone_from(&l.segs);
        }
    }
    let matched = closed_runs(&loops, reversed, &flat, Pins::default(), |numbers, plane, s| {
        let places = numbers.iter().map(|g| locate(*g)).collect::<Option<Vec<_>>>().ok_or_else(unpaired)?;
        let k = match places.first() {
            Some((k, _)) if places.iter().all(|(j, _)| j == k) => *k,
            _ => return Err(unpaired()),
        };
        match framed.get(k).ok_or_else(unpaired)? {
            None => crate::loft_rails::nurbs(&crate::freeform::segment(plane, s)?.0),
            Some(f) => {
                if let [(_, at)] = places[..] {
                    let span = f.spans.get(at).zip(f.segs.get(at)).and_then(|(span, given)| span_part(span, given, s)).ok_or_else(unpaired)?;
                    return crate::loft_rails::path_seg_nurbs(&span);
                }
                // A piece the matcher laid across several spans (a seam turned against the
                // other section's): each span's part of it, joined into one curve.
                let ats: Vec<usize> = places.iter().map(|(_, at)| *at).collect();
                let (order, whole) = in_loop_order(&ats, f.segs.len()).ok_or_else(unpaired)?;
                let sources = order
                    .iter()
                    .map(|at| f.spans.get(*at).copied().zip(f.segs.get(*at).copied()))
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(unpaired)?;
                let parts = cad_geom::space_section::span_parts(&sources, s, whole).ok_or_else(unpaired)?;
                // Parts of one circle or line are that curve, parameterised as it is: a piece
                // across two halves of a circle seamed elsewhere is the arc it covers.
                let parts = cad_geom::space_section::one_curve_runs(&parts);
                if let [part] = parts.as_slice() {
                    return crate::loft_rails::path_seg_nurbs(part);
                }
                let mut pieces: Vec<Vec<[f64; 4]>> = Vec::new();
                for part in &parts {
                    let beziers = cad_geom::space_section::span_beziers(part).ok_or_else(unpaired)?;
                    pieces.extend(beziers.iter().map(|b| b.ctrl().iter().map(|h| [h.x, h.y, h.z, h.w]).collect()));
                }
                let joined = solidcore_ops::sweep::join_loft_piece_parts(&pieces).map_err(|_| unpaired())?;
                let solidcore_ops::sweep::Curve::Nurbs { degree, points, knots } = joined else { return Err(unpaired()) };
                Ok(solidcraft_geom::bspline::CurveN {
                    degree,
                    knots,
                    ctrl: points.iter().map(|q| [q[0] * q[3], q[1] * q[3], q[2] * q[3], q[3]]).collect(),
                })
            }
        }
    })?;
    Ok((matched, reversed))
}

/// The lofted sheet `sheet` with each face turned over where it faces away from the side its
/// first section `first` gives it: each segment's direction crossed with the section plane's
/// normal, that direction counted counter-clockwise about the normal when the section is
/// `closed` (so out of the region it bounds). Each segment is sampled at its middle and
/// solidcore judges the faces through it (`Query::faces_against`). The history is carried
/// through the turn.
///
/// The skin splits a curve with a joint that is not smooth across the sections into several
/// faces, and only the one at the curve's middle is judged (#36364); walls can also leave the
/// section's plane to both sides. Turning just the faces judged would then leave neighbours
/// facing apart. The faces are cut from one skin, which faces one way as built, so there the
/// sheet is turned whole or not at all, as the first sampled wall asks that does not lie in the
/// section's own plane (one that does has no side to compare).
fn faced_at_section(sheet: Body, first: &crate::loft_rails::Section, closed: bool) -> Result<Body> {
    let Some(plane) = first.plane else {
        return Ok(sheet);
    };
    if first.segs.is_empty() {
        return Ok(sheet);
    }
    let backwards = closed && solidcore_record::Loop2 { segs: first.segs.clone() }.signed_area() < 0.0;
    // Each curve the section is lofted through, at the middle of its parameter: a point of the
    // face through it and the way the section runs there.
    let samples: Vec<(Vec3, Vec3)> = first
        .curves
        .iter()
        .filter_map(|c| {
            let (lo, hi) = (*c.knots.get(c.degree)?, *c.knots.get(c.ctrl.len())?);
            let ([x, y, z, w], [dx, dy, dz, dw]) = c.eval(0.5 * (lo + hi))?;
            if !(w.abs() > 1e-300) {
                return None;
            }
            let p = Vec3::new(x / w, y / w, z / w);
            let d = (Vec3::new(dx, dy, dz) - p * dw) * (1.0 / w);
            Some((p, if backwards { d * -1.0 } else { d }))
        })
        .collect();
    let r = sheet.record();
    let accept = 4.0 * r.edges.iter().map(|e| e.tolerance).fold(r.tolerance, f64::max).max(1e-6);
    let query = solidcore_ops::query::Query::new(r);
    let against = query.faces_against(plane.normal(), &samples, accept);
    if against.is_empty() {
        return Ok(sheet);
    }
    let turned = |turn: &dyn Fn(usize) -> bool| {
        let picked: Vec<(usize, bool)> = (0..r.faces.len()).map(|f| (f, turn(f))).collect();
        taken(&sheet, r, &picked).map(|t| record::after(t, &sheet, &[]))
    };
    let judged = turned(&|f| against.contains(&f))?;
    let apart = |b: &Brep| solidcore_ops::record_check::faces_facing_apart(b).is_some();
    if !apart(judged.record()) || apart(r) {
        return Ok(judged);
    }
    let asks = |p: Vec3| {
        let (_, f) = *query.faces_at(p, accept).first()?;
        let n = query.face_normal(f, query.face_uv(f, p, accept)?)?;
        let in_plane = cad_geom::affine::directions_parallel(n.into(), plane.normal().into(), cad_geom::affine::PARALLEL_ANGLE);
        (!in_plane).then(|| against.contains(&f))
    };
    if samples.iter().find_map(|(p, _)| asks(*p)) == Some(true) { turned(&|_| true) } else { Ok(sheet) }
}

/// Closed sections matched as the solid loft matches them ([`crate::build::loft_numbered_loops`]),
/// in loft order, and whether that order is the sections' given last first.
///
/// With `joins`, the sections are matched as runs of one drawn curve
/// ([`crate::build::loft_numbered_runs`]) and each section's curves are its runs, each joined at
/// the speed its pieces meet with and every column on one knot vector (solidcore's `loft_runs`);
/// the matching then takes `connectors` and the points where one or two `rails` meet the sections
/// (#16528). With `ring`, sections all in one plane are taken as given; else two neighbours in one
/// plane are refused.
fn closed_sections(
    sections: &[(Plane, Vec<Seg2>)],
    joins: Option<&[Vec<bool>]>,
    rails: &[Vec<Vec3>],
    connectors: &[Vec<LoftPoint>],
    ring: bool,
) -> Result<(Vec<crate::loft_rails::Section>, bool)> {
    let mut loops: Vec<(Plane, solidcore_record::Loop2)> = sections.iter().map(|(p, c)| (*p, solidcore_record::Loop2 { segs: c.clone() })).collect();
    let reversed = crate::build::closed_loft_reversed(&mut loops, ring)?;
    let Some(joins) = joins else {
        if !connectors.is_empty() {
            return Err(invalid("a loft's connectors need its sections' runs of one curve"));
        }
        let numbered = loops.iter().map(|(p, _)| *p).zip(crate::numbered::number_loops(loops.iter().map(|(_, l)| l))).collect::<Vec<_>>();
        let plain = crate::build::loft_numbered_loops(&numbered, reversed)?
            .iter()
            .map(|(plane, l)| crate::loft_rails::Section::of(plane, &l.lp.segs, (0..l.lp.segs.len()).map(|i| l.numbers(i).to_vec()).collect()))
            .collect::<Result<Vec<_>>>()?;
        return Ok((plain, reversed));
    };
    let flat = flat_joins(sections, joins);
    let guides = crate::build::rail_guides(&loops, rails);
    let runs = closed_runs(&loops, reversed, &flat, Pins { connectors, guides: &guides }, |_, plane, s| {
        crate::loft_rails::nurbs(&crate::freeform::segment(plane, s)?.0)
    })?;
    Ok((runs, reversed))
}

/// Closed sections `loops`, each in its plane, matched as runs of one drawn curve
/// ([`crate::build::loft_numbered_runs`]; `flat` says, piece after piece numbered section after
/// section, which come from the drawn curve of the piece before, piece 0 of a section of its
/// last), turned by `pins`, and each section's curves its runs, each joined at the speed its
/// pieces meet with and every column on one knot vector (solidcore's `loft_runs`). `curve`
/// makes each matched piece's exact curve from the numbers of the given pieces it comes from,
/// its section's plane and the piece there. In loft order, the given last first when `reversed`.
fn closed_runs(
    loops: &[(Plane, solidcore_record::Loop2)],
    reversed: bool,
    flat: &[bool],
    pins: Pins,
    curve: impl Fn(&[usize], &Plane, &Seg2) -> Result<solidcraft_geom::bspline::CurveN<4>>,
) -> Result<Vec<crate::loft_rails::Section>> {
    let numbered = loops.iter().map(|(p, _)| *p).zip(crate::numbered::number_loops(loops.iter().map(|(_, l)| l))).collect::<Vec<_>>();
    let matched = crate::build::loft_numbered_runs(&numbered, reversed, false, Some(flat), pins)?;
    let given = matched
        .iter()
        .map(|(plane, l, j)| {
            let pieces =
                l.lp.segs
                    .iter()
                    .enumerate()
                    .map(|(i, s)| Ok(crate::loft_rails::loft_curve(&curve(l.numbers(i), plane, s)?)))
                    .collect::<Result<Vec<_>>>()?;
            Ok(solidcore_ops::sweep::LoftRunSection { pieces, joins: j.clone() })
        })
        .collect::<Result<Vec<_>>>()?;
    let runs = solidcore_ops::sweep::loft_runs(&given, true, true, true).map_err(|e| failed(format!("surface loft: the sections' curves: {e}")))?;
    let out = matched
        .into_iter()
        .zip(runs)
        .map(|((plane, l, _), runs)| {
            let numbers = runs
                .iter()
                .map(|r| r.pieces.iter().flat_map(|i| l.numbers(*i).iter().copied()).collect::<BTreeSet<usize>>().into_iter().collect())
                .collect();
            let pieces = runs.iter().map(|r| r.pieces.len()).collect();
            let curves = runs.into_iter().map(|r| crate::loft_rails::curve_n(r.curve)).collect();
            crate::loft_rails::Section { plane: Some(plane), curves, numbers, segs: l.lp.segs, pieces }
        })
        .collect();
    Ok(out)
}

/// One join flag per segment, in the numbering's order: section after section as given.
fn flat_joins(sections: &[(Plane, Vec<Seg2>)], joins: &[Vec<bool>]) -> Vec<bool> {
    sections
        .iter()
        .enumerate()
        .flat_map(|(k, (_, c))| (0..c.len()).map(move |i| joins.get(k).and_then(|j| j.get(i)).copied().unwrap_or(false)))
        .collect()
}

/// The connectors a loft through `sections` (closed or open, in the order given) shows
/// ([`crate::loft_shown`]). `ring`: it is a surface loft with both ends g0, which takes closed
/// sections in one plane (#33031) where it has no `rails` and no end angle; they are refused here as
/// the loft itself refuses them.
pub fn loft_shown(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    shape: &LoftShape,
    ring: bool,
) -> Result<Vec<LoftShown>> {
    if !sheet_sections_closed(sections)? {
        return open_shown(sections, joins, &shape.connectors, shape.steady_halves);
    }
    let mut loops: Vec<(Plane, solidcore_record::Loop2)> = sections.iter().map(|(p, c)| (*p, solidcore_record::Loop2 { segs: c.clone() })).collect();
    let reversed = crate::build::closed_loft_reversed(&mut loops, ring && loft_shape::makes_ring(rails, shape))?;
    let numbered = loops.iter().map(|(p, _)| *p).zip(crate::numbered::number_loops(loops.iter().map(|(_, l)| l))).collect::<Vec<_>>();
    let flat = flat_joins(sections, joins);
    let guides = crate::build::rail_guides(&loops, rails);
    let pins = Pins { connectors: &shape.connectors, guides: &guides };
    Ok(crate::build::loft_numbered_runs_shown(&numbered, reversed, false, Some(&flat), pins)?.1)
}

/// Open sections as runs, each turned to run the way the one before it does: with `joins` (which
/// pieces of each section come from the drawn curve of the piece before them), each section cut
/// into runs of one curve where they do not and at corners; without, every piece a run of its
/// own. Sections with fewer runs have their longest cut in half until the counts match
/// (solidcore's `loft_runs`, [`loft_runs`]). Each section's curves are its runs, each standing for
/// the segments it covers. With `connectors` (#16528), each connector's point is a joint between
/// runs on every section, as solidcore matches them ([`open_given_matched`]), `steady` as
/// [`LoftShape::steady_halves`].
fn open_sections(
    sections: &[(Plane, Vec<Seg2>)],
    joins: Option<&[Vec<bool>]>,
    connectors: &[Vec<LoftPoint>],
    steady: bool,
) -> Result<Vec<crate::loft_rails::Section>> {
    let (given, runs) = open_runs(sections, joins, connectors, steady)?;
    Ok(given
        .into_iter()
        .zip(runs)
        .map(|((plane, segs, _), runs)| {
            let numbers = runs.iter().map(|r| r.pieces.iter().filter_map(|i| segs.get(*i).map(|(_, k)| *k)).collect()).collect();
            let pieces = runs.iter().map(|r| r.pieces.len()).collect();
            let curves = runs.into_iter().map(|r| crate::loft_rails::curve_n(r.curve)).collect();
            crate::loft_rails::Section { plane: Some(plane), curves, numbers, segs: segs.into_iter().map(|(s, _)| s).collect(), pieces }
        })
        .collect())
}

/// An open section as its loft pairs it: its plane, its pieces in the order the loft runs them
/// (each with the number of the segment it is, section after section as given), and which pieces
/// go on the drawn curve of the piece before them.
type OpenGiven = (Plane, Vec<(Seg2, usize)>, Vec<bool>);

/// The open sections' pieces and their runs ([`open_sections`]).
#[allow(clippy::type_complexity)]
fn open_runs(
    sections: &[(Plane, Vec<Seg2>)],
    joins: Option<&[Vec<bool>]>,
    connectors: &[Vec<LoftPoint>],
    steady: bool,
) -> Result<(Vec<OpenGiven>, Vec<Vec<solidcore_ops::sweep::LoftRun>>)> {
    // Without connectors, the sections as open lofts have always been paired (existing designs
    // keep their walls); with them, as solidcore matches them.
    let given = if connectors.is_empty() { open_given(sections, joins, steady) } else { open_given_matched(sections, joins, connectors, steady)? };
    let pieces: Vec<(Vec<solidcraft_geom::bspline::CurveN<4>>, Vec<bool>)> = given
        .iter()
        .map(|(plane, segs, joined)| {
            let curves = segs.iter().map(|(s, _)| crate::loft_rails::nurbs(&crate::freeform::segment(plane, s)?.0)).collect::<Result<_>>()?;
            Ok((curves, joined.clone()))
        })
        .collect::<Result<_>>()?;
    let runs = loft_runs(&pieces, joins.is_some(), !steady)?;
    Ok((given, runs))
}

/// The ends of an open section's pieces in space: where it starts and where it ends.
fn open_ends(plane: &Plane, c: &[(Seg2, usize)]) -> Option<(Vec3, Vec3)> {
    c.first().zip(c.last()).map(|(f, l)| (plane.to_world(f.0.start()), plane.to_world(l.0.end())))
}

/// Whether an open section running from `s` to `e` runs against the one before it, from `ps` to
/// `pe`: its ends are nearer the other way round.
fn runs_against(before: Option<(Vec3, Vec3)>, now: Option<(Vec3, Vec3)>) -> bool {
    matches!((before, now), (Some((ps, pe)), Some((s, e))) if s.dist(ps) + e.dist(pe) > s.dist(pe) + e.dist(ps))
}

/// [`open_runs`]' pieces without connectors, `steady` as [`LoftShape::steady_halves`].
fn open_given(sections: &[(Plane, Vec<Seg2>)], joins: Option<&[Vec<bool>]>, steady: bool) -> Vec<OpenGiven> {
    let mut given: Vec<OpenGiven> = Vec::with_capacity(sections.len());
    let mut prev: Option<(Vec3, Vec3)> = None;
    let mut offset = 0;
    let most = sections.iter().map(|(_, c)| c.len()).max().unwrap_or(0);
    // Where no piece joins another, every piece is a run: a section with fewer is halved here, as
    // its segments (an arc into two arcs of half its turn), the last longest first, before it is
    // turned round, so lofts of separately drawn curves pair as they always did.
    let pieces_are_runs = !joins.is_some_and(|j| j.iter().flatten().any(|b| *b));
    for (k, (plane, chain)) in sections.iter().enumerate() {
        // Each piece with the segment it is.
        let mut segs: Vec<(Seg2, usize)> = chain.iter().enumerate().map(|(i, s)| (*s, offset + i)).collect();
        offset += chain.len();
        if pieces_are_runs {
            while segs.len() < most {
                let Some(i) = solidcore_ops::sweep::longest_loft_piece(segs.iter().map(|(s, _)| s.length()), !steady) else { break };
                let Some(&(s, n)) = segs.get(i) else { break };
                let (a, c) = s.split_half();
                segs.splice(i..=i, [(a, n), (c, n)]);
            }
        }
        let mut joined: Vec<bool> =
            (0..segs.len()).map(|i| i > 0 && joins.and_then(|j| j.get(k)).and_then(|j| j.get(i)).copied().unwrap_or(false)).collect();
        if runs_against(prev, open_ends(plane, &segs)) {
            segs = segs.iter().rev().map(|(s, k)| (s.reversed(), *k)).collect();
            joined = reversed_joins(&joined);
        }
        prev = open_ends(plane, &segs);
        given.push((*plane, segs, joined));
    }
    given
}

/// Open sections as solidcore matches them with `connectors` (#16528,
/// `solidcore_ops::sweep::match_open_loft_sections`): each turned to run the way the one before it
/// does, cut at the connectors, and given as many runs in every strip between them (the
/// connectors and the sections' ends bound the strips; runs break where `joins` says and at
/// corners). Refusals are sentences naming the connectors and sections.
fn open_matched(
    sections: &[(Plane, Vec<Seg2>)],
    joins: Option<&[Vec<bool>]>,
    connectors: &[Vec<LoftPoint>],
    steady: bool,
) -> Result<solidcore_ops::sweep::LoftMatch> {
    let given: Vec<solidcore_ops::sweep::LoftSection> =
        sections.iter().map(|(plane, chain)| solidcore_ops::sweep::LoftSection { plane: *plane, segs: chain.clone() }).collect();
    // Which pieces go on the drawn curve of the piece before them; an open chain's first piece
    // follows none.
    let flags: Vec<Vec<bool>> = sections
        .iter()
        .enumerate()
        .map(|(k, (_, chain))| {
            (0..chain.len()).map(|i| i > 0 && joins.and_then(|j| j.get(k)).and_then(|j| j.get(i)).copied().unwrap_or(false)).collect()
        })
        .collect();
    let (points, _) = Pins { connectors, guides: &[] }.ops(false);
    let matched = solidcore_ops::sweep::match_open_loft_sections(&given, &flags, &points, crate::build::MAX_SEGS, !steady).map_err(|e| match e {
        solidcore_ops::Error::Argument => {
            invalid("these loft sections cannot be matched (no pieces, a point that is not finite, or plane axes that are not a frame)")
        }
        e => failed(format!("loft sections could not be paired: {e}")),
    })?;
    match matched {
        solidcore_ops::sweep::LoftMatched::Matched(m) => Ok(m),
        solidcore_ops::sweep::LoftMatched::Refused(r) => Err(loft_shape::refusal(&r, sections.len(), false)),
        solidcore_ops::sweep::LoftMatched::TooLarge => Err(loft_shape::refuse_resplit()),
    }
}

/// [`open_runs`]' pieces with `connectors`: the sections as solidcore matches them
/// ([`open_matched`]), each matched piece with the number of the segment it is part of
/// (section after section as given) and whether it goes on the drawn curve of the piece before
/// it, as solidcore says for that section. The sections may have different numbers of pieces;
/// their runs, strip by strip, are as many.
fn open_given_matched(
    sections: &[(Plane, Vec<Seg2>)],
    joins: Option<&[Vec<bool>]>,
    connectors: &[Vec<LoftPoint>],
    steady: bool,
) -> Result<Vec<OpenGiven>> {
    let matched = open_matched(sections, joins, connectors, steady)?;
    let mut offset = 0;
    let mut out = Vec::with_capacity(sections.len());
    for ((plane, chain), m) in sections.iter().zip(matched.sections) {
        let segs: Vec<(Seg2, usize)> = m.segs.iter().zip(&m.from).map(|(seg, from)| (*seg, offset + from.first().copied().unwrap_or(0))).collect();
        let joined: Vec<bool> = (0..segs.len()).map(|i| i > 0 && m.joins.get(i).copied().unwrap_or(false)).collect();
        offset += chain.len();
        out.push((*plane, segs, joined));
    }
    Ok(out)
}

/// The connectors an open loft shows ([`crate::loft_shown`]), as solidcore's matching shows them
/// (built or not with connectors, the loft's pairing is the same): every connector given, and
/// each joint between runs the loft pairs by itself. The sections' starts and ends pair as
/// always and are left out.
fn open_shown(sections: &[(Plane, Vec<Seg2>)], joins: &[Vec<bool>], connectors: &[Vec<LoftPoint>], steady: bool) -> Result<Vec<LoftShown>> {
    let joins = Some(joins).filter(|j| !j.is_empty());
    let matched = open_matched(sections, joins, connectors, steady)?;
    let ends = matched.shown.iter().map(|c| c.vertex).max().unwrap_or(0);
    let shown = matched.shown.into_iter().filter(|c| c.connector.is_some() || (c.vertex != 0 && c.vertex != ends)).collect();
    Ok(loft_shape::shown(shown, false))
}

/// Which pieces join the one before them, `joined` (of an open section's pieces), once the
/// section runs the other way round.
fn reversed_joins(joined: &[bool]) -> Vec<bool> {
    let n = joined.len();
    (0..n).map(|i| i > 0 && joined.get(n - i).copied().unwrap_or(false)).collect()
}

/// Open sections' pieces (exact curves, in order, each with whether it comes from the drawn curve
/// of the piece before it) as solidcore's runs ([`solidcore_ops::sweep::loft_runs`]).
///
/// `tangent` (the new rules) also makes the tangent joints between runs tangent across the
/// sections where their proportions differ. `by_rounding` as solidcore's.
fn loft_runs(
    sections: &[(Vec<solidcraft_geom::bspline::CurveN<4>>, Vec<bool>)],
    tangent: bool,
    by_rounding: bool,
) -> Result<Vec<Vec<solidcore_ops::sweep::LoftRun>>> {
    let given: Vec<solidcore_ops::sweep::LoftRunSection> = sections
        .iter()
        .map(|(curves, joins)| solidcore_ops::sweep::LoftRunSection {
            pieces: curves.iter().map(crate::loft_rails::loft_curve).collect(),
            joins: joins.clone(),
        })
        .collect();
    solidcore_ops::sweep::loft_runs(&given, false, tangent, by_rounding).map_err(|e| failed(format!("surface loft: the sections' curves: {e}")))
}

/// The most pieces one section of [`lofted_sheet_space`] takes.
pub(crate) const MAX_SPACE_SECTION_PIECES: usize = 4096;

/// The size refusal of a section of `n` pieces, past [`MAX_SPACE_SECTION_PIECES`]: a size the
/// exact loft does not take, which a caller may build another way.
pub(crate) fn too_many_pieces(n: usize) -> KernelError {
    KernelError::TooLarge(format!("a loft section takes at most {MAX_SPACE_SECTION_PIECES} pieces, this one has {n}"))
}

/// Open planar or 3D sketch sections converted to exact homogeneous NURBS curves, each turned so
/// it runs the way the one before it does, as runs ([`open_sections`]): with `joins`, a planar
/// section's pieces joined where `joins` says they come from one sketch curve, a 3D section's
/// within each 3D sketch curve of its path; without, every piece a run of its own. The caller
/// has sent closed ones to [`closed_space_sections`]. `steady` as [`LoftShape::steady_halves`].
fn open_space_sections(sections: &[SpaceLoftSection], joins: Option<&[Vec<bool>]>, steady: bool) -> Result<Vec<crate::loft_rails::Section>> {
    struct Raw {
        plane: Option<Plane>,
        items: Vec<(solidcraft_geom::bspline::CurveN<4>, Option<Seg2>, usize)>,
        joined: Vec<bool>,
    }
    let mut raw: Vec<Raw> = Vec::with_capacity(sections.len());
    let mut offset = 0usize;
    for (k, sec) in sections.iter().enumerate() {
        match sec {
            SpaceLoftSection::Planar { plane, segs } => {
                checked_planar_space_section(plane, segs)?;
                let mut items = Vec::with_capacity(segs.len());
                for (i, s) in segs.iter().enumerate() {
                    let c = crate::loft_rails::nurbs(&crate::freeform::segment(plane, s)?.0)?;
                    items.push((c, Some(*s), offset + i));
                }
                let joined =
                    (0..segs.len()).map(|i| i > 0 && joins.and_then(|j| j.get(k)).and_then(|j| j.get(i)).copied().unwrap_or(false)).collect();
                offset += segs.len();
                raw.push(Raw { plane: Some(*plane), items, joined });
            }
            SpaceLoftSection::Space(path) => {
                let segs = crate::point_path::path_segs_by_piece(path)?;
                if segs.len() > MAX_SPACE_SECTION_PIECES {
                    return Err(too_many_pieces(segs.len()));
                }
                if segs.is_empty() {
                    return Err(invalid("a loft section has no curves"));
                }
                let mut items = Vec::with_capacity(segs.len());
                for (i, (s, _)) in segs.iter().enumerate() {
                    let c = crate::loft_rails::path_seg_nurbs(s)?;
                    items.push((c, None, offset + i));
                }
                // A 3D sketch curve's spans are one drawn curve.
                let joined =
                    (0..segs.len()).map(|i| joins.is_some() && i > 0 && segs.get(i - 1).zip(segs.get(i)).is_some_and(|(a, b)| a.1 == b.1)).collect();
                offset += segs.len();
                raw.push(Raw { plane: None, items, joined });
            }
        }
    }
    // Where no piece joins another, every piece is a run: halved here as [`open_sections`] does.
    if !raw.iter().any(|s| s.joined.contains(&true)) {
        let most = raw.iter().map(|s| s.items.len()).max().unwrap_or(0);
        for sec in &mut raw {
            // Each piece's length, measured once and kept beside it as the pieces are halved: the
            // longest found again at each halving without measuring every piece again.
            let mut lengths: Vec<f64> =
                if sec.items.len() < most { sec.items.iter().map(|it| crate::loft_rails::curve_length(&it.0)).collect() } else { Vec::new() };
            while sec.items.len() < most {
                let Some(i) = solidcore_ops::sweep::longest_loft_piece(lengths.iter().copied(), !steady) else {
                    break;
                };
                let Some((c, seg_opt, k)) = sec.items.get(i).cloned() else { break };
                let pair = match (sec.plane, seg_opt) {
                    (Some(plane), Some(s)) => {
                        let (a, b) = s.split_half();
                        let ca = crate::loft_rails::nurbs(&crate::freeform::segment(&plane, &a)?.0)?;
                        let cb = crate::loft_rails::nurbs(&crate::freeform::segment(&plane, &b)?.0)?;
                        [(ca, Some(a), k), (cb, Some(b), k)]
                    }
                    _ => {
                        let (ca, cb) = crate::loft_rails::split_curve_half(&c)?;
                        [(ca, None, k), (cb, None, k)]
                    }
                };
                let halves = pair.each_ref().map(|it| crate::loft_rails::curve_length(&it.0));
                sec.items.splice(i..=i, pair);
                lengths.splice(i..=i, halves);
            }
            if !lengths.is_empty() {
                sec.joined = vec![false; sec.items.len()];
            }
        }
    }
    let mut prev: Option<(Vec3, Vec3)> = None;
    for sec in &mut raw {
        let ends = |items: &[(solidcraft_geom::bspline::CurveN<4>, Option<Seg2>, usize)]| {
            let (s, _) = crate::loft_rails::curve_ends(&items.first()?.0)?;
            let (_, e) = crate::loft_rails::curve_ends(&items.last()?.0)?;
            Some((s, e))
        };
        if let (Some((ps, pe)), Some((s, e))) = (prev, ends(&sec.items))
            && s.dist(ps) + e.dist(pe) > s.dist(pe) + e.dist(ps)
        {
            sec.items = std::mem::take(&mut sec.items)
                .into_iter()
                .rev()
                .map(|(c, seg_opt, k)| Ok((crate::loft_rails::reverse_curve(&c)?, seg_opt.map(|s| s.reversed()), k)))
                .collect::<Result<_>>()?;
            sec.joined = reversed_joins(&sec.joined);
        }
        prev = ends(&sec.items);
    }
    let pieces: Vec<(Vec<solidcraft_geom::bspline::CurveN<4>>, Vec<bool>)> =
        raw.iter().map(|sec| (sec.items.iter().map(|(c, _, _)| c.clone()).collect(), sec.joined.clone())).collect();
    let runs = loft_runs(&pieces, joins.is_some(), !steady)?;
    Ok(raw
        .into_iter()
        .zip(runs)
        .map(|(sec, runs)| {
            let segs: Vec<Seg2> = if sec.plane.is_some() && sec.items.iter().all(|(_, s, _)| s.is_some()) {
                sec.items.iter().filter_map(|(_, s, _)| *s).collect()
            } else {
                Vec::new()
            };
            let numbers = runs.iter().map(|r| r.pieces.iter().filter_map(|i| sec.items.get(*i).map(|(_, _, k)| *k)).collect()).collect();
            let pieces = runs.iter().map(|r| r.pieces.len()).collect();
            let curves = runs.into_iter().map(|r| crate::loft_rails::curve_n(r.curve)).collect();
            crate::loft_rails::Section { plane: sec.plane, curves, numbers, segs, pieces }
        })
        .collect())
}

/// The spans a section of a loft through 3D sketch curves runs through, end to end, and for each
/// whether it goes on the drawn curve of the span before it: a planar section's segments carried
/// onto its plane (joined where `joins` says), a 3D section's spans joined within each drawn 3D
/// sketch curve of its path.
pub(crate) fn space_section_spans(k: usize, sec: &SpaceLoftSection, joins: &[Vec<bool>]) -> Result<(Vec<crate::PathSeg>, Vec<bool>)> {
    match sec {
        SpaceLoftSection::Planar { plane, segs } => {
            checked_planar_space_section(plane, segs)?;
            let joined = (0..segs.len()).map(|i| i > 0 && joins.get(k).and_then(|j| j.get(i)).copied().unwrap_or(false)).collect();
            Ok((segs.iter().map(|s| crate::PathSeg::of_sketch(plane, s)).collect(), joined))
        }
        SpaceLoftSection::Space(path) => {
            let segs = crate::point_path::path_segs_by_piece(path)?;
            if segs.len() > MAX_SPACE_SECTION_PIECES {
                return Err(too_many_pieces(segs.len()));
            }
            if segs.is_empty() {
                return Err(invalid("a loft section has no curves"));
            }
            let joined = (0..segs.len()).map(|i| i > 0 && segs.get(i - 1).zip(segs.get(i)).is_some_and(|(a, b)| a.1 == b.1)).collect();
            let mut spans: Vec<crate::PathSeg> = segs.into_iter().map(|(s, _)| s).collect();
            close_gaps(&mut spans);
            Ok((spans, joined))
        }
    }
}

/// Put `spans`, which meet within [`solidcraft_kernel_api::PATH_JOIN`], end to end, as SMLib's
/// wires need them: a span after a gap moves to start where the one before ends, or that one to
/// end where it starts, whichever keeps every point within that distance. A gap neither closes (between two
/// arcs of nearly a full turn) stays, and the loft fails on it.
fn close_gaps(spans: &mut [crate::PathSeg]) {
    let most = solidcraft_kernel_api::PATH_JOIN;
    for i in 1..spans.len() {
        let Some([before, after]) = spans.get_mut(i - 1..=i) else { continue };
        let (end, start) = (before.end(), after.start());
        if end.dist(start) <= SPAN_GAP {
            continue;
        }
        if let Some(moved) = after.starting_at(end, most) {
            *after = moved;
        } else if let Some(moved) = before.reversed().starting_at(start, most) {
            *before = moved.reversed();
        }
    }
}

/// [`close_gaps`] of a run that closes: its last span and its first meet as any two do.
pub(crate) fn close_round(spans: &mut [crate::PathSeg]) {
    let most = solidcraft_kernel_api::PATH_JOIN;
    let (Some(first), Some(last)) = (spans.first().copied(), spans.last().copied()) else { return };
    if last.end().dist(first.start()) <= SPAN_GAP {
        return;
    }
    if let Some(moved) = first.starting_at(last.end(), most) {
        if let Some(first) = spans.first_mut() {
            *first = moved;
        }
    } else if let Some(moved) = last.reversed().starting_at(first.start(), most)
        && let Some(last) = spans.last_mut()
    {
        *last = moved.reversed();
    }
}

/// How far apart (mm) two spans' ends may be and count as one point: rounding of what an arc's
/// end is worked out to.
const SPAN_GAP: f64 = 1e-9;

/// The point at `fraction` (0 to 1) of a 3D sketch curve held as `path` (its drawn direction),
/// as a loft connector's point on it is placed: each span of the curve takes the same part of
/// the fraction, at its own parameter (solidcore's `space_loft_curve_point`). `None` for a curve
/// with no spans or a fraction that is not a number.
///
/// # Errors
/// A path whose pieces do not read.
pub fn space_loft_curve_point(path: &crate::PointPath, fraction: f64) -> Result<Option<Vec3>> {
    let spans: Vec<crate::PathSeg> = crate::point_path::path_segs_by_piece(path)?.into_iter().map(|(s, _)| s).collect();
    Ok(solidcore_ops::sweep::space_loft_curve_point(&spans, fraction).map(Vec3::from))
}

/// How far from a section of total length `length` (mm) a loft connector's point may lie and
/// still be on it: a millionth of the length, as on planar sections, and at least as far as a
/// curve may be moved to meet the one before it ([`close_gaps`]).
fn space_connector_gap(length: f64) -> f64 {
    (1e-6 * length).max(solidcraft_kernel_api::PATH_JOIN)
}

/// Open 3D sections and the connectors on them as solidcore's match takes them.
struct SpaceMatchInput {
    given: Vec<solidcore_ops::sweep::LoftSpaceSection>,
    /// Which spans of each section go on the drawn curve of the one before.
    flags: Vec<Vec<bool>>,
    /// Each connector's point on each section.
    points: Vec<Vec<solidcore_ops::sweep::LoftSectionPoint>>,
}

/// [`space_connected_match`]'s sections and connectors as solidcore takes them, and its refusals
/// of them.
fn space_match_input(sections: &[SpaceLoftSection], joins: &[Vec<bool>], connectors: &[Vec<SpaceLoftPoint>]) -> Result<SpaceMatchInput> {
    if sections.len() < 2 || sections.len() > 50 {
        return Err(invalid("a loft needs 2…50 sections"));
    }
    if sections.iter().any(space_loft_section_closed) {
        return Err(KernelError::Failed("not supported yet: connectors on a closed section in a loft through 3D sketch curves".into()));
    }
    let mut given: Vec<solidcore_ops::sweep::LoftSpaceSection> = Vec::with_capacity(sections.len());
    let mut flags: Vec<Vec<bool>> = Vec::with_capacity(sections.len());
    for (k, sec) in sections.iter().enumerate() {
        let (spans, joined) = space_section_spans(k, sec, joins)?;
        given.push(solidcore_ops::sweep::LoftSpaceSection { spans });
        flags.push(joined);
    }
    // Each connector's point on each section: the piece it is on and that piece's parameter. A
    // section can cross itself there, so the piece is the one the point names (#36244).
    let places = space_span_places(sections, &given)?;
    let mut points: Vec<Vec<solidcore_ops::sweep::LoftSectionPoint>> = Vec::with_capacity(connectors.len());
    for (c, at) in connectors.iter().enumerate() {
        if at.len() != sections.len() {
            return Err(invalid(format!(
                "loft connector {} has {} points: it needs one on each of the {} sections, in order",
                c + 1,
                at.len(),
                sections.len()
            )));
        }
        let mut these = Vec::with_capacity(at.len());
        for (s, (p, (sec, places))) in at.iter().zip(given.iter().zip(&places)).enumerate() {
            let off = || invalid(format!("loft connector {}'s point is not on section {}", c + 1, s + 1));
            let length: f64 = sec.spans.iter().filter_map(crate::PathSeg::length).sum();
            let near = space_connector_gap(length);
            // The place the point says it is at, where that is the point; else the nearest one.
            if let Some(point) = space_span_point(places, &sec.spans, p.piece, p.fraction)
                && let Some(span) = sec.spans.get(point.piece)
                && let Some(there) = solidcore_ops::sweep::space_loft_curve_point(std::slice::from_ref(span), point.fraction)
                && Vec3::from(there).dist(p.at) <= near
            {
                these.push(point);
                continue;
            }
            let found = solidcore_ops::sweep::space_loft_section_point(sec, p.at.into()).map_err(|_| off())?;
            match found {
                Some((point, gap)) if gap <= near => these.push(point),
                _ => return Err(off()),
            }
        }
        points.push(these);
    }
    Ok(SpaceMatchInput { given, flags, points })
}

/// The open sections of a loft through 3D sketch curves as solidcore's 3D section matcher takes
/// them, and its match with `connectors` (each a point in space on every section, in order):
/// what [`loft_sheet_space_connected`] lofts and [`loft_space_shown`] shows.
///
/// # Errors
/// As [`loft_sheet_space_connected`].
fn space_connected_match(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SpaceLoftPoint>],
    steady: bool,
) -> Result<(Vec<solidcore_ops::sweep::LoftSpaceSection>, solidcore_ops::sweep::LoftSpaceMatch)> {
    let SpaceMatchInput { given, flags, points } = space_match_input(sections, joins, connectors)?;
    let matched = match solidcore_ops::sweep::match_open_space_loft_sections(&given, &flags, &points, crate::build::MAX_SEGS, !steady) {
        Ok(solidcore_ops::sweep::LoftSpaceMatched::Matched(m)) => m,
        Ok(solidcore_ops::sweep::LoftSpaceMatched::Refused(r)) => return Err(loft_shape::refusal(&r, sections.len(), false)),
        Ok(solidcore_ops::sweep::LoftSpaceMatched::TooLarge) => return Err(loft_shape::refuse_resplit()),
        Err(solidcore_ops::Error::Argument) => {
            return Err(invalid("these loft sections cannot be matched (a section with no curves, or a curve that does not evaluate)"));
        }
        Err(e) => return Err(failed(format!("loft sections could not be paired: {e}"))),
    };
    Ok((given, matched))
}

/// Where a span of a section lies on the section as drawn.
#[derive(Clone, Copy)]
struct SpanPlace {
    /// The piece it is part of.
    piece: usize,
    /// Its place among that piece's spans, and how many those are.
    at: usize,
    of: usize,
    /// The line it is drawn as, where its start was moved to meet the curve before it.
    drawn: Option<[Vec3; 2]>,
}

/// The fraction of a line as long as `to` at the point that is as far from its end as the point at
/// `fraction` of the line `from` is from its own: a line whose start was moved keeps its end. An
/// end, to within the rounding of a point found again, stays that end. With the lines exchanged
/// this is its own inverse.
fn fraction_on([a, b]: [Vec3; 2], [c, d]: [Vec3; 2], fraction: f64) -> f64 {
    const ROUNDING: f64 = 1e-9;
    let (from, to) = (a.dist(b), c.dist(d));
    if fraction <= ROUNDING || fraction >= 1.0 - ROUNDING || !(to > 0.0) { fraction } else { (1.0 - (1.0 - fraction) * (from / to)).clamp(0.0, 1.0) }
}

/// A span as a line's two ends.
fn line_ends(span: &crate::PathSeg) -> Option<[Vec3; 2]> {
    match span {
        crate::PathSeg::Line { a, b } => Some([*a, *b]),
        _ => None,
    }
}

/// Each span of each section (`given`, `sections` as solidcore takes them): its [`SpanPlace`].
fn space_span_places(sections: &[SpaceLoftSection], given: &[solidcore_ops::sweep::LoftSpaceSection]) -> Result<Vec<Vec<SpanPlace>>> {
    sections
        .iter()
        .zip(given)
        .map(|(sec, spans)| {
            let path = match sec {
                SpaceLoftSection::Planar { .. } => None,
                SpaceLoftSection::Space(path) => Some(path),
            };
            let pieces: Vec<usize> = match path {
                None => (0..spans.spans.len()).collect(),
                Some(path) => crate::point_path::path_segs_by_piece(path)?.into_iter().map(|(_, k)| k).collect(),
            };
            let mut out = Vec::with_capacity(pieces.len());
            for run in pieces.chunk_by(|a, b| a == b) {
                let Some(&piece) = run.first() else { continue };
                // The piece alone, so with nothing before it to meet.
                let alone = match path.and_then(|p| p.pieces.get(piece)) {
                    Some(p) => crate::point_path::path_segs(&crate::PointPath { pieces: vec![p.clone()] })?,
                    None => Vec::new(),
                };
                let first = spans.spans.get(out.len()).and_then(line_ends);
                let drawn = alone.first().filter(|_| alone.len() == run.len()).and_then(line_ends).filter(|d| first.is_some_and(|f| f != *d));
                out.extend((0..run.len()).map(|at| SpanPlace { piece, at, of: run.len(), drawn: drawn.filter(|_| at == 0) }));
            }
            Ok(out)
        })
        .collect()
}

/// The point at the fraction `fraction` of piece `piece` of a section whose `spans` have the
/// `places` of [`space_span_places`], as solidcore takes it: the piece's spans take equal shares
/// of its fraction. `None` for a piece the section does not have.
fn space_span_point(places: &[SpanPlace], spans: &[crate::PathSeg], piece: usize, fraction: f64) -> Option<solidcore_ops::sweep::LoftSectionPoint> {
    let first = places.iter().position(|p| p.piece == piece)?;
    let count = places.get(first)?.of;
    let along = fraction.clamp(0.0, 1.0) * count as f64;
    let i = (along.floor() as usize).min(count.saturating_sub(1));
    let fraction = (along - i as f64).clamp(0.0, 1.0);
    let moved = places.get(first + i)?.drawn.zip(spans.get(first + i).and_then(line_ends));
    let fraction = moved.map_or(fraction, |(drawn, now)| fraction_on(drawn, now, fraction));
    Some(solidcore_ops::sweep::LoftSectionPoint { piece: first + i, fraction })
}

/// solidcore's `points`, one on every section, in space and as pieces of the sections' paths as
/// they are drawn.
fn space_loft_points(
    points: &[solidcore_ops::sweep::LoftSectionPoint],
    given: &[solidcore_ops::sweep::LoftSpaceSection],
    places: &[Vec<SpanPlace>],
) -> Result<Vec<SpaceLoftPoint>> {
    points
        .iter()
        .zip(given.iter().zip(places))
        .map(|(p, (sec, places))| {
            let no_piece = || failed("a shown loft connector lies on no piece of its section");
            let span = sec.spans.get(p.piece).ok_or_else(no_piece)?;
            let place = places.get(p.piece).copied().ok_or_else(no_piece)?;
            let at = solidcore_ops::sweep::space_loft_curve_point(std::slice::from_ref(span), p.fraction)
                .map(Vec3::from)
                .ok_or_else(|| failed("a shown loft connector's point does not evaluate"))?;
            let fraction = place.drawn.zip(line_ends(span)).map_or(p.fraction, |(drawn, now)| fraction_on(now, drawn, p.fraction));
            Ok(SpaceLoftPoint { at, piece: place.piece, fraction: (place.at as f64 + fraction) / place.of as f64 })
        })
        .collect()
}

/// The connectors a surface loft through open 3D sketch sections shows (#34055), as the loft
/// with `connectors` (one point on every section in order) pairs its sections: each
/// given one (its place in `connectors`) and each pair of vertices between the sections' ends the
/// match finds by itself (`None`), with its point on every section in loft order: in space, and as
/// the piece of the section's path (of a planar section, the segment) and the fraction of it. The
/// sections' starts and ends pair as always and are left out, as [`open_shown`] leaves them out.
/// `steady` as [`LoftShape::steady_halves`].
///
/// # Errors
/// As [`loft_sheet_space_connected`] for sections and connectors it refuses.
pub fn loft_space_shown(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SpaceLoftPoint>],
    steady: bool,
) -> Result<Vec<(Option<usize>, Vec<SpaceLoftPoint>)>> {
    let (given, matched) = space_connected_match(sections, joins, connectors, steady)?;
    let places = space_span_places(sections, &given)?;
    let ends = matched.shown.iter().map(|c| c.vertex).max().unwrap_or(0);
    matched
        .shown
        .iter()
        .filter(|c| c.connector.is_some() || (c.vertex != 0 && c.vertex != ends))
        .map(|c| Ok((c.connector, space_loft_points(&c.points, &given, &places)?)))
        .collect()
}

/// The points the loft [`loft_space_shown`] shows pairs with the one at the fraction `fraction` of
/// piece `piece` of section `section`: one on every section, as [`loft_space_shown`] gives them
/// (solidcore's `space_loft_paired_points`). `None` where there is no such point.
///
/// # Errors
/// As [`loft_space_shown`].
pub fn loft_space_paired(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SpaceLoftPoint>],
    (section, piece, fraction): (usize, usize, f64),
    steady: bool,
) -> Result<Option<Vec<SpaceLoftPoint>>> {
    let SpaceMatchInput { given, flags, points } = space_match_input(sections, joins, connectors)?;
    let places = space_span_places(sections, &given)?;
    let found = places.get(section).zip(given.get(section)).and_then(|(places, sec)| space_span_point(places, &sec.spans, piece, fraction));
    let Some(at) = found else { return Ok(None) };
    solidcore_ops::sweep::space_loft_paired_points(&given, &flags, &points, section, at, crate::build::MAX_SEGS, !steady)
        .map_err(|e| crate::body::ops_failure("loft pairing", e))?
        .map(|pair| {
            let mut points = space_loft_points(&pair, &given, &places)?;
            // The point asked for is named as it was asked.
            if let Some(own) = points.get_mut(section) {
                own.fraction = fraction.clamp(0.0, 1.0);
            }
            Ok(points)
        })
        .transpose()
}

/// [`loft_sheet_space_with_rails_joined`] without rails, with `connectors` (#34055): each a point
/// on every section, in order, pairing those points as connectors pair the points of
/// planar sketch sections. The open sections are matched by solidcore's 3D section matcher
/// (`solidcore_ops::sweep::match_open_space_loft_sections`): each turned to run the way the one
/// before it does, cut at its connector points, and given as many runs in every strip between
/// them; the walls run through the sections' own curves, exactly. `faced` as in
/// [`loft_sheet_space_with_rails`] and its legacy sides, `homogeneous_spacing` as
/// [`LoftShape::homogeneous_spacing`], `steady` as [`LoftShape::steady_halves`].
///
/// # Errors
/// As [`loft_sheet_space_with_rails_joined`]; invalid input for a connector point off its section
/// (further than [`space_connector_gap`] away) or with not one point a section; the connector refusals of planar
/// sections (crossing, meeting on one section only) as sentences; not supported yet
/// ([`KernelError::Failed`]) for closed sections.
pub fn loft_sheet_space_connected(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SpaceLoftPoint>],
    faced: bool,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    let (given, matched) = space_connected_match(sections, joins, connectors, steady)?;
    // The matched pieces as exact curves, each numbered by the given piece it is part of
    // (section after section), and joined to the piece before as solidcore says.
    let mut offset = 0usize;
    let mut pieces: Vec<(Vec<solidcraft_geom::bspline::CurveN<4>>, Vec<bool>)> = Vec::with_capacity(sections.len());
    let mut numbered: Vec<Vec<usize>> = Vec::with_capacity(sections.len());
    for (m, g) in matched.sections.iter().zip(&given) {
        let curves = m.spans.iter().map(crate::loft_rails::path_seg_nurbs).collect::<Result<Vec<_>>>()?;
        let joined = (0..curves.len()).map(|i| i > 0 && m.joins.get(i).copied().unwrap_or(false)).collect();
        numbered.push(m.from.iter().map(|f| offset + f.first().copied().unwrap_or(0)).collect());
        offset += g.spans.len();
        pieces.push((curves, joined));
    }
    let runs = loft_runs(&pieces, true, !steady)?;
    let mut lofted_sections: Vec<crate::loft_rails::Section> = numbered
        .iter()
        .zip(runs)
        .map(|(numbers, runs)| {
            let numbers = runs.iter().map(|r| r.pieces.iter().filter_map(|i| numbers.get(*i).copied()).collect()).collect();
            let pieces = runs.iter().map(|r| r.pieces.len()).collect();
            let curves = runs.into_iter().map(|r| crate::loft_rails::curve_n(r.curve)).collect();
            crate::loft_rails::Section { plane: None, curves, numbers, segs: Vec::new(), pieces }
        })
        .collect();
    let lofted = crate::loft_rails::railed(&lofted_sections, false, false, &[], crate::RailFit::default(), homogeneous_spacing)?;
    let curves: usize = lofted.iter().map(Vec::len).sum();
    if curves > solidcore_ops::sweep::MAX_CURVES {
        return Err(KernelError::TooLarge(format!(
            "a surface loft takes at most {} curves in all its sections and stations, this one has {curves}",
            solidcore_ops::sweep::MAX_CURVES
        )));
    }
    let (r, sources) = imp::lofted(&lofted, [Default::default(); 2], false, homogeneous_spacing)?;
    // A first section on a plane says which side the walls face, as without connectors
    // ([`faced_at_section`]): the match keeps the way it runs.
    if let (Some(first), Some(SpaceLoftSection::Planar { plane, segs })) = (lofted_sections.first_mut(), sections.first()) {
        first.plane = Some(*plane);
        first.segs.clone_from(segs);
    }
    named_sheet(r, sources, &lofted_sections, false, faced)
}

/// SMLib's side of this module.
mod imp {
    use cad_geom::det::DetMath;
    use cad_geom::path_corner::{CornerSide, PathCorner, SectionReach};
    use solidcraft_smlib::sweeps::{Affine, Curve, Ends, SweepFrame};
    use solidcraft_smlib::{Brep as SmBrep, CheckLevel};

    use super::*;

    fn sm(what: &'static str) -> impl Fn(solidcraft_smlib::Error) -> KernelError {
        move |e| crate::smlib_error(format!("SMLib {what}"), e)
    }

    pub(super) fn refuse(what: &str) -> KernelError {
        crate::smlib_sweeps::refuse(what)
    }

    /// A result SMLib's own check accepts, as its record.
    fn checked(r: &SmBrep, what: &'static str) -> Result<Brep> {
        let check = r.check(CheckLevel::All).map_err(sm(what))?;
        if !check.is_valid() {
            return Err(failed(format!("SMLib {what}: SMLib's check refuses the result: {check}")));
        }
        r.to_native().map_err(|e| failed(format!("SMLib {what}: {e}")))
    }

    /// The unproved faces ([`Body::unchecked_faces`]) of `r`'s record, whose order is `order`: none
    /// where the operation ran certified on an operand whose unproved faces, `given`, are none.
    fn unproved(r: &SmBrep, order: &solidcraft_smlib::history::Order, given: &[usize], what: &'static str) -> Result<Vec<usize>> {
        if given.is_empty() && crate::rigor::rigor() != crate::rigor::Rigor::Fast {
            return Ok(Vec::new());
        }
        r.unchecked_faces(order).map_err(sm(what))
    }

    /// [`checked`] for a body a stitch produced: its gaps are held to the sums of the zones they
    /// span, each proven to reach no topology it does not bound (`Brep::check_stitched`). A result
    /// whose check refuses only curve faults `input` (the body sewn, the operands joined) already
    /// fails is taken ([`crate::validation::carried_curve_faults_of_stitch`], per curve over `h`,
    /// the record-level history `stitched_with` proves before this runs): the sewn curves are the
    /// operands' own, so the stitch carried those faults over rather than making them. Anything
    /// else the check refuses is the stitch's own.
    fn checked_stitched(input: &SmBrep, sewn: &SmBrep, what: &'static str, h: Option<&crate::history::History>) -> Result<Brep> {
        let check = sewn.check_stitched(CheckLevel::All).map_err(sm(what))?;
        if !check.is_valid() && !only_carried(input, sewn, &check, what, h)? {
            return Err(failed(format!("SMLib {what}: SMLib's check refuses the result: {check}")));
        }
        sewn.to_native().map_err(|e| failed(format!("SMLib {what}: {e}")))
    }

    /// Whether `check`, which fails `sewn`, fails it only for curve faults `input` already has
    /// ([`checked_stitched`]).
    fn only_carried(
        input: &SmBrep,
        sewn: &SmBrep,
        check: &solidcraft_smlib::CheckReport,
        what: &'static str,
        h: Option<&crate::history::History>,
    ) -> Result<bool> {
        match (input.to_native(), h) {
            (Ok(input), Some(h)) => crate::validation::carried_curve_faults_of_stitch(
                &sewn.to_native().map_err(|e| failed(format!("SMLib {what}: {e}")))?,
                Some(h),
                &[&input],
                &check.to_string(),
            )
            // a cancelled local check is a cancellation, not a refusal
            .map_err(sm(what)),
            // the input's record or the stitch's history could not be proven: nothing says
            // the faults were carried in
            _ => Ok(false),
        }
    }

    /// The record `r` sewn by SMLib at `tol` for [`super::stitch_as_read`], its check run here:
    /// a result it passes is kept as checked ([`kept_as_checked`]), and one it fails for more
    /// than curve faults `r` already has comes with that check. `unchecked`: the faces of `r` that
    /// are unproved, as in [`stitched_with`].
    pub(super) fn stitched_as_read(
        r: &Brep,
        unchecked: &[usize],
        tol: f64,
        sew: Sew,
    ) -> Result<(Body, Option<History>, Option<solidcraft_smlib::CheckReport>)> {
        let (mut passed, mut fails) = (None, None);
        let (body, h) = stitched_with(r, unchecked, tol, sew, None, |input, sewn, h| {
            let check = sewn.check_stitched(CheckLevel::All).map_err(sm("stitch"))?;
            if check.is_valid() {
                passed = Some(check);
            } else if !only_carried(input, sewn, &check, "stitch", h)? {
                fails = Some(check);
            }
            Ok(())
        })?;
        Ok((kept_as_checked(body, passed), h, fails))
    }

    /// The record `r` sewn by SMLib at `tol`, its check (`Brep::check_stitched`, on the result as
    /// the stitch made it) run here: a result it passes is kept as checked
    /// ([`kept_as_checked`]); one it refuses is left to the evaluation's check of the body the
    /// stitch keeps at the feature's end, with the stitch's operands
    /// ([`crate::validation::check_kept`], the carried-fault verdict): the second value says it
    /// passed.
    pub(super) fn stitched_deferred(c: &Canonical, tol: f64, sew: Sew, rank: Option<&[usize]>) -> Result<(Body, Option<History>, bool)> {
        let mut passed = None;
        let (body, h) = stitched_with(&c.brep, &c.unchecked, tol, sew, rank, |_, made, _| {
            let check = made.check_stitched(CheckLevel::All).map_err(sm("stitch"))?;
            passed = check.is_valid().then_some(check);
            Ok(())
        })?;
        let valid = passed.is_some();
        Ok((kept_as_checked(body, passed), h, valid))
    }

    /// The record `r` sewn by SMLib at `tol` (`smlib_stitch`), with its history over `[r]` (faces
    /// and edges by their index in `r`); none where SMLib's import of `r` does not number it as
    /// `r` does. A result its check passes as the stitch made it is kept as checked
    /// ([`kept_as_checked`]). `unchecked`: the faces of `r` that are unproved, as in [`stitched_with`].
    pub(super) fn stitched(r: &Brep, unchecked: &[usize], tol: f64, sew: Sew, rank: Option<&[usize]>) -> Result<(Body, Option<History>)> {
        let mut passed = None;
        let (body, h) = stitched_with(r, unchecked, tol, sew, rank, |input, sewn, h| {
            let check = sewn.check_stitched(CheckLevel::All).map_err(sm("stitch"))?;
            if check.is_valid() {
                passed = Some(check);
                return Ok(());
            }
            checked_stitched(input, sewn, "stitch", h).map(|_| ())
        })?;
        Ok((kept_as_checked(body, passed), h))
    }

    /// `body`, a stitch's result, marked as passed by the stitch's own check of it (`check`, at
    /// the stitch's scope, on the body as the stitch made it: [`crate::validation::Known::stitch_passed`]),
    /// so the check of the body kept at a feature's end ([`crate::validation::check_kept`]) takes
    /// the stitch's verdict rather than checking the exported record again: that record's gaps
    /// are held to the body's own tolerance, not to the zones the stitch sewed within, and the
    /// export rewrites what it exports (a sheet kinked a hair, #32959, then fails `Bad Gap` there
    /// though the stitch passed it). The mark is not the record's own check: a later operation that
    /// asks it (a blend taking its input as checked) still checks the record.
    fn kept_as_checked(body: Body, check: Option<solidcraft_smlib::CheckReport>) -> Body {
        if check.is_some() {
            crate::validation::know(&body, |k| k.stitch_passed = true);
        }
        body
    }

    /// [`stitched`], the result not checked.
    pub(super) fn stitched_unchecked(c: &Canonical, tol: f64) -> Result<(Body, Option<History>)> {
        stitched_with(&c.brep, &c.unchecked, tol, Sew::Construction, None, |_, _, _| Ok(()))
    }

    /// [`stitched`] for Surface Offset's faces, not checked when the evaluation's validation mode
    /// is off (`crate::validation`). Under the other modes the stitch is checked here, as before.
    pub(super) fn stitched_offsets(c: &Canonical, tol: f64) -> Result<(Body, Option<History>)> {
        if crate::validation::skipped() { stitched_unchecked(c, tol) } else { stitched(&c.brep, &c.unchecked, tol, Sew::Construction, None) }
    }

    /// [`stitched`], taking a result whose check fails no more tests outside `exempt` than the
    /// input's does, running post-stitch bad-gap repair within `repair_gap` if stitching
    /// introduced new bad gaps. The body's tolerance is left as SMLib's stitch gives it (not
    /// raised over the sewn edges), as Repair Part keeps the part's own.
    pub(super) fn stitched_no_worse(
        c: &Canonical,
        tol: f64,
        repair_gap: f64,
        exempt: &[u32],
    ) -> Result<(Body, Option<History>, Option<crate::GapRepair>)> {
        let mut checks = None;
        let (body, h) = stitched_with(&c.brep, &c.unchecked, tol, Sew::Uncovered, None, |before, after, _| {
            let before_check = before.check(CheckLevel::All).map_err(sm("stitch"))?;
            let before_failure = crate::validation::check_failure_of(&before_check);
            let was = crate::tolerance_heal::non_exempt_failures(before_failure.as_ref(), exempt);
            let after_check = after.check(CheckLevel::All).map_err(sm("stitch"))?;
            let after_failure = crate::validation::check_failure_of(&after_check);
            let now = crate::tolerance_heal::non_exempt_failures(after_failure.as_ref(), exempt);
            checks = Some((was, now, after_check, after_failure));
            Ok(())
        })?;
        let (was, now, after_check, after_failure) = checks.ok_or_else(|| failed("SMLib stitch: check did not run"))?;
        if now > was {
            let mut repair_err = None;
            match crate::tolerance_heal::repair_bad_gaps_exempt(&body, repair_gap, after_failure.as_ref(), exempt) {
                Ok(crate::tolerance_heal::GapRepairOutcome::Healed(repaired, gap_report, face_source)) => {
                    if crate::tolerance_heal::non_exempt_failures(gap_report.check.as_ref(), exempt) <= was {
                        let h = h.and_then(|h| remap_history_for_gap_repair(h, body.record(), repaired.record(), &face_source));
                        return Ok((*repaired, h, Some(gap_report)));
                    }
                }
                Ok(crate::tolerance_heal::GapRepairOutcome::Unchanged { .. }) => {}
                Err(e @ KernelError::Heal(crate::HealFailure::Stopped)) => return Err(e),
                Err(e @ KernelError::Internal(_)) => return Err(e),
                Err(e) => repair_err = Some(e),
            }
            let extra = repair_err.map(|e| format!("; post-stitch gap repair failed: {e}")).unwrap_or_default();
            return Err(failed(format!(
                "SMLib stitch: SMLib's check finds the sewn part worse ({now} failed tests, {was} before): {after_check}{extra}"
            )));
        }
        Ok((body, h, None))
    }

    /// Remap a sewn body's `History` across post-stitch bad-gap repair using `face_source` and
    /// matching loop edge slots; returns `None` if any edge cannot be mapped unambiguously.
    pub(super) fn remap_history_for_gap_repair(h: History, before: &Brep, after: &Brep, face_source: &[usize]) -> Option<History> {
        let faces = face_source.iter().map(|&src| h.faces.get(src).cloned()).collect::<Option<Vec<_>>>()?;
        let mut edge_source: Vec<Option<usize>> = vec![None; after.edges.len()];
        for (new_fi, &old_fi) in face_source.iter().enumerate() {
            let (af, bf) = (after.faces.get(new_fi)?, before.faces.get(old_fi)?);
            if af.loops.len() != bf.loops.len() {
                return None;
            }
            for (al, bl) in af.loops.iter().zip(&bf.loops) {
                match (al, bl) {
                    (b::Loop::Edges { edges: ae }, b::Loop::Edges { edges: be }) if ae.len() == be.len() => {
                        for (au, bu) in ae.iter().zip(be) {
                            let (ne, oe) = (au.edge as usize, bu.edge as usize);
                            let slot = edge_source.get_mut(ne)?;
                            match *slot {
                                Some(prev) if prev != oe => return None,
                                _ => *slot = Some(oe),
                            }
                        }
                    }
                    (b::Loop::Vertex { .. }, b::Loop::Vertex { .. }) => {}
                    _ => return None,
                }
            }
        }
        let edges = edge_source
            .into_iter()
            .enumerate()
            .map(|(ne, oe)| {
                let orig = h.edges.get(oe?)?;
                Some(EdgeProv { faces: crate::history::faces_of(after.edges.get(ne)?), origins: orig.origins.clone() })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(History { operands: h.operands, faces, edges })
    }

    /// The record `r` sewn at `tol`, the result taken when `accept` (given SMLib's input and
    /// result, and the record-level history over `r`) does; sewn as `sew` says. The faces
    /// `unchecked` of `r` are taken with their stated bounds, and stay unproved in the result. With
    /// a `rank` of each face of `r`, the result's faces are numbered by it ([`ranked`]).
    fn stitched_with(
        r: &Brep,
        unchecked: &[usize],
        tol: f64,
        sew: Sew,
        rank: Option<&[usize]>,
        mut accept: impl FnMut(&SmBrep, &SmBrep, Option<&crate::history::History>) -> Result<()>,
    ) -> Result<(Body, Option<History>)> {
        // Import can rotate a loop's start, reverse a support's orientation, or
        // choose a different canonical traversal without changing its topology.
        // Use the same verified record/native correspondence as booleans.
        let (brep, order) = crate::native::smlib_record_ordered_unchecked(r, unchecked)?;
        let tagged = brep.tagged(0).map_err(sm("stitch"))?;
        let (sewn, _closed) = match sew {
            Sew::Construction => tagged.stitch(tol),
            Sew::Uncovered => tagged.stitch_uncovered(tol),
            Sew::Sheets => tagged.stitch_sheets(tol),
            Sew::StraightOn => tagged.stitch_sheets_straight_on(tol),
            Sew::Requested => tagged.stitch_at_requested_tolerance(tol),
            Sew::RequestedSheets => tagged.stitch_sheets_at_requested_tolerance(tol),
            Sew::Imported => tagged.stitch_imported(tol),
        }
        .map_err(sm("stitch"))?;
        // The record-level history the carried-fault verdict judges per curve is proven before the
        // result is accepted, so the check of the result sees the same history the body keeps. The
        // export that proves it rewrites what it exports (a sheet kinked a hair, #32959: its
        // edge's ends then fall outside the face's domain by more than the check allows), so the
        // check takes the stitch's result as the stitch made it, a copy taken before the export.
        let made = sewn.try_clone().map_err(sm("stitch"))?;
        let (record, kept) = sewn.to_native_ordered().map_err(|e| failed(format!("SMLib stitch: {e}")))?;
        let unchecked = unproved(&sewn, &kept, unchecked, "stitch")?;
        let h = order.and_then(|order| sewn.history().ok().and_then(|raw| raw.history(&[order], &kept).ok()));
        accept(&brep, &made, h.as_ref())?;
        let (record, unchecked, h) = match (rank, h) {
            (Some(rank), Some(h)) => {
                let (record, unchecked, h) = ranked(record, &unchecked, h, rank)?;
                (record, unchecked, Some(h))
            }
            (_, h) => (record, unchecked, h),
        };
        Ok((Body::from_smlib_record_unchecked(record, unchecked)?, h))
    }

    /// The sewn `record` in canonical order again after its shells' faces, then the infinite
    /// region's shells, are put in the order of the ranks of the faces they came from (`rank`,
    /// over the record `h` is a history over; faces of one rank as they were), with its unproved
    /// faces and its history numbered the same way.
    fn ranked(mut record: Brep, unchecked: &[usize], h: History, rank: &[usize]) -> Result<(Brep, Vec<usize>, History)> {
        let of_face: Vec<usize> = h
            .faces
            .iter()
            .map(|f| {
                let ranks = f.origins.iter().filter_map(|o| match o {
                    FaceOrigin::Face { face, .. } => rank.get(*face).copied(),
                    _ => None,
                });
                ranks.min().unwrap_or(usize::MAX)
            })
            .collect();
        let face_rank = |face: u32| of_face.get(face as usize).copied().unwrap_or(usize::MAX);
        for shell in &mut record.shells {
            if let b::Shell::Faces { faces, .. } = shell {
                faces.sort_by_key(|f| face_rank(f.face));
            }
        }
        let of_shell: Vec<usize> = record
            .shells
            .iter()
            .map(|s| match s {
                b::Shell::Faces { faces, .. } => faces.first().map_or(usize::MAX, |f| face_rank(f.face)),
                _ => usize::MAX,
            })
            .collect();
        if let Some(infinite) = record.regions.first_mut() {
            infinite.shells.sort_by_key(|s| of_shell.get(*s as usize).copied().unwrap_or(usize::MAX));
        }
        let part = record.canonical().map_err(|e| failed(format!("the sewn faces in order: {e}")))?;
        let lost = || failed("the sewn faces in order: a face or an edge without its history");
        let faces: Vec<usize> = part.faces.iter().map(|f| *f as usize).collect();
        let edges = part
            .edges
            .iter()
            .zip(&part.brep.edges)
            .map(|(old, e)| Some(EdgeProv { faces: crate::history::faces_of(e), origins: h.edges.get(*old as usize)?.origins.clone() }))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(lost)?;
        let kept = faces.iter().map(|f| h.faces.get(*f).cloned()).collect::<Option<Vec<_>>>().ok_or_else(lost)?;
        let unchecked = unchecked_among(&faces, unchecked);
        Ok((part.brep, unchecked, History { operands: h.operands, faces: kept, edges }))
    }

    pub(super) fn thicken(body: &Body, thickness: f64, symmetric: bool, every_wall: bool) -> Result<Body> {
        crate::offset_backend::thicken_walls(body, thickness, symmetric, every_wall)
    }

    /// SMLib's refusal of a face's offset by `d`, in the feature's words where the kernel says why
    /// (#32051): a distance past the face's radius of curvature on that side, where the offset
    /// folds over itself, or equal to it, where it collapses to a line. Each names the limit the
    /// kernel found. Anything else stays SMLib's own error.
    fn offset_refused(d: f64, e: solidcraft_smlib::Error) -> KernelError {
        use solidcore_ops::{Error as Ops, OffsetRefusal as Why};
        use solidcraft_smlib::Error as Sm;
        let mm = crate::blend::trimmed_mm;
        let words = match &e {
            Sm::WallFolds { largest: Some(largest), .. } if largest.is_finite() && *largest > 0.0 => Some(format!(
                "offset: the distance {} mm is more than the face's smallest radius of curvature on that side, so the offset would fold over itself; \
                 keep the distance below {} mm in magnitude on that side",
                mm(d.abs()),
                mm(*largest)
            )),
            Sm::WallFolds { .. } => Some(format!(
                "offset: the distance {} mm is more than the face curves on that side, so the offset would fold over itself; use a smaller distance",
                mm(d.abs())
            )),
            Sm::Refused(Ops::OffsetRefused { why: Why::Collapses { radius, .. }, .. })
            | Sm::RefusedWithDiagnostic { refusal: Ops::OffsetRefused { why: Why::Collapses { radius, .. }, .. }, .. } => Some(format!(
                "offset: the distance reaches the face's radius of curvature on that side, where the offset collapses to a line; \
                 keep the distance below {} mm in magnitude on that side",
                mm(*radius)
            )),
            // A face that collapses whole (a cylinder offset to its axis or past it, a sphere to
            // its centre) leaves no face to build; the kernel says only that the body is empty.
            Sm::Empty => Some(format!(
                "offset: the distance {} mm leaves no surface: it reaches or passes the radius of curvature of the picked face on that side, \
                 where the offset collapses; use a smaller distance",
                mm(d.abs())
            )),
            _ => None,
        };
        match words {
            Some(words) => crate::failure::translated(e, |_| KernelError::Invalid(words)),
            None => sm("offset")(e),
        }
    }

    /// The face `f` of `body` alone, offset by `d` along its normal (`smlib_offset_sheet`), checked
    /// unless the evaluation's validation mode is off (`crate::validation`); with the result's
    /// unproved faces. A face the body holds unproved goes in so: read as proved, its sampled bound
    /// is refused (#38550).
    pub(super) fn offset_face(body: &Body, f: usize, d: f64) -> Result<(Brep, Vec<usize>)> {
        let one = Parts::of_body(body, body.record(), &[(f, false)])?.canonical()?;
        let sheet = SmBrep::from_record_unchecked(&one.brep, true, &one.unchecked).map_err(sm("offset"))?;
        let moved = sheet.offset_sheet(d).map_err(|e| offset_refused(d, e))?;
        if !crate::validation::skipped() {
            let check = moved.check(CheckLevel::All).map_err(sm("offset"))?;
            if !check.is_valid() {
                return Err(failed(format!("SMLib offset: SMLib's check refuses the result: {check}")));
            }
        }
        let (record, order) = moved.to_native_ordered().map_err(|e| failed(format!("SMLib offset: {e}")))?;
        let unchecked = unproved(&moved, &order, &one.unchecked, "offset")?;
        Ok((record, unchecked))
    }

    /// What [`offset_sheet_joined`] made of a component of the picked faces.
    pub(super) enum Joined {
        /// The joined sheet's record, with its unproved faces and each face's history (`None`
        /// where SMLib's history cannot be read).
        Made(Brep, Vec<usize>, Option<Vec<FaceProv>>),
        /// Faces that meet only smoothly, which the caller offsets face by face.
        Smooth,
        /// Faces the joined offset cannot be made of (the construction could not close it,
        /// would leave a face out, or cannot take the faces as they are: [`not_joined`] and the
        /// faces facing different ways): the caller moves them apart, saying so with this note
        /// (its `faces` the caller's to fill).
        Apart(OffsetKeptApart),
    }

    /// The faces `picked` of `body` offset by `d` as one sheet (`SmBrep::offset_sheet_joined`), when
    /// their faces turn sharply across an edge they share: the result's record, with each face's
    /// history (the offset of the picked face it came from). [`Joined::Smooth`] for faces that
    /// meet only smoothly, [`Joined::Apart`] for faces the construction cannot take as they are
    /// (facing different ways across a shared edge, an edge three of them share, a closed set
    /// beside an open sheet), could not join, would leave a face out of or leave nothing of
    /// ([`not_joined`]): the face-by-face offset builds those (tangency-labs/solidcraft#32959).
    /// A stop or cancel passes through; any other error is the caller's to keep apart too.
    /// Checked unless the evaluation's validation mode is off (`crate::validation`).
    pub(super) fn offset_sheet_joined(body: &Body, picked: &[usize], d: f64) -> Result<Joined> {
        let one = Parts::of_body(body, body.record(), &picked.iter().map(|f| (*f, false)).collect::<Vec<_>>())?.canonical()?;
        let (sheet, order) = crate::native::smlib_record_ordered_unchecked(&one.brep, &one.unchecked)?;
        let turns = match sheet.turns_sharply(d) {
            Ok(turns) => turns,
            Err(e) => return not_joined(e, order.as_ref(), &one, picked),
        };
        if !turns {
            return Ok(Joined::Smooth);
        }
        let picked_face = |canonical: usize| one.faces.get(canonical).and_then(|part| picked.get(*part).copied());
        // neighbours facing different ways: a thicken refuses them; moved apart, each face's
        // offset is on its own side, as the face-by-face offset makes it
        // (the note names their edge, not a face: which of the two is turned is the user's to say)
        if let Some([a, b]) = solidcore_ops::record_check::faces_facing_apart(&one.brep) {
            let shared = one.brep.edges.iter().position(|e| match e.uses.as_slice() {
                [x, y] => (x.face.min(y.face), x.face.max(y.face)) == (a, b),
                _ => false,
            });
            return Ok(Joined::Apart(OffsetKeptApart {
                faces: Vec::new(),
                defect: OffsetKeptApart::FACING_APART.to_owned(),
                stage: None,
                cause: None,
                unextended: None,
                face: None,
                edge: shared.and_then(|c| one.edges.get(c).copied()),
            }));
        }
        let tagged = sheet.tagged(0).map_err(sm("offset"))?;
        let moved = match tagged.offset_sheet_joined(d) {
            Ok(moved) => moved,
            Err(e) => return not_joined(e, order.as_ref(), &one, picked),
        };
        if !crate::validation::skipped() {
            let check = moved.check(CheckLevel::All).map_err(sm("offset"))?;
            if !check.is_valid() {
                return Err(failed(format!("SMLib offset: SMLib's check refuses the result: {check}")));
            }
        }
        let (record, kept) = moved.to_native_ordered().map_err(|e| failed(format!("SMLib offset: {e}")))?;
        let unchecked = unproved(&moved, &kept, &one.unchecked, "offset")?;
        let faces = order.and_then(|order| moved.history().ok().and_then(|raw| raw.history(&[order], &kept).ok())).and_then(|h| {
            h.faces
                .iter()
                .map(|f| match f.origins.as_slice() {
                    [FaceOrigin::Face { face, .. }] => {
                        Some(FaceProv { origins: vec![FaceOrigin::Offset { operand: 0, face: picked_face(*face)? }], change: Change::Generated })
                    }
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()
        });
        Ok(Joined::Made(record, unchecked, faces))
    }

    /// An index into SMLib's numbering `list` as the canonical record's: the same where SMLib
    /// keeps no order.
    fn canonical_index(list: Option<&Vec<usize>>, i: usize) -> Option<usize> {
        match list {
            Some(list) if !list.is_empty() => list.get(i).copied(),
            _ => Some(i),
        }
    }

    /// The body's face of SMLib's face `i` of the record `one` of the faces `picked` (numbered
    /// `order`).
    fn body_face(order: Option<&solidcraft_smlib::history::Order>, one: &Canonical, picked: &[usize], i: usize) -> Option<usize> {
        canonical_index(order.map(|o| &o.faces), i).and_then(|c| one.faces.get(c)).and_then(|part| picked.get(*part)).copied()
    }

    /// The body's edge of SMLib's edge `i` of the record `one` (numbered `order`).
    fn body_edge(order: Option<&solidcraft_smlib::history::Order>, one: &Canonical, i: usize) -> Option<usize> {
        canonical_index(order.map(|o| &o.edges), i).and_then(|c| one.edges.get(c)).copied()
    }

    /// SMLib's refusal `e` of a joined sheet offset when it is the construction's own finding:
    /// `SheetNotJoined` (it could not close the joined offset), `SheetFaceVanishes` (a face it
    /// leaves nothing of, which moved on its own is all there), or the faces as they are not
    /// joinable (`SheetNonManifold`, `SheetClosedBesideOpen`, `SheetOffsetEmpty`): what it found
    /// and where, in the body's numbering, as the note the caller gives with the faces moved
    /// apart.
    fn kept_apart(
        e: &solidcraft_smlib::Error,
        order: Option<&solidcraft_smlib::history::Order>,
        one: &Canonical,
        picked: &[usize],
    ) -> Option<OffsetKeptApart> {
        use solidcore_ops::{Error as Ops, OffsetRefusal as Why};
        use solidcraft_smlib::Error as Sm;
        let (Sm::Refused(refusal) | Sm::RefusedWithDiagnostic { refusal, .. }) = e else {
            return None;
        };
        match refusal {
            Ops::OffsetRefused { face, why: Why::SheetNotJoined { defect, stage, cause, edge, unextended, unextended_operation } } => {
                Some(OffsetKeptApart {
                    faces: Vec::new(),
                    defect: (*defect).to_owned(),
                    stage: Some((*stage).to_owned()),
                    cause: cause.map(|kind| kind.name().to_owned()),
                    // the failed extension's kind, and the operation it came from where named
                    unextended: unextended.map(|kind| match unextended_operation {
                        Some(operation) => format!("{} in {operation}", kind.name()),
                        None => kind.name().to_owned(),
                    }),
                    face: face.and_then(|f| body_face(order, one, picked, f)),
                    edge: edge.and_then(|x| body_edge(order, one, x)),
                })
            }
            // a face the joined offset leaves nothing of (trimmed away by its neighbours', or
            // turned inside out): moved on its own it is all there, as 0.65.0 builds it, so the
            // faces move apart and the note names it
            Ops::OffsetRefused { face, why: Why::SheetFaceVanishes { .. } } => Some(OffsetKeptApart {
                faces: Vec::new(),
                defect: OffsetKeptApart::FACE_VANISHES.to_owned(),
                stage: None,
                cause: None,
                unextended: None,
                face: face.and_then(|f| body_face(order, one, picked, f)),
                edge: None,
            }),
            // the joined offset's own refusals of the faces as they are: moved on its own each
            // face is offset as the face-by-face offset (0.66.0) offsets it (#32959)
            Ops::OffsetRefused { why: Why::SheetNonManifold { edge }, .. } => Some(OffsetKeptApart {
                faces: Vec::new(),
                defect: OffsetKeptApart::EDGE_OF_THREE.to_owned(),
                stage: None,
                cause: None,
                unextended: None,
                face: None,
                edge: edge.and_then(|x| body_edge(order, one, x)),
            }),
            Ops::OffsetRefused { face, why: Why::SheetClosedBesideOpen } => Some(OffsetKeptApart {
                faces: Vec::new(),
                defect: OffsetKeptApart::CLOSED_BESIDE_OPEN.to_owned(),
                stage: None,
                cause: None,
                unextended: None,
                face: face.and_then(|f| body_face(order, one, picked, f)),
                edge: None,
            }),
            Ops::OffsetRefused { why: Why::SheetOffsetEmpty { .. }, .. } => Some(OffsetKeptApart {
                faces: Vec::new(),
                defect: OffsetKeptApart::NOTHING_LEFT.to_owned(),
                stage: None,
                cause: None,
                unextended: None,
                face: None,
                edge: None,
            }),
            _ => None,
        }
    }

    /// What becomes of the faces `picked` (as the record `one` holds them, in SMLib's numbering
    /// `order`) when SMLib's joined sheet offset stops on `e`: a stop or cancel passes through
    /// ([`crate::smlib_stopped`]); the construction's own findings move the faces apart with
    /// their note ([`kept_apart`]); anything else moves them apart too, its words in the note
    /// ([`OffsetKeptApart::JOIN_FAILED`]). A face whose own offset cannot be made (one that
    /// folds) is then refused by the face-by-face offset, in its words, as 0.66.0 refuses it.
    /// So the joined offset never refuses what the face-by-face offset builds (#32959).
    pub(super) fn not_joined(
        e: solidcraft_smlib::Error,
        order: Option<&solidcraft_smlib::history::Order>,
        one: &Canonical,
        picked: &[usize],
    ) -> Result<Joined> {
        if crate::smlib_stopped(&e) {
            return Err(sm("offset")(e));
        }
        Ok(Joined::Apart(kept_apart(&e, order, one, picked).unwrap_or_else(|| join_failed(&sm("offset")(e)))))
    }

    /// The note for faces moved apart because their joined offset stopped on the error `e`, its
    /// words kept ([`OffsetKeptApart::JOIN_FAILED`]).
    pub(super) fn join_failed(e: &KernelError) -> OffsetKeptApart {
        OffsetKeptApart {
            faces: Vec::new(),
            defect: OffsetKeptApart::JOIN_FAILED.to_owned(),
            stage: None,
            cause: Some(e.to_string()),
            unextended: None,
            face: None,
            edge: None,
        }
    }

    pub(super) fn curves(plane: &Plane, chain: &[Numbered]) -> Result<Vec<Curve>> {
        chain.iter().map(|(s, _)| crate::smlib_sweeps::curve(plane, s)).collect()
    }

    pub(super) fn extruded(base: &Plane, chain: &[Numbered], n: Vec3, distance: f64) -> Result<Brep> {
        extruded_curves(&curves(base, chain)?, n, distance)
    }

    /// The sheet of SMLib's `curves` extruded `distance` along the unit `n`: one face each.
    pub(super) fn extruded_curves(curves: &[Curve], n: Vec3, distance: f64) -> Result<Brep> {
        checked(
            &SmBrep::extrude(curves, a3(n), distance, 0.0, solidcraft_smlib::sweeps::DraftCorner::default(), false).map_err(sm("surface extrude"))?,
            "surface extrude",
        )
    }

    pub(super) fn revolved(curves: &[Curve], origin: Vec3, axis: Vec3, angle: f64) -> Result<Brep> {
        checked(&SmBrep::revolve(curves, a3(origin), a3(axis), angle, false).map_err(sm("surface revolve"))?, "surface revolve")
    }

    fn route(path: &[crate::PathSeg]) -> Result<Vec<Curve>> {
        path.iter().map(crate::smlib_sweeps::path_curve).collect()
    }

    fn frame(translate: bool) -> SweepFrame {
        if translate { SweepFrame::Translate } else { SweepFrame::Follow }
    }

    /// The chain swept along the smooth `path`, turning with it, or only moving along it when
    /// `translate`.
    pub(super) fn swept(curves: &[Curve], path: &[crate::PathSeg], translate: bool) -> Result<Brep> {
        checked(&SmBrep::sweep(curves, &route(path)?, frame(translate), false).map_err(sm("surface sweep"))?, "surface sweep")
    }

    /// `q` moved by the motion `a`.
    fn apply(a: &Affine, q: Vec3) -> Vec3 {
        let col = |i: usize| a.m.get(i).map_or(Vec3::ZERO, |c| v3(*c));
        col(0) * q.x + col(1) * q.y + col(2) * q.z + v3(a.t)
    }

    /// `pl` carried by the rigid motion `a`.
    fn placed(pl: &Plane, a: &Affine) -> Plane {
        let o = apply(a, Vec3::ZERO);
        Plane { origin: apply(a, pl.origin), x: apply(a, pl.x) - o, y: apply(a, pl.y) - o }
    }

    /// The bisector of a corner from direction `t1` to `t2` (unit, the way the path runs) and the
    /// turn there; a corner that turns the path back on itself is refused.
    fn mitre(t1: Vec3, t2: Vec3) -> Result<(Vec3, f64)> {
        let turn = t1.dot(t2).clamp(-1.0, 1.0).det_acos();
        if turn > std::f64::consts::PI - 1e-3 {
            return Err(invalid("the path turns back on itself at a corner"));
        }
        Ok(((t1 + t2).normalized().ok_or_else(|| invalid("path corner"))?, turn))
    }

    /// One mitre's cut of a run: the corner `at`, the unit `normal` of the plane halving it,
    /// pointing to the side cut away, how far from the corner the mitre reaches, how far from the
    /// path its walls stand at most (and a little over), and the section `end` the run starts or
    /// ends at, carried straight on past the corner.
    #[derive(Clone, Copy)]
    struct Cut {
        at: Vec3,
        normal: Vec3,
        reaches: f64,
        clear: f64,
        end: Plane,
    }

    impl Cut {
        /// Whether the piece of wall holding `p` is beyond the mitre's plane and near enough its
        /// corner. The mitre cuts away such pieces joined to the run's `end` ([`cut_back`]).
        fn removes(&self, p: Vec3) -> bool {
            crate::PathSeg::beyond_corner(p, self.at, self.normal, self.reaches)
        }

        /// Whether `path`, past `near` along it (where the run has left this mitre's corner),
        /// comes back to where the mitre would take walls that are not the corner's.
        fn meets_again(&self, path: &[crate::PathSeg], near: f64) -> bool {
            crate::PathSeg::comes_back(path, near, self.at, -self.normal, self.clear, self.reaches + self.clear)
        }
    }

    /// The cut at the corner `at` of the run whose segments, leading away from the corner, are
    /// `away`, by a profile standing within `reach` of the path, the run carried straight on
    /// `over` past the corner to the section `end`. The walls cross the mitre's plane only up to
    /// where the path is more than the profile's reach (and a little over) clear of it; `whole`,
    /// further than anything of the sweep, where that cannot be measured.
    fn cut_at(at: Vec3, normal: Vec3, away: impl Iterator<Item = crate::PathSeg>, reach: f64, over: f64, whole: f64, end: Plane) -> Cut {
        let clear = reach * 1.1 + 1e-6;
        let along = crate::PathSeg::length_until_beyond(away, at, -normal, clear);
        Cut { at, normal, reaches: along.map_or(whole, |s| s.max(over) + clear), clear, end }
    }

    /// Refused where the plane halving the corner between the smooth runs `before` and `after` is
    /// no mitre for the profile `chain` on `section`, its plane at the corner on `side`: where the
    /// path along `side` turns back toward that plane before the whole profile is past it
    /// ([`PathCorner::turns_back`]). Part of the walls never comes past the plane then, and the
    /// walls behind it beside the corner run on behind it to those further on: a cut on the plane
    /// would take them all (#42844). Where `ends_path`, the side's far end is an end of the path:
    /// refused too where the side ends with part of the profile still behind the plane
    /// ([`PathCorner::ends_behind`]), which would leave that part of the walls out from the corner
    /// to the end (#43185). The profile's reach in and out is its farthest point's, never
    /// less ([`cad_geom::space_section::farthest_along`]): samples of a free-form piece could miss
    /// its farthest point and let a profile pass that never comes past the plane. A profile not
    /// square to the path, or a side not of lines and arcs in the corner's plane, is not looked at.
    fn mitre_parts_the_walls(
        before: &[crate::PathSeg],
        after: &[crate::PathSeg],
        (side, ends_path): (CornerSide, bool),
        section: &Plane,
        chain: &[Numbered],
    ) -> Result<()> {
        let Some(corner) = PathCorner::new(before, after).filter(|c| c.is_square(section, side)) else { return Ok(()) };
        let spans: Vec<crate::PathSeg> = chain.iter().map(|(seg, _)| crate::PathSeg::Curve { plane: *section, seg: *seg }).collect();
        let reach = |d: Vec3| cad_geom::space_section::farthest_along(&spans, corner.at(), d);
        let (inward, axis) = (corner.inward(side), corner.axis());
        let (Some(inner), Some(outer), Some(up), Some(down)) = (reach(inward), reach(-inward), reach(axis), reach(-axis)) else { return Ok(()) };
        let reach = SectionReach { inner, outer, up, down };
        let c = corner.at();
        if let Some(p) = corner.turns_back(side, &reach) {
            return Err(invalid(format!(
                "past the sharp corner at ({:.3}, {:.3}, {:.3}) the path turns back at ({:.3}, {:.3}, {:.3}) before the whole profile is past the plane halving the corner, so its walls can't be mitred on that plane: widen that bend, or use Sweep, which mitres the corner where its walls meet",
                c.x, c.y, c.z, p.x, p.y, p.z
            )));
        }
        match corner.ends_behind(side, &reach).filter(|_| ends_path) {
            None => Ok(()),
            Some(p) => Err(invalid(format!(
                "past the sharp corner at ({:.3}, {:.3}, {:.3}) the path ends at ({:.3}, {:.3}, {:.3}) before the whole profile is past the plane halving the corner, so part of its walls would be left out from the corner to the end: lengthen the path past the corner, or use Sweep, which mitres the corner where its walls meet",
                c.x, c.y, c.z, p.x, p.y, p.z
            ))),
        }
    }

    /// A tool of square planar faces, one in the plane of each of `cuts`, about its corner and
    /// out as far as its mitre reaches: what a run is imprinted with at its corners. `size` is
    /// the sweep's, for the tolerance.
    fn cutting_planes(cuts: &[Cut], size: f64) -> Result<SmBrep> {
        let mut parts = Parts { tolerance: (size * 1e-9).max(1e-6), ..Parts::default() };
        for &Cut { at, normal: n, reaches: h, .. } in cuts {
            let square = [Vec2::new(-h, -h), Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h)];
            let segs: Vec<Seg2> = (0..4).map(|i| Seg2::Line { a: square[i], b: square[(i + 1) % 4] }).collect();
            let u = n.cross(if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y }).normalized().ok_or_else(|| invalid("mitre plane"))?;
            let pl = Plane { origin: at, x: u, y: n.cross(u) };
            let lp = sketch_loop(&mut parts, &pl, &segs)?;
            let domain = uv_box(std::slice::from_ref(&lp)).ok_or_else(|| invalid("mitre plane"))?;
            parts.faces.push((b::Face { nurbs: None, surface: crate::freeform::plane_surface(&pl), domain, loops: vec![lp] }, true));
        }
        SmBrep::from_record(&parts.canonical()?.brep, true).map_err(sm("sweep mitre"))
    }

    /// Whether the edge `e` of `r` lies on the plane of `cut`, as an edge the imprint made there
    /// does: its curve at both ends and in the middle as near the plane as [`swept_from`] takes an
    /// edge to lie in a section ([`edge_nearness`]).
    fn on_cut_plane(r: &Brep, e: &b::Edge, cut: &Cut) -> bool {
        let near = super::edge_nearness(r, e);
        let Ok(curve) = ExactCurve::read(e.parameters()) else { return false };
        let [t0, t1] = e.interval;
        [t0, 0.5 * (t0 + t1), t1]
            .into_iter()
            .all(|t| curve.point(t).is_some_and(|q| cad_geom::vector::distance_along(q.into(), cut.at.into(), cut.normal.into()).abs() <= near))
    }

    /// The faces of `sheet` (a run's walls swept as `swept` says, each from what `prov` says, in
    /// its record's order) imprinted with `cuts`, less what each cut takes: the faces beyond its
    /// plane and near its corner ([`Cut::removes`]) that are joined to the run's end there, the
    /// section carried on past the corner and wholly beyond the plane, through others such, but
    /// not across an edge on the plane ([`on_cut_plane`]) beside a face the plane only notched.
    /// Past where the walls come wholly past the plane, the run may curve back across it, and
    /// keeps those walls. What is left is the piece between a run's mitres, each face from what
    /// its uncut face came from. With no `cuts` (a profile kept parallel turns no corner, so its
    /// runs meet as they are) it is the whole run.
    fn cut_back(sheet: &SmBrep, prov: &[FaceProv], cuts: &[Cut], size: f64, swept: &super::SweptChain) -> Result<(Brep, Vec<FaceProv>)> {
        if cuts.is_empty() {
            return Ok((checked(sheet, "sweep mitre")?, prov.to_vec()));
        }
        let (_, order) = sheet.to_native_ordered().map_err(|e| failed(format!("SMLib sweep mitre: {e}")))?;
        let tagged = sheet.tagged(0).map_err(sm("sweep mitre"))?;
        let Some(cut) = tagged.imprint(&cutting_planes(cuts, size)?).map_err(sm("sweep mitre"))? else {
            return Ok((checked(sheet, "sweep mitre")?, prov.to_vec()));
        };
        let (record, kept_order) = cut.to_native_ordered().map_err(|e| failed(format!("SMLib sweep mitre: {e}")))?;
        let h = cut.history().map_err(sm("sweep mitre"))?.history(&[order], &kept_order).map_err(|e| failed(format!("SMLib sweep mitre: {e}")))?;
        // A point inside each face, from SMLib's face order to the record's.
        let points = cut.face_points().map_err(sm("sweep mitre"))?;
        let mut inside = vec![Vec3::ZERO; record.faces.len()];
        for (i, p) in points.iter().enumerate() {
            let k = if kept_order.faces.is_empty() { i } else { kept_order.faces.get(i).copied().unwrap_or(i) };
            if let Some(slot) = inside.get_mut(k) {
                *slot = v3(*p);
            }
        }
        let mut gone = vec![false; record.faces.len()];
        for c in cuts {
            let cut_away = |f: usize| inside.get(f).is_some_and(|p| c.removes(*p));
            // The faces each face shares an edge with, but for an edge on the cut's plane beside a
            // face the plane only notched: one with an edge on the plane on both its sides, where
            // the imprint stopped inside it. Such a face holds walls on both sides of the plane,
            // and the edge on the plane is where they cross it, parting those behind it from
            // those past it.
            let on_plane: Vec<bool> = record.edges.iter().map(|e| on_cut_plane(&record, e, c)).collect();
            let mut notched = vec![false; record.faces.len()];
            for (e, _) in record.edges.iter().zip(&on_plane).filter(|(_, on)| **on) {
                if let [u, w] = e.uses.as_slice()
                    && u.face == w.face
                    && let Some(n) = notched.get_mut(u.face as usize)
                {
                    *n = true;
                }
            }
            let parts = |e: &b::Edge, on: bool| on && e.uses.iter().any(|u| notched.get(u.face as usize) == Some(&true));
            let mut beside: Vec<Vec<usize>> = vec![Vec::new(); record.faces.len()];
            for (e, _) in record.edges.iter().zip(&on_plane).filter(|(e, on)| !parts(e, **on)) {
                for u in &e.uses {
                    if let Some(next) = beside.get_mut(u.face as usize) {
                        next.extend(e.uses.iter().map(|w| w.face as usize).filter(|w| *w != u.face as usize));
                    }
                }
            }
            let at_end = swept_from(&record, &c.end, &swept.numbered, &swept.runs);
            let mut reached: Vec<bool> = at_end.iter().enumerate().map(|(f, from)| !from.origins.is_empty() && cut_away(f)).collect();
            let mut todo: Vec<usize> = reached.iter().enumerate().filter(|(_, r)| **r).map(|(f, _)| f).collect();
            while let Some(f) = todo.pop() {
                if let Some(g) = gone.get_mut(f) {
                    *g = true;
                }
                for &n in beside.get(f).into_iter().flatten() {
                    if let Some(r) = reached.get_mut(n)
                        && !*r
                        && cut_away(n)
                    {
                        *r = true;
                        todo.push(n);
                    }
                }
            }
        }
        let keep: Vec<(usize, bool)> = (0..record.faces.len()).filter(|f| gone.get(*f) == Some(&false)).map(|f| (f, false)).collect();
        let c = Parts::of(&record, &keep)?.canonical()?;
        let faces = c
            .faces
            .iter()
            .map(|p| {
                let f = keep.get(*p).map_or(0, |(f, _)| *f);
                match h.faces.get(f).map(|x| x.origins.as_slice()) {
                    Some([FaceOrigin::Face { face, .. }]) => prov.get(*face).cloned().unwrap_or_else(|| record::generated(Vec::new())),
                    _ => record::generated(Vec::new()),
                }
            })
            .collect();
        Ok((c.brep, faces))
    }

    /// One end of a run carried straight on past a corner: its sections where the stretch ends and
    /// at the corner, the corner `at`, and the mitre plane's normal there, pointing `beyond` the run.
    struct CarriedOn {
        end: Plane,
        corner: Plane,
        at: Vec3,
        beyond: Vec3,
    }

    /// `piece` (a run cut back at its mitres) without the walls that are only a stretch the run
    /// was carried on past a corner. Beside an arc that stretch is a wall of its own, and where
    /// its edge lies in the mitre's plane the imprint cuts no wall and leaves it (#37441). Such a
    /// wall runs from the section at the corner to the stretch's end, no edge before the mitre;
    /// walls past the mitre further along the path stay. `None` where there is none, or nothing
    /// else.
    fn without_carried_on(
        (r, prov): &(Brep, Vec<FaceProv>),
        swept: &super::SweptChain,
        stretches: &[CarriedOn],
    ) -> Result<Option<(Brep, Vec<FaceProv>)>> {
        let mut only_carried = vec![false; r.faces.len()];
        for s in stretches {
            let mut past = vec![true; r.faces.len()];
            for e in &r.edges {
                let mid = ExactCurve::read(e.parameters()).ok().and_then(|c| c.point(0.5 * (e.interval[0] + e.interval[1])));
                let near = super::edge_nearness(r, e);
                if mid.is_none_or(|q| cad_geom::vector::distance_along(q.into(), s.at.into(), s.beyond.into()) < -near) {
                    for u in &e.uses {
                        if let Some(p) = past.get_mut(u.face as usize) {
                            *p = false;
                        }
                    }
                }
            }
            let [at_end, at_corner] = [&s.end, &s.corner].map(|section| swept_from(r, section, &swept.numbered, &swept.runs));
            for (((only, past), end), corner) in only_carried.iter_mut().zip(past).zip(&at_end).zip(&at_corner) {
                *only |= past && !end.origins.is_empty() && !corner.origins.is_empty();
            }
        }
        let keep: Vec<(usize, bool)> = only_carried.iter().enumerate().filter(|(_, only)| !**only).map(|(f, _)| (f, false)).collect();
        if keep.is_empty() || keep.len() == r.faces.len() {
            return Ok(None);
        }
        let c = Parts::of(r, &keep)?.canonical()?;
        let from = |p: &usize| keep.get(*p).and_then(|(f, _)| prov.get(*f)).cloned().unwrap_or_else(|| record::generated(Vec::new()));
        let faces = c.faces.iter().map(from).collect();
        Ok(Some((c.brep, faces)))
    }

    /// A sheet swept along a path with corners, by the solid sweep's corner model with open ends:
    /// each smooth run swept on its own, turning with the path, carried on straight past each
    /// corner (by the profile's reach times the tangent of half the turn, and a little more) and
    /// cut back to the plane halving the corner, where the next run, cut back the same way, meets
    /// it (only the walls beyond that plane joined to the stretch carried on past the corner, so a
    /// run that curves back past that plane further on keeps its walls there; where the path turns
    /// back toward the plane before the whole profile is past it, the plane is no mitre and the
    /// sweep is refused); the profile turns at a corner about the line square to both directions.
    /// A run of lines and arcs that comes back close to one of its corners is swept in parts, split
    /// where it leaves the corner: only the part beside a corner is cut at its mitre (a short run
    /// between two corners, at both). Each run's walls come from the segments they are swept from,
    /// found where each part starts; the runs and parts are stitched by the caller. Only moving
    /// along the path (`translate`), the profile is the same at
    /// a corner in both runs, which meet there as they are.
    pub(super) fn cornered(
        plane: &Plane,
        chain: &[Numbered],
        path: &[crate::PathSeg],
        runs: &[std::ops::Range<usize>],
        translate: bool,
        joins: Option<&dyn Fn(&Seg2, &Seg2) -> bool>,
    ) -> Result<Vec<(Brep, Vec<FaceProv>)>> {
        let bad = || invalid("a path segment has no direction");
        let start = path.first().map(crate::PathSeg::start).ok_or_else(|| invalid("empty path"))?;
        let reach = chain
            .iter()
            .flat_map(|(s, _)| (0..=8).map(move |i| s.point_at(f64::from(i) / 8.0)))
            .map(|q| plane.to_world(q).dist(start))
            .fold(0.0f64, f64::max);
        let size = 4.0 * (path.iter().map(length).sum::<f64>() + reach) + 1.0;
        let (first_t, _) = path.first().and_then(crate::PathSeg::tangents).ok_or_else(bad)?;
        let (_, last_t) = path.last().and_then(crate::PathSeg::tangents).ok_or_else(bad)?;
        // A closed path ends where it starts; at a corner there the last run meets the first in a
        // mitre too. Only an open path has ends, where its walls stop.
        let closed = super::closes(path);
        let closing = closed.filter(|corner| *corner).map(|_| first_t);
        let open = closed.is_none();
        let over = |turn: f64| if translate { 0.0 } else { reach * (turn * 0.5).det_tan() * 1.1 + reach * 1e-3 + 1e-6 };
        let mut pose = *plane;
        // The mitre the next run starts from: its point, its normal (along the run) and the turn.
        // Only moving along the path, a run has none, but a path that turns back is refused alike.
        let mut entry = closing.map(|t| mitre(last_t, t).map(|(m, turn)| (start, m, turn))).transpose()?.filter(|_| !translate);
        let mut pieces = Vec::with_capacity(runs.len());
        for (ri, run) in runs.iter().enumerate() {
            let segs = path.get(run.clone()).ok_or_else(|| invalid("path run"))?;
            let (Some(first), Some(last)) = (segs.first(), segs.last()) else { return Err(invalid("path run")) };
            let ((t0, _), (_, t1)) = (first.tangents().ok_or_else(bad)?, last.tangents().ok_or_else(bad)?);
            let (a0, b1) = (first.start(), last.end());
            let next = match runs.get(ri + 1).and_then(|r| path.get(r.start)) {
                Some(s) => Some(s.tangents().ok_or_else(bad)?.0),
                None => closing,
            };
            let exit = next.map(|t2| mitre(t1, t2)).transpose()?.filter(|_| !translate);
            // The runs beside this one, round a closed path the last beside the first.
            let run_at = |i: usize| runs.get(i).and_then(|r| path.get(r.clone()));
            let before = match ri.checked_sub(1) {
                Some(i) => run_at(i),
                None => closing.and(runs.len().checked_sub(1)).and_then(run_at),
            };
            let after = if ri + 1 < runs.len() { run_at(ri + 1) } else { closing.and(run_at(0)) };
            let pre = entry.map_or(0.0, |(_, _, turn)| over(turn));
            let post = exit.map_or(0.0, |(_, turn)| over(turn));
            let mut along = Vec::with_capacity(segs.len() + 2);
            if pre > 0.0 {
                along.push(crate::PathSeg::Line { a: a0 - t0 * pre, b: a0 });
            }
            along.extend_from_slice(segs);
            if post > 0.0 {
                along.push(crate::PathSeg::Line { a: b1, b: b1 + t1 * post });
            }
            let from = Plane { origin: pose.origin - t0 * pre, ..pose };
            let begins = Plane { origin: from.origin + t0 * pre, ..from };
            if let (Some(_), Some(before)) = (entry, before) {
                mitre_parts_the_walls(before, segs, (CornerSide::After, open && exit.is_none()), &begins, chain)?;
            }
            // Kept: after the entry mitre, before the exit one.
            let back = segs.iter().rev().map(crate::PathSeg::reversed);
            let entry_cut = entry.map(|(at, m, _)| cut_at(at, m * -1.0, segs.iter().copied(), reach, pre, size, from));
            // (the end each cut seeds from is that of the part it is made on, set below)
            let exit_cut = exit.map(|(m, _)| cut_at(b1, m, back, reach, post, size, from));
            // Where, by length along the run, each corner's part of it ends and begins; the run is
            // split there only when the rest of it comes back to that mitre. Both rules are needed:
            // unsplit, a run that comes back this close loses walls to its corner's cut or fails to
            // imprint (#37535); split, a part still loses the walls an arc brings back across the
            // plane unless a cut takes only those joined to the part's end (#42844).
            let total: f64 = along.iter().map(length).sum();
            let entry_to = entry_cut.map(|c| pre + c.reaches);
            let exit_from = exit_cut.map(|c| total - post - c.reaches);
            let reversed: Vec<crate::PathSeg> = along.iter().rev().map(crate::PathSeg::reversed).collect();
            let splits: Vec<f64> = entry_cut
                .filter(|c| c.meets_again(&along, pre + c.reaches))
                .map(|c| pre + c.reaches)
                .into_iter()
                .chain(exit_cut.filter(|c| c.meets_again(&reversed, post + c.reaches)).map(|c| total - post - c.reaches))
                // (never within a carried-on end, which would leave a part wholly past its mitre)
                .filter(|s| *s > pre + 1e-6 && *s < total - post - 1e-6)
                .collect();
            let split = if splits.is_empty() { None } else { crate::PathSeg::split_by_length(&along, &splits) };
            let parts = split.unwrap_or_else(|| vec![(0.0, total, along)]);
            let whole = parts.len() == 1;
            let mut from = from;
            for (k, (u, v, part)) in parts.iter().enumerate() {
                let swept = super::SweptChain::of(&from, chain, joins)?;
                let (sheet, [_, _, at_last]) =
                    SmBrep::sweep_placed(&swept.curves, &route(part)?, frame(translate), false).map_err(sm("surface sweep"))?;
                let prov =
                    swept_from(&sheet.to_native().map_err(|e| failed(format!("SMLib surface sweep: {e}")))?, &from, &swept.numbered, &swept.runs);
                let at_end = placed(&from, &at_last);
                let last = k + 1 == parts.len();
                if let (true, Some(_), Some(after)) = (last, exit, after) {
                    mitre_parts_the_walls(
                        segs,
                        after,
                        (CornerSide::Before, open && entry.is_none()),
                        &Plane { origin: at_end.origin - t1 * post, ..at_end },
                        chain,
                    )?;
                }
                // Each cut takes the walls joined to the end of the part it starts or ends.
                let cuts: Vec<Cut> = entry_cut
                    .filter(|_| whole || entry_to.is_some_and(|end| *u < end - 1e-6))
                    .map(|c| Cut { end: from, ..c })
                    .into_iter()
                    .chain(exit_cut.filter(|_| whole || exit_from.is_some_and(|start| *v > start + 1e-6)).map(|c| Cut { end: at_end, ..c }))
                    .collect();
                let piece = cut_back(&sheet, &prov, &cuts, size, &swept)?;
                // The run's first part holds the stretch before it, its last part the one past it.
                let entered = entry.filter(|_| k == 0).map(|(at, m, _)| CarriedOn {
                    end: from,
                    corner: Plane { origin: from.origin + t0 * pre, ..from },
                    at,
                    beyond: m * -1.0,
                });
                let left = exit.filter(|_| last).map(|(m, _)| CarriedOn {
                    end: at_end,
                    corner: Plane { origin: at_end.origin - t1 * post, ..at_end },
                    at: b1,
                    beyond: m,
                });
                let stretches: Vec<CarriedOn> = entered.into_iter().chain(left).collect();
                let rest = without_carried_on(&piece, &swept, &stretches)?;
                pieces.push(rest.unwrap_or(piece));
                from = at_end;
            }
            // The profile at the run's end, turned through the corner onto the next run.
            pose = Plane { origin: from.origin - t1 * post, ..from };
            entry = None;
            if let (Some(t2), Some((m, turn))) = (next, exit) {
                let k = t1.cross(t2).normalized().ok_or_else(|| invalid("path corner"))?;
                let turn_v = |v: Vec3| crate::build::rotate_about(v, Vec3::ZERO, k, turn);
                pose = Plane { origin: crate::build::rotate_about(pose.origin, b1, k, turn), x: turn_v(pose.x), y: turn_v(pose.y) };
                entry = Some((b1, m, turn));
            }
        }
        Ok(pieces)
    }

    /// Fewest and most stations of a sweep that twists, scales or follows rails.
    const MIN_STATIONS: usize = 16;
    const MAX_STATIONS: usize = 2048;

    /// The chain carried through stations along `path` placed by [`crate::sweep_path`]'s laws for
    /// `ctl` (a station per degree the path and the twist turn), SMLib skinning its walls through
    /// the sections with open ends (`smlib_sweep_stations`).
    pub(super) fn swept_stations(plane: &Plane, chain: &[Numbered], path: &[crate::PathSeg], ctl: &crate::SweepOptions) -> Result<Brep> {
        let turn: f64 = path.iter().map(turn_of).sum::<f64>() + ctl.twist.abs();
        let rail_points = ctl.rails.iter().map(Vec::len).max().unwrap_or(0);
        let n = ((turn / 1f64.to_radians()).ceil() as usize).max(rail_points.saturating_sub(1)).clamp(MIN_STATIONS, MAX_STATIONS);
        let (pts, tangents) = match &ctl.orientation {
            crate::SweepOrientation::Stations(runs) => runs.iter().flatten().map(|s| (s.at, s.tangent)).unzip(),
            _ => samples(path, n)?,
        };
        let st = crate::sweep_path::controlled_stations(plane, &pts, &tangents, &[], ctl)?;
        let s0 = st.first().map(|s| s.at).ok_or_else(|| invalid("sweep path"))?;
        let maps: Vec<Affine> = st
            .iter()
            .map(|s| {
                let [a, b, c] = s.m;
                Affine { m: [a3(a), a3(b), a3(c)], t: a3(s.at - s.apply(s0)) }
            })
            .collect();
        checked(&SmBrep::sweep_stations(&curves(plane, chain)?, &maps, Ends::Open).map_err(sm("surface sweep"))?, "surface sweep")
    }

    /// Samples of a segment's parameter its turn and length are read from.
    const TURN_SAMPLES: usize = 64;

    /// How far a path segment turns (radians): its tangent's turn through even steps of its
    /// parameter.
    fn turn_of(s: &crate::PathSeg) -> f64 {
        match *s {
            crate::PathSeg::Line { .. } => 0.0,
            crate::PathSeg::Arc { angle, .. } => angle.abs(),
            _ => (0..=TURN_SAMPLES)
                .filter_map(|i| at(s, i as f64 / TURN_SAMPLES as f64).map(|(_, t)| t))
                .collect::<Vec<_>>()
                .windows(2)
                .map(|w| w[0].cross(w[1]).len().det_atan2(w[0].dot(w[1])))
                .sum(),
        }
    }

    /// `n + 1` points spread along `path` (evenly by length from segment to segment, evenly in each
    /// segment's parameter within it), with the path's unit tangent at each.
    fn samples(path: &[crate::PathSeg], n: usize) -> Result<(Vec<Vec3>, Vec<Vec3>)> {
        let bad = || invalid("a path segment has no direction");
        let lengths: Vec<f64> = path.iter().map(length).collect();
        let total: f64 = lengths.iter().sum();
        if !(total > 1e-12) {
            return Err(invalid("the sweep path has no length"));
        }
        let (mut pts, mut tangents) = (Vec::with_capacity(n + 1), Vec::with_capacity(n + 1));
        for i in 0..=n {
            let mut s = total * i as f64 / n as f64;
            let mut k = 0;
            while k + 1 < path.len() && s > lengths.get(k).copied().unwrap_or(0.0) {
                s -= lengths.get(k).copied().unwrap_or(0.0);
                k += 1;
            }
            let f = (s / lengths.get(k).copied().unwrap_or(1.0).max(1e-300)).clamp(0.0, 1.0);
            let (p, t) = path.get(k).and_then(|seg| at(seg, f)).ok_or_else(bad)?;
            pts.push(p);
            tangents.push(t);
        }
        Ok((pts, tangents))
    }

    /// The curves [`lofted`] skins its rows `sections` through, and the degree across them: ruled
    /// between two, cubic through four or more.
    fn sheet_skin(sections: &[Vec<solidcraft_geom::bspline::CurveN<4>>]) -> (Vec<Vec<solidcore_ops::sweep::Curve>>, u32) {
        let curves: Vec<Vec<solidcore_ops::sweep::Curve>> = sections
            .iter()
            .map(|s| {
                s.iter()
                    .map(|c| {
                        let points = c.ctrl.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3], h[3]]).collect();
                        solidcore_ops::sweep::Curve::Nurbs { degree: c.degree, points, knots: c.knots.clone() }
                    })
                    .collect()
            })
            .collect();
        let degree = u32::try_from(sections.len().saturating_sub(1).clamp(1, 3)).unwrap_or(3);
        (curves, degree)
    }

    /// The first strip of the sheet [`lofted`] skins through its rows `sections` that has no area,
    /// as (row, curve, whether the skin's degree is above 1, so the whole column is on the line)
    /// (`solidcore_ops::sweep::loft_strip_without_area`, at the model's zone tolerance).
    pub(super) fn strip_without_area(sections: &[Vec<solidcraft_geom::bspline::CurveN<4>>]) -> Result<Option<(usize, usize, bool)>> {
        let (curves, degree) = sheet_skin(sections);
        let tol = solidcore_ops::sweep::zone_tolerance().map_err(|e| failed(format!("surface loft: {e}")))?;
        Ok(solidcore_ops::sweep::loft_strip_without_area(&curves, degree, tol).map(|(section, curve)| (section, curve, degree > 1)))
    }

    /// What the sheet [`lofted`] skins through its rows `sections` does where it leaves its first
    /// row and arrives at its last, with no end condition (#16528): solidcore's frames
    /// (`solidcore_ops::sweep::loft_sheet_end_frames`) at the middle of each end row's first curve,
    /// in the order of the rows. A sheet split at contact rows ([`lofted_contacts`]) leaves each
    /// end as its piece there does; the speed is that piece's, brought from its share of the
    /// loft's length to the whole.
    pub(super) fn lofted_end_frames(rows: &crate::loft_rails::RailedRows, homogeneous_spacing: bool) -> Result<[crate::LoftEndFrame; 2]> {
        let frames = |sections: &[Vec<solidcraft_geom::bspline::CurveN<4>>]| -> Result<[crate::LoftEndFrame; 2]> {
            let (curves, degree) = sheet_skin(sections);
            let middle = solidcore_ops::sweep::LoftEndAt { curve: 0, fraction: 0.5 };
            let frames = solidcore_ops::sweep::loft_sheet_end_frames(&curves, degree, [middle; 2], homogeneous_spacing)
                .map_err(|e| failed(format!("surface loft end frames: {e}")))?;
            Ok(frames.map(loft_shape::end_frame))
        };
        let (Some(&first), Some(&last)) = (rows.contacts.first(), rows.contacts.last()) else { return frames(&rows.curves) };
        let lost = || failed("surface loft end frames: a contact row");
        let along = |row: usize| rows.along.get(row).copied().filter(|v| *v > 0.0 && *v < 1.0).ok_or_else(lost);
        let [mut start, _] = frames(rows.curves.get(..=first).ok_or_else(lost)?)?;
        let [_, mut end] = frames(rows.curves.get(last..).ok_or_else(lost)?)?;
        start.speed /= along(first)?;
        end.speed /= 1.0 - along(last)?;
        Ok([start, end])
    }

    /// A path segment's length (an arc's exactly; a free-form one's by its spans' own lengths).
    fn length(s: &crate::PathSeg) -> f64 {
        match s {
            crate::PathSeg::Line { a, b } => a.dist(*b),
            crate::PathSeg::Arc { a, center, angle, .. } => a.dist(*center) * angle.abs(),
            crate::PathSeg::Curve { seg, .. } => seg.length(),
            crate::PathSeg::Bezier(b) => b.length().unwrap_or(0.0),
        }
    }

    /// The point `f` (0…1) of the way along a segment's parameter and its unit tangent there.
    fn at(s: &crate::PathSeg, f: f64) -> Option<(Vec3, Vec3)> {
        match s {
            crate::PathSeg::Line { a, b } => Some((a.lerp(*b, f), (*b - *a).normalized()?)),
            crate::PathSeg::Arc { a, center, axis, angle } => {
                let k = axis.normalized()?;
                let p = crate::build::rotate_about(*a, *center, k, angle * f);
                Some((p, (k.cross(p - *center) * angle.signum()).normalized()?))
            }
            crate::PathSeg::Curve { plane, seg } => Some((plane.to_world(seg.point_at(f)), plane.dir_to_world(seg.derivative(f)).normalized()?)),
            crate::PathSeg::Bezier(b) => Some((b.point(f)?, b.derivative(f)?.normalized()?)),
        }
    }

    /// Whether how a sheet's rows are spaced ([`LoftShape::homogeneous_spacing`]) can change it: at
    /// least three of them, and a curve with weights.
    fn spacing_matters(rows: &[Vec<solidcraft_geom::bspline::CurveN<4>>]) -> bool {
        rows.len() > 2 && rows.iter().flatten().flat_map(|c| &c.ctrl).any(|h| (h[3] - 1.0).abs() > 1e-12)
    }

    /// A loft's sheet: each section's (and station's) curves in loft order, the k-th of each
    /// making column k, in one skin with no caps (`solidcore_ops::sweep::loft_sheet`), ruled
    /// between two, cubic through four or more; with the curves each record face is skinned
    /// from (curve k of section s as s n + k), when the kernel traced them. SMLib's own check
    /// accepts it. `leaves` say how it leaves its first row and arrives at its last (#16528; both
    /// at their default, the sheet without them); `reversed` says the rows run from the section
    /// given last, so a refusal names the end as given. A strip between curves on one straight
    /// line has no area and is left out; sections with no other strip are refused, saying so.
    /// [`lofted`] with square `ends` (#20545; at least one), in the order of the rows:
    /// solidcore's skin with those ends (`solidcore_ops::sweep::loft_sheet_with_ends`), checked as
    /// [`lofted`] checks its sheet.
    pub(super) fn lofted_with_ends(
        sections: &[Vec<solidcraft_geom::bspline::CurveN<4>>],
        ends: [solidcore_ops::sweep::LoftEnd; 2],
        homogeneous_spacing: bool,
    ) -> Result<(Brep, Option<Vec<Vec<usize>>>)> {
        let build = |homogeneous| lofted_with_ends_spaced(sections, ends, homogeneous);
        if homogeneous_spacing || !spacing_matters(sections) {
            return build(homogeneous_spacing);
        }
        crate::smlib_sweeps::first_sound(build, |_| Ok(true), |_| Ok(true))
    }

    /// [`lofted_with_ends`] with its rows spaced as `homogeneous_spacing` says.
    fn lofted_with_ends_spaced(
        sections: &[Vec<solidcraft_geom::bspline::CurveN<4>>],
        ends: [solidcore_ops::sweep::LoftEnd; 2],
        homogeneous_spacing: bool,
    ) -> Result<(Brep, Option<Vec<Vec<usize>>>)> {
        let (curves, _) = sheet_skin(sections);
        let (body, sources) =
            crate::watch::under_stop(|| solidcore_ops::sweep::loft_sheet_with_ends(&curves, ends, homogeneous_spacing)).map_err(|e| match e {
                solidcore_ops::Error::Argument => invalid("surface loft: a section or an end refused"),
                e => failed(format!("surface loft: {e}")),
            })?;
        let (r, _) = body.to_record().map_err(|e| failed(format!("surface loft: {e}")))?;
        Ok((sound_sheet(r)?, sources))
    }

    pub(super) fn lofted(
        sections: &[Vec<solidcraft_geom::bspline::CurveN<4>>],
        leaves: [solidcore_ops::sweep::LoftLeave; 2],
        reversed: bool,
        homogeneous_spacing: bool,
    ) -> Result<(Brep, Option<Vec<Vec<usize>>>)> {
        let build = |homogeneous| lofted_spaced(sections, leaves, reversed, homogeneous);
        let made = if homogeneous_spacing || !spacing_matters(sections) {
            build(homogeneous_spacing)
        } else {
            crate::smlib_sweeps::first_sound(build, |_| Ok(true), |_| Ok(true))
        };
        match made {
            Err(e) if !matches!(e, KernelError::Stopped(_)) && no_strip_with_area(sections)? => Err(invalid(
                "the loft has no area: every curve of its sections lies on one straight line with the curve it runs to in the next section; move or turn a section off that line",
            )),
            made => made,
        }
    }

    /// The shared contact-piece skin for the whole-height bounded turn, and the curves each of its
    /// faces is skinned from as [`lofted`] gives them: by their columns, on every piece. SMLib's own
    /// check accepts it, as [`lofted`]'s sheet.
    pub(super) fn lofted_contacts(
        stations: &crate::loft_rails::RailedRows,
        leaves: [solidcore_ops::sweep::LoftLeave; 2],
        homogeneous_spacing: bool,
    ) -> Result<(Brep, Option<Vec<Vec<usize>>>)> {
        let rows: Vec<Vec<_>> = stations.curves.iter().map(|row| row.iter().map(crate::loft_rails::loft_curve).collect()).collect();
        let how =
            solidcore_ops::sweep::railed::RailLoft { cap: false, homogeneous_spacing, ..solidcore_ops::sweep::railed::RailLoft::relative(1e-4) };
        let ops = |e| crate::body::ops_failure("surface loft", e);
        let (skin, columns) =
            crate::watch::under_stop(|| solidcore_ops::sweep::railed::skin_rail_stations(&rows, &stations.contacts, &how, leaves)).map_err(ops)?;
        let (record, _) = skin.to_record().map_err(ops)?;
        Ok((sound_sheet(record)?, columns))
    }

    /// The record `r` of a surface loft's sheet, refused where SMLib's own check finds it unsound.
    fn sound_sheet(r: Brep) -> Result<Brep> {
        let check = SmBrep::from_record(&r, true).and_then(|b| b.check(CheckLevel::All)).map_err(sm("surface loft"))?;
        if !check.is_valid() {
            return Err(failed(format!("SMLib surface loft: SMLib's check refuses the result: {check}")));
        }
        Ok(r)
    }

    /// Whether every strip of the sheet [`lofted`] skins through its rows `sections` has no area
    /// ([`strip_without_area`]).
    fn no_strip_with_area(sections: &[Vec<solidcraft_geom::bspline::CurveN<4>>]) -> Result<bool> {
        for k in 0..sections.first().map_or(0, Vec::len) {
            let column: Vec<_> = sections.iter().map(|s| s.get(k).cloned().into_iter().collect()).collect();
            if strip_without_area(&column)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// [`lofted`] with its rows spaced as `homogeneous_spacing` says.
    fn lofted_spaced(
        sections: &[Vec<solidcraft_geom::bspline::CurveN<4>>],
        leaves: [solidcore_ops::sweep::LoftLeave; 2],
        reversed: bool,
        homogeneous_spacing: bool,
    ) -> Result<(Brep, Option<Vec<Vec<usize>>>)> {
        let (curves, degree) = sheet_skin(sections);
        let ops = |e: solidcore_ops::Error| failed(format!("surface loft: {e}"));
        let (body, sources) = crate::watch::under_stop(|| solidcore_ops::sweep::loft_sheet_leaving(&curves, degree, leaves, homogeneous_spacing))
            .map_err(|e| crate::loft_shape::leave_refused(&e, reversed).unwrap_or_else(|| ops(e)))?;
        let (r, _) = body.to_record().map_err(ops)?;
        Ok((sound_sheet(r)?, sources))
    }
}

/// The slab between offsets `lo` and `hi` of the part of face `face` of `body` under the
/// `regions`' boxes (on the sketch `plane`, run through the body) on the side picked at `at`, so
/// a pole elsewhere on a freeform face is not offset (#21347). The inner answer says why there is
/// no such slab, for the emboss to refuse or to offset the whole face instead.
///
/// # Errors
/// A refusal, as an emboss's, where a profile cannot be boxed; the kernel's, cutting out the part
/// under the boxes or offsetting it.
pub fn emboss_slab_under(
    body: &Body,
    face: usize,
    at: Vec3,
    plane: &Plane,
    regions: &[Region2],
    lo: f64,
    hi: f64,
) -> Result<std::result::Result<Body, NoCroppedSlab>> {
    use solidcore_record::Loop2;
    let reach = hi - lo;
    let mut outlines = Vec::new();
    for r in regions {
        let points: Vec<[f64; 2]> = r.outer.polyline(1e-4).iter().map(|p| [p.x, p.y]).collect();
        outlines.push(solidcore_ops::emboss::patch_outline(&points, reach).ok_or_else(|| invalid("emboss: invalid profiles"))?);
    }
    let boxes: Vec<Region2> = outlines.iter().map(|o| Region2 { outer: Loop2::polygon(&o.map(|[x, y]| Vec2::new(x, y))), holes: vec![] }).collect();
    let bounds = body.exact_bounds()?;
    let (o, n) = (plane.origin, plane.normal());
    let heights = [bounds.min.x, bounds.max.x]
        .into_iter()
        .flat_map(|x| [bounds.min.y, bounds.max.y].into_iter().flat_map(move |y| [bounds.min.z, bounds.max.z].map(|z| Vec3::new(x, y, z))))
        .map(|p| cad_geom::vector::distance_along([p.x, p.y, p.z], [o.x, o.y, o.z], [n.x, n.y, n.z]));
    let (h0, h1) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
    let hull = crate::prism::extrude_planar_regions(plane, &boxes, h0 - reach, h1 + reach)?;
    let Some(crop) = crate::ops::boolean(body, &hull, crate::BoolOp::Intersect)? else { return Ok(Err(NoCroppedSlab::NoPiece)) };
    let found = solidcore_ops::emboss::pieces_of(body.record(), face, crop.record()).map_err(|e| failed(format!("emboss: {e}")))?;
    let a3 = |v: Vec3| [v.x, v.y, v.z];
    let inside: Vec<[f64; 3]> = found.iter().map(|(_, p)| *p).collect();
    let faces: Vec<usize> = found.iter().map(|(f, _)| *f).collect();
    let group = solidcore_ops::emboss::joined_groups(crop.record(), &faces);
    let mut distance = Vec::new();
    for f in &faces {
        let hit = crate::distance::point_closest(at, &crop, crate::Members::Faces(&[*f]))?.ok_or_else(|| invalid("emboss: selected face"))?;
        distance.push(hit.distance);
    }
    let tol = body.record().tolerance.max(crop.record().tolerance);
    let frame = [a3(plane.origin), a3(plane.x), a3(plane.y)];
    let Some(picked) = solidcore_ops::emboss::picked_pieces(frame, &outlines, &inside, &group, &distance, tol) else {
        return Ok(Err(NoCroppedSlab::TwoSides));
    };
    let pieces: Vec<usize> = picked.iter().filter_map(|&i| found.get(i).map(|(f, _)| *f)).collect();
    if pieces.is_empty() {
        return Ok(Err(NoCroppedSlab::NoPiece));
    }
    if solidcore_ops::emboss::reaches_pole(crop.record(), &pieces).map_err(|e| failed(format!("emboss: {e}")))? {
        return Ok(Err(NoCroppedSlab::Pole));
    }
    let sheet = offset_faces(&crop, &pieces, lo, (body.size() * 1e-7).max(1e-7))?;
    let slabs = sheet.lumps()?.iter().map(|s| thicken(s, hi - lo, false)).collect::<Result<Vec<_>>>()?;
    Ok(crate::ops::join_pieces(slabs)?.ok_or(NoCroppedSlab::NoPiece))
}

/// The same body with its edges listed the other way round, its loops naming each by its new place.
#[cfg(test)]
pub(crate) fn list_edges_backwards(record: &mut Brep) {
    let last = u32::try_from(record.edges.len().saturating_sub(1)).unwrap_or(u32::MAX);
    record.edges.reverse();
    for l in record.faces.iter_mut().flat_map(|f| f.loops.iter_mut()) {
        if let b::Loop::Edges { edges } = l {
            edges.iter_mut().for_each(|used| used.edge = last - used.edge);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smooth_edges::{closes_smoothly, runs_down_its_face};
    use crate::{box_solid, cylinder, measure, trim};
    use cad_geom::det::DetMath;
    use solidcore_ops::eval_surface::ExactSurface;
    use solidcore_record::Loop2;

    /// A cancel, or work that ran out of its allowance, while a loft is cut at its sections is a
    /// stop, passed on by the caller, not a refusal of the loft; what the cut refuses is invalid.
    #[test]
    fn a_cancelled_cut_at_a_lofts_sections_is_a_stop() {
        assert!(matches!(relimit_failure(solidcore_ops::Error::Cancelled), KernelError::Stopped(_)));
        assert!(matches!(relimit_failure(solidcore_ops::Error::Unsupported("why")), KernelError::Invalid(_)));
        assert!(matches!(relimit_failure(solidcore_ops::Error::Argument), KernelError::Invalid(_)));
    }

    /// A curve drawn 0.0009 mm past the end of the one before it is lofted from that end. A point on
    /// it is still named by its place on the curve as drawn: at the fraction given for it, the drawn
    /// curve is at the point shown. Both ways: the middle of the drawn curve is (15.00045, 0, 0).
    #[test]
    fn a_connector_point_after_a_small_gap_is_named_on_the_curve_as_drawn() {
        let line = |a: f64, b: f64, z: f64| crate::PointPiece::Polyline(vec![Vec3::new(a, 0.0, z), Vec3::new(b, 0.0, z)]);
        let section = |from: f64, z: f64| SpaceLoftSection::Space(crate::PointPath { pieces: vec![line(0.0, 10.0, z), line(from, 20.0, z)] });
        let both = [section(10.0009, 0.0), section(10.0, 20.0)];
        let joins = [vec![], vec![]];
        for (k, x) in [(1, 15.0), (0, 15.00045)] {
            let pair = loft_space_paired(&both, &joins, &[], (k, 1, 0.5), false).unwrap().unwrap();
            let [low, high] = pair.as_slice() else { panic!("{pair:?}") };
            assert_eq!((low.piece, high.piece), (1, 1));
            assert!((low.at.x - x).abs() < 1e-9 && (high.at.x - x).abs() < 1e-9, "{pair:?}");
            assert!((10.0009 + (20.0 - 10.0009) * low.fraction - x).abs() < 1e-9, "{pair:?}");
            assert!((10.0 + 10.0 * high.fraction - x).abs() < 1e-9, "{pair:?}");
        }
    }

    /// The same where the gap runs across the curve: the drawn curve starts 0.0009 mm beside the
    /// end before it and is only 0.02 mm long. The fraction asked for comes back as it was, and the
    /// other section's names the same pair when it is asked for in turn.
    #[test]
    fn a_connector_point_after_a_gap_across_the_curve_comes_back_as_asked() {
        let line = |a: (f64, f64), b: (f64, f64), z: f64| crate::PointPiece::Polyline(vec![Vec3::new(a.0, a.1, z), Vec3::new(b.0, b.1, z)]);
        let section = |y: f64, z: f64| {
            SpaceLoftSection::Space(crate::PointPath { pieces: vec![line((0.0, 0.0), (10.0, 0.0), z), line((10.0, y), (10.02, 0.0), z)] })
        };
        let both = [section(0.0009, 0.0), section(0.0, 20.0)];
        let joins = [vec![], vec![]];
        for k in [0, 1] {
            for asked in [0.0, 0.1, 0.25, 0.5, 0.9, 1.0] {
                let pair = loft_space_paired(&both, &joins, &[], (k, 1, asked), false).unwrap().unwrap();
                assert_eq!((pair[k].piece, pair[k].fraction), (1, asked), "{pair:?}");
                let back = loft_space_paired(&both, &joins, &[], (1 - k, pair[1 - k].piece, pair[1 - k].fraction), false).unwrap().unwrap();
                assert_eq!(back[k].piece, 1, "{back:?}");
                assert!((back[k].fraction - asked).abs() < 1e-6, "{asked}: {pair:?} {back:?}");
            }
        }
    }

    /// A pick skips the edges whose box is too far, and takes the same edge at the same distance as
    /// measuring every edge does: on a rod with a cross hole (circles, lines and splines), at points
    /// on each edge, beside it, at its ends, and out of reach of all of them.
    #[test]
    fn a_pick_that_skips_far_edges_takes_the_edge_that_measuring_all_of_them_gives() {
        let rod = cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 60.0).unwrap();
        let drill = cylinder(Vec3::new(-20.0, 0.7, 30.0), Vec3::new(1.0, 0.0, 0.0), 3.0, 40.0).unwrap();
        let body = crate::boolean(&rod, &drill, crate::BoolOp::Cut).unwrap().unwrap();
        let (record, reach) = (body.record(), body.size() * 0.05 + 1e-6);
        let on = reach * 2e-8 + 1e-9;
        let every = |p: Vec3, rims: Option<&Brep>| {
            let mut best: Option<NearEdge> = None;
            for (index, e) in record.edges.iter().enumerate() {
                let Some((distance, inside)) = edge_from_point(e, p, on) else { continue };
                let found = NearEdge { distance, inside, index };
                if best.as_ref().is_none_or(|b| found.comes_before(b, on, rims)) {
                    best = Some(found);
                }
            }
            best.filter(|b| b.distance <= reach).map(|b| (b.distance, b.index))
        };
        let mut found = 0;
        for e in &record.edges {
            let c = ExactCurve::read(e.parameters()).unwrap();
            for u in [0.0, 0.001, 0.2, 0.5, 0.9, 1.0] {
                let q = c.point(e.interval[0] + (e.interval[1] - e.interval[0]) * u).unwrap();
                for off in [0.0, 1e-4, 0.5, 2.0, 1000.0] {
                    let p = q + Vec3::new(0.6, -0.48, 0.64) * off;
                    let got = nearest_record_edge(record, p, reach);
                    assert_eq!(got, every(p, None), "{p:?}");
                    assert_eq!(nearest_rim_edge(record, p, reach), every(p, Some(record)), "{p:?}");
                    found += usize::from(got.is_some());
                }
            }
        }
        assert!(found >= 12 * record.edges.len(), "{found} picks of {} edges", record.edges.len());
        assert_eq!(nearest_record_edge(record, Vec3::new(1000.0, 0.0, 0.0), reach), None);
    }

    /// Where a seam ends on a rim, both are at no distance: the pick takes the rim, whichever comes
    /// first in the body's list (#41013). On a cone, a turned vase of three
    /// cones, a cylinder and a ball cut flat at both ends, and on a tube open at both ends, whose rims have one face.
    /// Off the rim along the seam, the seam is nearer and is taken.
    #[test]
    fn a_pick_where_a_seam_meets_a_rim_takes_the_rim() {
        let (o, z) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let turned = |pts: &[[f64; 2]]| crate::build::revolve_about_axis(o, -z, pts).pop().unwrap();
        let cone = turned(&[[0.0, 0.0], [13.685, 0.0], [6.883555, 20.722], [0.0, 20.722]]);
        let vase = turned(&[[0.0, 0.0], [8.0, 0.0], [12.0, 9.0], [5.0, 20.0], [7.0, 24.0], [0.0, 24.0]]);
        let post = cylinder(o, z, 5.0, 10.0).unwrap();
        let ball = crate::sphere(o, 10.0).unwrap();
        let slab = cylinder(Vec3::new(0.0, 0.0, -6.0), z, 30.0, 14.0).unwrap();
        let ball = crate::boolean(&ball, &slab, crate::BoolOp::Intersect).unwrap().unwrap();
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU }];
        let tube = crate::extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        for (name, body) in [("cone", cone), ("vase", vase), ("cylinder", post), ("ball", ball), ("tube", tube)] {
            let reach = body.size() * 0.05 + 1e-6;
            let mut record = crate::native::brep_record(&body).unwrap();
            let seams: Vec<[Vec3; 3]> = record
                .edges
                .iter()
                .enumerate()
                .filter(|(i, _)| runs_down_its_face(&record, *i))
                .map(|(_, e)| {
                    let c = ExactCurve::read(e.parameters()).unwrap();
                    let [a, b] = e.interval;
                    [a, b, 0.5 * (a + b)].map(|t| c.point(t).unwrap())
                })
                .collect();
            assert_eq!(seams.len(), if name == "vase" { 3 } else { 1 }, "{name}");
            for _ in 0..2 {
                for [a, b, middle] in &seams {
                    let taken = |p: Vec3| nearest_rim_edge(&record, p, reach).unwrap().1;
                    for end in [a, b] {
                        let rim = taken(*end);
                        assert!(!closes_smoothly(&record, rim), "{name} at {end:?}: {:?}", record.edges.get(rim));
                    }
                    assert!(closes_smoothly(&record, taken(*middle)), "{name}");
                }
                list_edges_backwards(&mut record);
            }
        }
    }

    /// The side of an extruded closed curve is one face that meets itself at an upright edge, 10 high.
    /// The curve is a quartic from (0, 0) round (12, 0) and back, leaving along (0, -1) and coming back
    /// along (-x, -5): it turns by atan(x / 5) at (0, 0). Smooth, or off by 0.23 degrees, the upright edge is a
    /// seam and the pick at its ends takes the outline. A corner of 1.15 degrees, 45 degrees or the drop's 90 is
    /// a real edge: there the pick takes the first of the edges, as between any others, whatever their order.
    #[test]
    fn a_sharp_edge_between_a_face_and_itself_is_picked_as_any_other_edge() {
        for (x, corner) in [(0.0, false), (0.02, false), (0.1, true), (5.0, true), (f64::INFINITY, true)] {
            let last = if x.is_finite() { Vec2::new(x, 5.0) } else { Vec2::new(5.0, 0.0) };
            let mut p = [Vec2::new(0.0, 0.0); solidcore_record::MAX_BEZIER_CTRL];
            for (slot, q) in p.iter_mut().zip([Vec2::new(0.0, 0.0), Vec2::new(0.0, -5.0), Vec2::new(12.0, 0.0), last, Vec2::new(0.0, 0.0)]) {
                *slot = q;
            }
            let outline = Region2 { outer: solidcore_record::Loop2 { segs: vec![Seg2::Bezier { n: 4, p }] }, holes: Vec::new() };
            let body = crate::build::extrude(&Plane::XY, &[outline], 0.0, 10.0).unwrap().pop().unwrap();
            let reach = body.size() * 0.05 + 1e-6;
            let mut record = crate::native::brep_record(&body).unwrap();
            for _ in 0..2 {
                let own: Vec<usize> = (0..record.edges.len())
                    .filter(|&i| matches!(record.edges.get(i).map(|e| e.uses.as_slice()), Some([a, b]) if a.face == b.face))
                    .collect();
                let [upright] = own.as_slice() else { panic!("{x}: {own:?}") };
                assert_eq!(closes_smoothly(&record, *upright), !corner, "{x}");
                assert_eq!(runs_down_its_face(&record, *upright), !corner, "{x}");
                for z in [0.0, 10.0] {
                    let at = Vec3::new(0.0, 0.0, z);
                    let first = |seam: bool| {
                        let there = |i: &usize| record.edges.get(*i).and_then(|e| edge_from_point(e, at, 1e-9)).is_some_and(|(d, _)| d < 1e-9);
                        (0..record.edges.len()).filter(there).find(|i| seam || i != upright)
                    };
                    let taken = nearest_rim_edge(&record, at, reach).map(|(_, i)| i);
                    assert!(taken.is_some());
                    assert_eq!(taken, first(corner), "{x} at {z}");
                }
                assert_eq!(nearest_rim_edge(&record, Vec3::new(0.0, 0.0, 5.0), reach).map(|(_, i)| i), Some(*upright), "{x}");
                list_edges_backwards(&mut record);
            }
        }
    }

    /// The nearest parameter is the same, bit for bit, as the search that measured each sample
    /// again at every comparison gave, which measured twice the curve points (T-7072): a spline of
    /// many spans, searched from eight samples a span, at points on, off and past it.
    #[test]
    fn nearest_parameter_finds_the_point_the_pairwise_search_found() {
        fn pairwise(c: &ExactCurve, [a, b]: [f64; 2], p: Vec3, samples: usize) -> Option<(f64, f64)> {
            let dist = |t: f64| c.point(t).map_or(f64::INFINITY, |q| q.dist(p));
            let at = |k: usize| a + (b - a) * k as f64 / samples as f64;
            let best = (0..=samples).min_by(|&i, &j| dist(at(i)).total_cmp(&dist(at(j))))?;
            let (mut lo, mut hi) = (at(best.saturating_sub(1)), at((best + 1).min(samples)));
            let ratio = 0.5 * (5f64.sqrt() - 1.0);
            for _ in 0..80 {
                let (x, y) = (hi - ratio * (hi - lo), lo + ratio * (hi - lo));
                if dist(x) < dist(y) {
                    hi = y;
                } else {
                    lo = x;
                }
            }
            let t = 0.5 * (lo + hi);
            (t > a && t < b).then(|| (t, dist(t)))
        }
        let spans = 40;
        let count = spans + 3;
        let points: Vec<[f64; 3]> = (0..count).map(|i| [i as f64, ((i * 7) % 5) as f64 - 2.0, (i % 3) as f64]).collect();
        let mut knots = vec![0.0; 4];
        knots.extend((1..spans).map(|i| i as f64 / spans as f64));
        knots.extend([1.0; 4]);
        let c = ExactCurve::read(&solidcore_record::brep::Curve::Spline { knots, points }).unwrap();
        for p in [Vec3::new(10.0, 0.0, 1.0), Vec3::new(20.3, 7.0, -2.0), Vec3::new(-5.0, 0.0, 0.0), Vec3::new(30.0, -4.0, 2.0)] {
            for samples in [1, 64, 8 * spans] {
                let (now, then) = (nearest_parameter_in(&c, [0.0, 1.0], p, samples), pairwise(&c, [0.0, 1.0], p, samples));
                assert_eq!(now.map(|(t, d)| (t.to_bits(), d.to_bits())), then.map(|(t, d)| (t.to_bits(), d.to_bits())), "{p:?} {samples}");
            }
        }
    }

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs().max(1e-9)
    }

    /// A stop or cancel in the joined offset (#32959) is passed on as a stop, never turned into
    /// faces moved apart with a note: SMLib's cancel of the joined construction, and a stop met
    /// grouping the faces or putting the components together. Any other error is a note with its
    /// words.
    #[test]
    fn a_stop_in_the_joined_offset_is_passed_on_not_kept_apart() {
        use solidcore_record::{Plane, Seg2, Vec2};
        let words = "SMLib offset: cancelled".to_owned();
        assert_eq!(unless_stopped(KernelError::Stopped(words.clone())).unwrap_err(), KernelError::Stopped(words));
        let note = unless_stopped(KernelError::Failed("x".into())).unwrap();
        assert_eq!((note.defect.as_str(), note.cause.as_deref()), (OffsetKeptApart::JOIN_FAILED, Some("the operation failed: x")));
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let l = vec![Seg2::Line { a: Vec2::new(0.0, 50.0), b: Vec2::new(0.0, 0.0) }, Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(80.0, 0.0) }];
        let l = extrude_sheet(&plane, &[l], 0.0, 40.0).unwrap();
        let one = Parts::of(l.record(), &[(0, false), (1, false)]).unwrap().canonical().unwrap();
        let stopped = imp::not_joined(solidcraft_smlib::Error::Cancelled("offset"), None, &one, &[0, 1]);
        assert!(matches!(stopped, Err(KernelError::Stopped(_))));
        let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        assert!(matches!(apart_after(KernelError::Stopped("stopped".into()), &body, &[0], 1.0, 0.01), Err(KernelError::Stopped(_))));
    }

    /// The fallback after a failed stitch of moved faces (#34218) keeps main's refusal where it
    /// has nothing to offer: a stop or cancel passes on as a stop, and faces in one component (a
    /// box's top alone, or its top and a side sharing an edge) give the stitch's own error back,
    /// never another try. Faces in two components that each stitch (a 10 cube's top and bottom
    /// by 1, which the stitch takes anyway) come out side by side: 2 faces, 2 shells, the two
    /// 10 × 10 squares moved out to z = 11 and z = −1, 2 · 100 = 200 mm².
    #[test]
    fn a_failed_stitch_regroups_only_faces_in_two_components() {
        let body = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let at = |p: Vec3| nearest_face(&body, p).unwrap();
        let (top, bottom, side) = (at(Vec3::new(5.0, 5.0, 10.0)), at(Vec3::new(5.0, 5.0, 0.0)), at(Vec3::new(5.0, 0.0, 5.0)));
        let stitch = || KernelError::Failed("SMLib stitch: SMLib failed (status 1001)".into());
        assert!(matches!(components_apart(KernelError::Stopped("stopped".into()), &body, &[top, bottom], 1.0, 0.01), Err(KernelError::Stopped(_))));
        assert_eq!(components_apart(stitch(), &body, &[top], 1.0, 0.01).unwrap_err(), stitch());
        assert_eq!(components_apart(stitch(), &body, &[top, side], 1.0, 0.01).unwrap_err(), stitch());
        let apart = components_apart(stitch(), &body, &[top, bottom], 1.0, 0.01).unwrap();
        assert_eq!((apart.face_count(), apart.shell_count()), (2, 2));
        let m = crate::measure(&apart).unwrap();
        assert!((m.area - 200.0).abs() < 1e-9 && (m.bbox.min.z + 1.0).abs() < 1e-9 && (m.bbox.max.z - 11.0).abs() < 1e-9, "{m:?}");
    }

    /// kernel-api's morph options are a copy of solidcore's: the default the app builds (every
    /// field, a 1e-2 mm tolerance, scale 1, no flips, normal projection, normal-to-normal map, the
    /// whole body) is the one solidcore-ops defaults to, so a Morph saved without options runs the
    /// same call it did when the app named solidcore's type.
    #[test]
    fn morph_options_default_is_solidcores() {
        let api = MorphOptions::default();
        assert_eq!(ops_morph(&api), solidcore_ops::morph::MorphOptions::default());
        let pinned = MorphOptions {
            projection: MorphProjection::Normal,
            map_mode: MorphMapMode::NormalToNormal,
            scale: 1.0,
            flip_u: false,
            flip_v: false,
            swap_uv: false,
            tolerance: 1e-2,
            faces: None,
        };
        assert_eq!(api, pinned);
    }

    /// A T-junction vertex at an edge's knot cuts the edge exactly at the knot; two vertices
    /// apart that both snap to one knot keep their own parameters, so the edge is cut twice and
    /// both sheets sew there, not once with one junction left open (#27981).
    #[test]
    fn t_junctions_snap_to_a_knot_only_when_alone_there() {
        assert_eq!(cut_parameters(&[(0.4999999, 0.5)]), vec![0.5]);
        assert_eq!(cut_parameters(&[(0.25, 0.25), (0.4999999, 0.5)]), vec![0.25, 0.5]);
        assert_eq!(cut_parameters(&[(0.4999999, 0.5), (0.5000001, 0.5)]), vec![0.4999999, 0.5000001]);
        // A vertex exactly on the knot keeps it, beside another snapped there.
        assert_eq!(cut_parameters(&[(0.5, 0.5), (0.5000001, 0.5)]), vec![0.5, 0.5000001]);
    }

    /// The vertices looked up near each edge give the splits that measuring every vertex gives,
    /// in the same order: on straight edges (three sheets along a longer one's side), on an arc
    /// (two half discs in a round hole) and with the sheets standing in each plane. A cancel stops
    /// the search.
    #[test]
    fn vertices_near_an_edge_split_it_as_all_of_them_do() {
        use std::f64::consts::PI;
        struct Cancelled;
        impl crate::watch::Watch for Cancelled {
            fn cancelled(&self) -> bool {
                true
            }
            fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
        }
        let rect =
            |x: [f64; 2], y: [f64; 2]| Loop2::polygon(&[Vec2::new(x[0], y[0]), Vec2::new(x[1], y[0]), Vec2::new(x[1], y[1]), Vec2::new(x[0], y[1])]);
        let center = Vec2::new(15.0, 5.0);
        let half = |start: f64| {
            let end = |angle: f64| center + Vec2::new(angle.det_cos(), angle.det_sin()) * 3.0;
            Loop2 { segs: vec![Seg2::Arc { center, radius: 3.0, start, sweep: PI }, Seg2::Line { a: end(start + PI), b: end(start) }] }
        };
        for plane in [Plane::XY, Plane::XZ, Plane::YZ] {
            let mut regions = vec![Region2 { outer: rect([0.0, 30.0], [0.0, 10.0]), holes: vec![Loop2::circle_from(center, 3.0, 0.5)] }];
            regions.extend([[0.0, 8.0], [8.0, 19.0], [19.0, 30.0]].map(|x| Region2 { outer: rect(x, [10.0, 14.0]), holes: vec![] }));
            regions.extend([1.0, 1.0 + PI].map(|start| Region2 { outer: half(start), holes: vec![] }));
            let bodies: Vec<Body> = regions.iter().map(|region| crate::patch_region(&plane, region).unwrap()).collect();
            let records: Vec<&Brep> = bodies.iter().map(|body| body.record()).collect();
            let (parts, offsets) = Parts::joined(&records).unwrap();
            let split = |lookup| without_t_junctions_noted(parts.canonical().unwrap(), &offsets, 1e-6, lookup);
            let ((near, near_noted), (all, all_noted)) = (split(Lookup::Near).unwrap(), split(Lookup::All).unwrap());
            // Two sheets end at each of two places on the long side and of two on the circle, and
            // the circle's own start lies on a half disc's arc.
            assert!(near_noted.len() >= 9, "{near_noted:?}");
            assert_eq!(near_noted, all_noted);
            assert_eq!(near.brep, all.brep);
            assert_eq!((near.faces, near.edges), (all.faces, all.edges));
            let stopped = crate::watch::watching(std::sync::Arc::new(Cancelled), || split(Lookup::Near).map(|_| ()));
            assert!(matches!(&stopped, Err(KernelError::Failed(why)) if why.contains("cancelled")), "{stopped:?}");
        }
    }

    /// The record a part came from is the last one that begins at or before it: records without a
    /// part of that kind begin where the next one does, and own none.
    #[test]
    fn a_part_belongs_to_the_last_record_that_begins_at_or_before_it() {
        let offsets: Offsets = vec![[0, 0, 0], [1, 4, 4], [1, 4, 4], [3, 4, 9], [4, 10, 12]];
        for kind in 0..3 {
            for part in 0..15 {
                let k = offsets.iter().rposition(|o| o[kind] <= part).unwrap();
                assert_eq!(owner(&offsets, part, kind), Some((k, part - offsets[k][kind])));
            }
        }
        assert_eq!(owner(&Vec::new(), 0, 0), None);
    }

    /// Morph's kernel call runs under `Contract::Closed`: the result is tested by topology alone
    /// and no proof is made. A block morphed from a square sheet on z = 0 onto the same square at
    /// z = 5 is the body the proved contract gives, record for record.
    #[test]
    fn a_morph_under_closed_gives_the_proved_body() {
        use solidcore_ops::Contract::{Closed, Proved};
        use solidcore_ops::morph::{MorphOptions, morph_by_surface_with};
        let sheet_at = |z: f64| {
            let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]);
            crate::patch_region(&Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY }, &Region2 { outer: square, holes: vec![] }).unwrap()
        };
        let block = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let (low, high) = (sheet_at(0.0), sheet_at(5.0));
        let options = MorphOptions { tolerance: 0.05, ..Default::default() };
        let morph = |contract| morph_by_surface_with(block.record(), low.record(), 0, high.record(), 0, &options, contract).unwrap();
        let closed = morph(Closed);
        assert_eq!(closed, morph(Proved));
        assert!(crate::Body::from_record(closed).unwrap().volume_at(1e-8).unwrap() > 199.0);
    }

    /// The carried-fault stitch of #28680: a patch whose boundary spline ends in a cusp of
    /// radius ~1e-10 (SMLib's `Bad CurveCusp`) sews to a neighbour, though
    /// the result's own check refuses for the fault the operands carried in.
    #[test]
    fn stitch_takes_its_operands_curve_faults() {
        use crate::validation::{Validation, check_kept, validating};
        use solidcraft_smlib::{Brep as SmBrep, CheckLevel};

        let bad_side = |plane: &Plane, up: bool| {
            // A cubic whose last two control points are 1e-7 apart: its end's radius of curvature
            // is ~1e-10, SMLib's `Test #14` (3D) and `Test #13` (its pcurve, the same shape in
            // the plane) refuse it, and the fault survives the import as the curve itself does.
            let (start, cusp) = if up { (10.0, 10.0 + 1e-7) } else { (0.0, 1e-7) };
            let cubic = Seg2::Cubic { p0: Vec2::new(10.0, start), p1: Vec2::new(5.0, start), p2: Vec2::new(0.0, start), p3: Vec2::new(0.0, cusp) };
            let rest = if up {
                vec![
                    Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
                    cubic,
                    Seg2::Line { a: Vec2::new(0.0, cusp), b: Vec2::new(0.0, 0.0) },
                ]
            } else {
                vec![
                    cubic,
                    Seg2::Line { a: Vec2::new(0.0, cusp), b: Vec2::new(0.0, -10.0) },
                    Seg2::Line { a: Vec2::new(0.0, -10.0), b: Vec2::new(10.0, -10.0) },
                    Seg2::Line { a: Vec2::new(10.0, -10.0), b: Vec2::new(10.0, 0.0) },
                ]
            };
            patch_region(plane, &Region2 { outer: Loop2 { segs: rest }, holes: vec![] }).unwrap()
        };
        let bad = bad_side(&Plane::XY, true);
        let side = bad_side(&Plane { origin: Vec3::new(0.0, 10.0, 0.0), ..Plane::XZ }, false);
        // The operands carry the fault in: both patches hold the bad curve, each check refusing
        // its near-kink warnings.
        let bad_check = SmBrep::from_record(bad.record(), false).unwrap().check(CheckLevel::All).unwrap();
        assert!(bad_check.text.contains("Bad CurveCusp"), "{bad_check}");
        let side_check = SmBrep::from_record(side.record(), false).unwrap().check(CheckLevel::All).unwrap();
        assert!(side_check.text.contains("Bad CurveCusp"), "{side_check}");
        // Under each mode the stitch takes the result the fault was carried into.
        for mode in [Validation::Off, Validation::EachFeature, Validation::EachStep] {
            let sewn = validating(mode, || stitch(&[&bad, &side], 1e-6)).0.unwrap();
            assert_eq!(sewn.face_count(), 2, "{mode:?}");
            // The fault is still there, carried: the sewn body's own check refuses it, so a
            // later feature that changes the curve must heal or refuse it as its own.
            let check = SmBrep::from_record(sewn.record(), true).unwrap().check(CheckLevel::All).unwrap();
            assert!(check.text.contains("Bad CurveCusp"), "{check}");
            // Under the mode that leaves a kept body's check to the feature's end, that check
            // takes it too: the verdict sees the operands the stitch carried the fault in on.
            if mode == Validation::EachFeature {
                validating(mode, || check_kept(&sewn)).0.unwrap();
            }
        }
    }

    #[test]
    fn stitch_retains_exact_history_when_import_changes_loop_starts() {
        let source = box_solid(Vec3::new(-1.0, -1.0, -2.0), Vec3::new(1.0, 1.0, 0.0)).unwrap();
        let mut record = source.record().clone();
        for face in &mut record.faces {
            for boundary in &mut face.loops {
                if let b::Loop::Edges { edges } = boundary {
                    edges.rotate_left(1);
                }
            }
        }
        // A changed first use also changes canonical edge/vertex visitation.
        // Renumber the complete record before passing it to the native import.
        let record = record.canonical().unwrap().brep;
        Body::from_record(record.clone()).expect("rotated loops form a valid canonical source");
        let (sewn, history) = imp::stitched(&record, &[], 1e-6, Sew::Construction, None).unwrap();
        let history = history.expect("cyclic loop starts preserve verified topology correspondence");
        history.check_counts((sewn.face_count(), sewn.edge_count()), &[(record.faces.len(), record.edges.len())]).unwrap();
        assert_eq!(sewn.face_count(), record.faces.len());
        assert_eq!(sewn.edge_count(), record.edges.len());
        assert!(history.faces.iter().all(|face| matches!(face.origins.as_slice(), [FaceOrigin::Face { operand: 0, .. }])));
        assert!(history.edges.iter().all(|edge| !edge.origins.is_empty()));
        assert!(sewn.validity().is_empty());
        assert!((measure(&sewn).unwrap().volume - 8.0).abs() < 1e-8);
    }

    /// Walls swept from an open line, an open arc and a closed square: areas are length × height,
    /// no caps, and stitching two patches onto the square's walls closes the box.
    #[test]
    fn extrude_sheet_of_open_and_closed_chains() {
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let s = extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, 5.0).unwrap();
        assert!(s.is_surface() && s.face_count() == 1);
        assert!(rel(measure(&s).unwrap().area, 50.0) < 1e-9);
        // A quarter arc of radius 4, swept from -1 to 2: area r θ h.
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 4.0, start: 0.0, sweep: std::f64::consts::FRAC_PI_2 }];
        let a = measure(&extrude_sheet(&Plane::XY, &[arc], 2.0, -1.0).unwrap()).unwrap().area;
        let want = 4.0 * std::f64::consts::FRAC_PI_2 * 3.0;
        assert!(rel(a, want) < 1e-3, "{a} vs {want}"); // (measured on meshes)
        // A line then a line back up: one chain, two faces.
        let bent = vec![line[0], Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 6.0) }];
        assert_eq!(extrude_sheet(&Plane::XY, &[bent], 0.0, 1.0).unwrap().face_count(), 2);
        // A closed square: four walls, open at both ends; with a patch on each end, a solid box.
        let sq = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let walls = extrude_sheet(&Plane::XY, std::slice::from_ref(&sq.outer.segs), 0.0, 4.0).unwrap();
        assert!(walls.is_surface() && walls.face_count() == 4);
        assert!(rel(measure(&walls).unwrap().area, 160.0) < 1e-9);
        let (bottom, top) = (patch_region(&Plane::XY, &sq).unwrap(), patch_region(&Plane::XY.offset(4.0), &sq).unwrap());
        let closed = stitch(&[&walls, &bottom, &top], 1e-6).unwrap();
        assert!(!closed.is_surface());
        assert!(rel(measure(&closed).unwrap().volume, 400.0) < 1e-9);
    }

    /// Tapered sheets against their closed forms. A square of side a leaning out by α over a
    /// height h: four trapezoids between sides a and a + 2 h tan α, each h / cos α tall along the
    /// slope, so 4 (a + h tan α) h / cos α. A circle: a cone's frustum, π (r + r′) h / cos α with
    /// r′ = r + h tan α. A profile with a hole: its hole's wall leans the other way, as on
    /// [`crate::extrude_tapered`]'s solid, whose area less its two caps the walls have. The loop
    /// at the start is the profile as drawn, whichever way the sheet goes from there.
    #[test]
    fn extrude_sheet_tapered_walls_have_their_closed_form_areas() {
        use std::f64::consts::PI;
        let corner = [crate::DraftCorner::default()];
        let sq = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![],
        };
        let (h, alpha) = (10.0, 10f64.to_radians());
        let grow = h * alpha.det_tan();
        let walls = extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&sq), &corner, 0.0, h, alpha).unwrap();
        assert!(walls.is_surface() && walls.face_count() == 4);
        assert_eq!(walls.open_edge_count().unwrap(), 8, "open at both ends");
        let m = measure(&walls).unwrap();
        let want = 4.0 * (20.0 + grow) * h / alpha.det_cos();
        assert!(rel(m.area, want) < 1e-9, "{} vs {want}", m.area);
        // The top loop is the square grown by h tan α on every side; the bottom the square drawn.
        assert!((m.bbox.min.x + grow).abs() < 1e-9 && (m.bbox.max.x - 20.0 - grow).abs() < 1e-9, "{:?}", m.bbox);
        assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - h).abs() < 1e-9, "{:?}", m.bbox);
        // A patch on each end closes it into the frustum, h/3 (A + A′ + √(A A′)): the walls
        // face out of the profile.
        let top = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(-grow, -grow),
                Vec2::new(20.0 + grow, -grow),
                Vec2::new(20.0 + grow, 20.0 + grow),
                Vec2::new(-grow, 20.0 + grow),
            ]),
            holes: vec![],
        };
        let closed = stitch(&[&walls, &patch_region(&Plane::XY, &sq).unwrap(), &patch_region(&Plane::XY.offset(h), &top).unwrap()], 1e-6).unwrap();
        assert!(!closed.is_surface());
        let side = 20.0 + 2.0 * grow;
        let volume = h / 3.0 * (400.0 + side * side + 20.0 * side);
        assert!(rel(measure(&closed).unwrap().volume, volume) < 1e-9);
        // Downward from 3 above the plane, leaning in: the square as drawn at 3, smaller at -7.
        let down = measure(&extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&sq), &corner, 3.0, 3.0 - h, -alpha).unwrap()).unwrap();
        let want = 4.0 * (20.0 - grow) * h / alpha.det_cos();
        assert!(rel(down.area, want) < 1e-9, "{} vs {want}", down.area);
        assert!((down.bbox.max.z - 3.0).abs() < 1e-9 && (down.bbox.min.z - 3.0 + h).abs() < 1e-9, "{:?}", down.bbox);
        assert!(down.bbox.min.x.abs() < 1e-9 && (down.bbox.max.x - 20.0).abs() < 1e-9, "widest at the start: {:?}", down.bbox);
        // A circle of radius 5 leaning in by 10° over 10: a cone's frustum.
        let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, 5.0), holes: vec![] };
        let cone = extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&disc), &corner, 0.0, h, -alpha).unwrap();
        assert!(cone.is_surface());
        let m = measure(&cone).unwrap();
        let want = PI * (5.0 + 5.0 - grow) * h / alpha.det_cos();
        assert!(rel(m.area, want) < 1e-3, "{} vs {want}", m.area); // (measured on meshes)
        assert!((m.bbox.max.x - 5.0).abs() < 1e-6, "{:?}", m.bbox);
        // The square with a round hole, 5° outward: the walls of the solid, which is the solid's
        // area less its caps (the ring at the bottom, the grown square less the shrunk hole on top).
        let ring = Region2 { outer: sq.outer.clone(), holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 4.0)] };
        let beta = 5f64.to_radians();
        let g = h * beta.det_tan();
        let sheet = extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&ring), &corner, 0.0, h, beta).unwrap();
        assert!(sheet.is_surface());
        let want = 4.0 * (20.0 + g) * h / beta.det_cos() + PI * (4.0 + 4.0 - g) * h / beta.det_cos();
        let area = measure(&sheet).unwrap().area;
        assert!(rel(area, want) < 1e-3, "{area} vs {want}");
        let solid = measure(&crate::extrude_tapered(&Plane::XY, &ring, h, 1.0, beta, corner[0]).unwrap()).unwrap().area;
        let caps = (400.0 - PI * 16.0) + ((20.0 + 2.0 * g).det_powi(2) - PI * (4.0 - g).det_powi(2));
        assert!(rel(area, solid - caps) < 1e-3, "{area} vs {}", solid - caps);
        // A circle of radius r leaning in by 60° closes at its centre r / tan 60° up, before the
        // far end: the sheet is the cone to that apex, as the solid's is, π r · r / sin 60°.
        let steep = 60f64.to_radians();
        let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, 5.0), holes: vec![] };
        let m = measure(&extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&disc), &corner, 0.0, h, -steep).unwrap()).unwrap();
        let want = PI * 5.0 * 5.0 / steep.det_sin();
        assert!(rel(m.area, want) < 1e-3, "{} vs {want}", m.area);
        assert!((m.bbox.max.z - 5.0 / steep.det_tan()).abs() < 1e-6 && m.bbox.min.z.abs() < 1e-6, "{:?}", m.bbox);
    }

    /// What a tapered sheet refuses: a loop that does not close, a taper of a right angle or
    /// more, no distance, and numbers that are not finite.
    /// One cubic from (0, 0) to (30, 0), bulging up, cut into three Bézier pieces at a third and
    /// two thirds: the spans of one spline.
    fn three_spans() -> [Seg2; 3] {
        let cubic = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(8.0, 12.0), p2: Vec2::new(22.0, 12.0), p3: Vec2::new(30.0, 0.0) };
        let (first, rest) = cubic.split_at(1.0 / 3.0);
        let (second, third) = rest.split_at(0.5);
        [first, second, third]
    }

    /// The profile segments each face of `body` is swept from.
    fn faces_from(body: &Body) -> Vec<Vec<usize>> {
        body.history()
            .unwrap()
            .faces
            .iter()
            .map(|f| f.origins.iter().filter_map(|o| if let FaceOrigin::Profile { segment } = o { Some(*segment) } else { None }).collect())
            .collect()
    }

    /// A Surface Extrude of a spline's spans is one face over the whole curve when the caller says
    /// the spans are one curve, one face per span when it does not (as sheets were made before);
    /// the joined face comes from every span.
    #[test]
    fn extrude_sheet_whole_curves_sweeps_one_face_over_the_spans_of_one_curve() {
        let chain = three_spans().to_vec();
        let apart = extrude_sheet(&Plane::XY, std::slice::from_ref(&chain), 0.0, 10.0).unwrap();
        assert_eq!(apart.record().faces.len(), 3);
        let whole = extrude_sheet_whole_curves(&Plane::XY, std::slice::from_ref(&chain), 0.0, 10.0, &|_, _| true).unwrap();
        assert_eq!(whole.record().faces.len(), 1);
        assert_eq!(faces_from(&whole), vec![vec![0, 1, 2]]);
        let (a, w) = (measure(&apart).unwrap(), measure(&whole).unwrap());
        assert!((a.area - w.area).abs() < 1e-6 * a.area, "the same surface: {} and {}", a.area, w.area);
        let kept = extrude_sheet_whole_curves(&Plane::XY, std::slice::from_ref(&chain), 0.0, 10.0, &|_, _| false).unwrap();
        assert_eq!(kept.record().faces.len(), 3, "spans not of one curve stay apart");
    }

    /// A closed chain whose run of one curve wraps round its start (the spans given from the
    /// second on, a line closing it) is still one face for the curve and one for the line.
    #[test]
    fn extrude_sheet_whole_curves_joins_a_run_across_a_closed_chain_start() {
        let [first, second, third] = three_spans();
        let line = Seg2::Line { a: Vec2::new(30.0, 0.0), b: Vec2::new(0.0, 0.0) };
        let chain = vec![second, third, line, first];
        let curve = |s: &Seg2, t: &Seg2| !matches!(s, Seg2::Line { .. }) && !matches!(t, Seg2::Line { .. });
        let sheet = extrude_sheet_whole_curves(&Plane::XY, std::slice::from_ref(&chain), 0.0, 10.0, &curve).unwrap();
        let mut from = faces_from(&sheet);
        from.sort();
        assert_eq!(from, vec![vec![0, 1, 3], vec![2]]);
    }

    /// A Surface Revolve of a spline's spans (about the line y = -5, a quarter turn) is one face
    /// over the whole curve when the caller says the spans are one curve, one face per span when
    /// it does not (as sheets were made before); the joined face comes from every span and is the
    /// same surface.
    #[test]
    fn revolve_sheet_whole_curves_turns_one_face_over_the_spans_of_one_curve() {
        let chain = vec![three_spans().to_vec()];
        let (o, d, quarter) = (Vec2::new(0.0, -5.0), Vec2::new(1.0, 0.0), std::f64::consts::FRAC_PI_2);
        let apart = revolve_sheet(&Plane::XY, &chain, o, d, 0.0, quarter).unwrap();
        assert_eq!(apart.record().faces.len(), 3);
        let whole = revolve_sheet_whole_curves(&Plane::XY, &chain, o, d, 0.0, quarter, &|_, _| true).unwrap();
        assert_eq!(whole.record().faces.len(), 1);
        assert_eq!(faces_from(&whole), vec![vec![0, 1, 2]]);
        let (a, w) = (measure(&apart).unwrap(), measure(&whole).unwrap());
        assert!((a.area - w.area).abs() < 1e-6 * a.area, "the same surface: {} and {}", a.area, w.area);
        let kept = revolve_sheet_whole_curves(&Plane::XY, &chain, o, d, 0.0, quarter, &|_, _| false).unwrap();
        assert_eq!(kept.record().faces.len(), 3, "spans not of one curve stay apart");
    }

    /// A Surface Sweep of a spline's spans along a straight path is one wall over the whole curve
    /// when the spans are one curve; along a path with a corner, one wall each side of the mitre.
    /// A twist places the curves at stations as the sweep without whole curves does, whatever the
    /// caller says.
    #[test]
    fn sweep_sheet_whole_curves_sweeps_one_wall_over_the_spans_of_one_curve() {
        let chain = vec![three_spans().to_vec()];
        let up = [crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 10.0) }];
        let plain = crate::SweepOptions::default();
        let apart = sweep_sheet_with(&Plane::XY, &chain, &up, &plain).unwrap();
        assert_eq!(apart.record().faces.len(), 3);
        let whole = sweep_sheet_whole_curves(&Plane::XY, &chain, &up, &plain, &|_, _| true).unwrap();
        assert_eq!(whole.record().faces.len(), 1);
        assert_eq!(faces_from(&whole), vec![vec![0, 1, 2]]);
        let (a, w) = (measure(&apart).unwrap(), measure(&whole).unwrap());
        assert!((a.area - w.area).abs() < 1e-6 * a.area, "the same surface: {} and {}", a.area, w.area);
        // A corner: up 10, then along -y 10 (away from the curve, which bulges toward +y).
        let bent = [up[0], crate::PathSeg::Line { a: Vec3::new(0.0, 0.0, 10.0), b: Vec3::new(0.0, -10.0, 10.0) }];
        let apart = sweep_sheet_with(&Plane::XY, &chain, &bent, &plain).unwrap();
        assert_eq!(apart.record().faces.len(), 6);
        let whole = sweep_sheet_whole_curves(&Plane::XY, &chain, &bent, &plain, &|_, _| true).unwrap();
        assert_eq!(whole.record().faces.len(), 2, "one wall each side of the mitre");
        let (a, w) = (measure(&apart).unwrap(), measure(&whole).unwrap());
        assert!((a.area - w.area).abs() < 1e-6 * a.area, "the same surface: {} and {}", a.area, w.area);
        let twisted = crate::SweepOptions { twist: 0.5, ..crate::SweepOptions::default() };
        let stations = sweep_sheet_whole_curves(&Plane::XY, &chain, &up, &twisted, &|_, _| true).unwrap();
        let before = sweep_sheet_with(&Plane::XY, &chain, &up, &twisted).unwrap();
        assert_eq!(stations.record().faces.len(), before.record().faces.len(), "a twist sweeps as before");
        let (a, w) = (measure(&before).unwrap(), measure(&stations).unwrap());
        assert!((a.area - w.area).abs() < 1e-9 * a.area, "the same sheet: {} and {}", a.area, w.area);
    }

    #[test]
    fn extrude_sheet_tapered_refuses_bad_input() {
        let corner = [crate::DraftCorner::default()];
        let disc = Region2 { outer: Loop2::circle(Vec2::ZERO, 5.0), holes: vec![] };
        let one = std::slice::from_ref(&disc);
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 0.0, 10.0, 0.1).is_ok());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 0.0, 10.0, std::f64::consts::FRAC_PI_2).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 0.0, 10.0, f64::NAN).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 2.0, 2.0, 0.1).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &corner, 0.0, f64::INFINITY, 0.1).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, &[], &[], 0.0, 10.0, 0.1).is_err());
        assert!(extrude_sheet_tapered(&Plane::XY, one, &[], 0.0, 10.0, 0.1).is_err(), "no corner rule for the profile");
        let open = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
                ],
            },
            holes: vec![],
        };
        let e = extrude_sheet_tapered(&Plane::XY, &[open], &corner, 0.0, 10.0, 0.1).unwrap_err();
        assert!(e.to_string().contains("closed"), "{e}");
    }

    /// A hole the taper drives through the outer wall still builds a sheet of the walls that
    /// remain (#33460). A 20 mm square with a hole of radius 4 at its middle, asked for 10 tall
    /// and drafted 30° inward: each wall moves d = z / √3. The hole meets a side at d = 3 and
    /// covers the corners at d = 24 − 14√2, and the solid ends there. Up to that distance the
    /// section is the inset square less the part of the disk still inside it, and the sheet is
    /// that solid's walls.
    #[test]
    fn a_tapered_sheet_builds_when_a_hole_breaks_the_side() {
        use std::f64::consts::PI;
        let corner = [crate::DraftCorner::default()];
        let ring = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]),
            holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 4.0)],
        };
        let angle = 30f64.to_radians();
        let sheet = extrude_sheet_tapered(&Plane::XY, std::slice::from_ref(&ring), &corner, 0.0, 10.0, -angle).unwrap();
        assert!(sheet.is_surface());
        let solid = crate::extrude_tapered(&Plane::XY, &ring, 10.0, 1.0, -angle, corner[0]).unwrap();
        assert!(solid.validity().is_empty(), "{:?}", solid.validity());
        let d_end = 24.0 - 14.0 * 2.0_f64.sqrt();
        let z_end = d_end / angle.det_tan();
        let (sheet_m, solid_m) = (measure(&sheet).unwrap(), measure(&solid).unwrap());
        assert!((solid_m.bbox.max.z - z_end).abs() < 1e-9 && solid_m.bbox.min.z.abs() < 1e-9, "{:?}", solid_m.bbox);
        assert!(
            (sheet_m.bbox.max.z - z_end).abs() < 1e-9 && sheet_m.bbox.min.x.abs() < 1e-9 && (sheet_m.bbox.max.x - 20.0).abs() < 1e-9,
            "{:?}",
            sheet_m.bbox
        );
        // Area of the section and the length of its outline, against the distance d the walls move.
        let section = |d: f64| {
            let (half, radius) = (10.0 - d, 4.0 + d);
            if radius <= half {
                return (4.0 * half * half - PI * radius * radius, 8.0 * half + 2.0 * PI * radius);
            }
            let past = (radius * radius - half * half).max(0.0).sqrt();
            let cap = (half / radius).clamp(-1.0, 1.0).det_acos();
            let area = 4.0 * half * half - PI * radius * radius + 4.0 * radius * radius * cap - 4.0 * half * past;
            // What is left of the four sides, plus the circle's arc that is still inside the square.
            let outline = 8.0 * half - 8.0 * past + 2.0 * PI * radius - 8.0 * radius * cap;
            (area, outline)
        };
        // Exact while the disk is inside the square (d from 0 to 3). From the first touch to the
        // corners, Gauss–Legendre, 8 nodes, on 32 pieces.
        let (area_inside, outline_inside) = (876.0 - 93.0 * PI, 204.0 + 33.0 * PI);
        let (nodes, weights) = (
            [0.183_434_642_495_649_8, 0.525_532_409_916_329, 0.796_666_477_413_626_7, 0.960_289_856_497_536_3],
            [0.362_683_783_378_362, 0.313_706_645_877_887_3, 0.222_381_034_453_374_5, 0.101_228_536_290_376_3],
        );
        let pieces = 32.0;
        let (area_rest, outline_rest) = (0..32).fold((0.0, 0.0), |(area, outline), k| {
            let (d0, dd) = (3.0 + k as f64 * (d_end - 3.0) / pieces, (d_end - 3.0) / pieces);
            let mid = d0 + 0.5 * dd;
            let both = nodes.iter().zip(weights).fold((0.0, 0.0), |(area, outline), (x, w)| {
                let (a0, p0) = section(mid - 0.5 * dd * x);
                let (a1, p1) = section(mid + 0.5 * dd * x);
                (area + w * (a0 + a1), outline + w * (p0 + p1))
            });
            (area + both.0 * 0.5 * dd, outline + both.1 * 0.5 * dd)
        });
        // dz = √3 dd and the walls lean at 30°, so a wall's area is twice the integral of its outline.
        let want_volume = (area_inside + area_rest) / angle.det_tan();
        let want_area = 2.0 * (outline_inside + outline_rest);
        assert!(rel(solid_m.volume, want_volume) < 1e-8, "{} vs {want_volume}", solid_m.volume);
        assert!(rel(sheet_m.area, want_area) < 1e-5, "{} vs {want_area}", sheet_m.area);
        let bottom = 400.0 - 16.0 * PI;
        assert!(rel(sheet_m.area, solid_m.area - bottom) < 1e-6, "{} vs {}", sheet_m.area, solid_m.area - bottom);
    }

    /// Sheets revolved about the sketch's y axis, against their analytic areas: a cylinder (and a
    /// quarter of one, started a quarter turn round), cones with the apex at either end, a sphere
    /// from a half circle, and a square's ring (Pappus: 2π × centroid distance × length).
    #[test]
    fn revolve_sheet_areas() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let sheet = |chain: Vec<Seg2>, start: f64, sweep: f64| {
            revolve_sheet(&Plane::XY, &[chain], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), start, sweep).unwrap()
        };
        let rev = |chain: Vec<Seg2>, start: f64, sweep: f64| measure(&sheet(chain, start, sweep)).unwrap().area;
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        let close = |a: f64, want: f64| assert!(rel(a, want) < 2e-3, "{a} vs {want}"); // (measured on meshes)
        close(rev(vec![line((3.0, 0.0), (3.0, 4.0))], 0.0, 2.0 * PI), 2.0 * PI * 3.0 * 4.0);
        close(rev(vec![line((3.0, 0.0), (3.0, 4.0))], FRAC_PI_2, FRAC_PI_2), FRAC_PI_2 * 3.0 * 4.0);
        close(rev(vec![line((0.0, 0.0), (3.0, 4.0))], 0.0, 2.0 * PI), PI * 3.0 * 5.0);
        close(rev(vec![line((3.0, 4.0), (0.0, 0.0))], 0.0, 2.0 * PI), PI * 3.0 * 5.0);
        assert!(sheet(vec![line((3.0, 0.0), (3.0, 4.0))], 0.0, 1.0).is_surface());
        // Closing shells are solids, outward: a sphere from a half circle, a square's ring.
        let half = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 2.0, start: -FRAC_PI_2, sweep: PI };
        let ball = measure(&sheet(vec![half], 0.0, 2.0 * PI)).unwrap();
        close(ball.area, 4.0 * PI * 4.0);
        close(ball.volume, 4.0 / 3.0 * PI * 8.0);
        assert!(sheet(vec![half], 0.0, PI).is_surface());
        let sq = Loop2::polygon(&[Vec2::new(2.0, 0.0), Vec2::new(3.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(2.0, 1.0)]);
        let ring = measure(&sheet(sq.segs.clone(), 0.0, 2.0 * PI)).unwrap();
        close(ring.area, 2.0 * PI * (2.0 + 3.0 + 2.5 + 2.5));
        close(ring.volume, 2.0 * PI * 2.5);
    }

    /// A revolved sheet's faces face the side Surface Extrude's do, the curve's direction crossed
    /// with the sketch normal: out of a square profile on every wall, and along a single line the
    /// way it runs. The legacy build keeps each face along its surface's own normal, so two of the
    /// square's walls face into it there.
    #[test]
    fn revolve_sheet_faces_follow_the_curves() {
        use std::f64::consts::FRAC_PI_2;
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        // The unit normal of the face of `body` whose surface passes through `p`.
        let normal = |body: &Body, p: Vec3| {
            let faces = crate::blend::Faces::of(body).unwrap();
            let on = |f: usize| {
                let surface = ExactSurface::new(faces.rec.faces.get(f)?.parameters()).ok()?;
                surface.point(surface.project(p, None, 1e-6)?).filter(|q| q.dist(p) < 1e-6)
            };
            let found: Vec<Vec3> = (0..faces.rec.faces.len()).filter(|f| on(*f).is_some()).filter_map(|f| faces.normal_at(f, p, 1e-6)).collect();
            assert_eq!(found.len(), 1, "one face through {p:?}: {found:?}");
            found[0]
        };
        let near = |a: Vec3, b: Vec3| assert!(a.dist(b) < 1e-6, "{a:?} vs {b:?}");
        let sq = Loop2::polygon(&[Vec2::new(2.0, 0.0), Vec2::new(3.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(2.0, 1.0)]);
        let walls = [
            (Vec3::new(2.0, 0.5, 0.0), Vec3::new(-1.0, 0.0, 0.0)),
            (Vec3::new(3.0, 0.5, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            (Vec3::new(2.5, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
            (Vec3::new(2.5, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
        ];
        for (start, sweep) in [(0.0, FRAC_PI_2), (-FRAC_PI_2 / 2.0, FRAC_PI_2), (0.0, -FRAC_PI_2)] {
            let ring = revolve_sheet(&Plane::XY, std::slice::from_ref(&sq.segs), Vec2::ZERO, Vec2::new(0.0, 1.0), start, sweep).unwrap();
            assert!(ring.is_surface());
            for (p, out) in walls {
                near(normal(&ring, p), out);
            }
        }
        let legacy = revolve_sheet_legacy_sides(&Plane::XY, std::slice::from_ref(&sq.segs), Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, FRAC_PI_2).unwrap();
        let inward = walls.iter().filter(|(p, out)| normal(&legacy, *p).dot(*out) < 0.0).count();
        assert_eq!(inward, 2, "the legacy build faces two walls into the square");
        for (a, b, side) in [((3.0, 0.0), (3.0, 1.0), 1.0), ((3.0, 1.0), (3.0, 0.0), -1.0)] {
            let wall = revolve_sheet(&Plane::XY, &[vec![line(a, b)]], Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, FRAC_PI_2).unwrap();
            near(normal(&wall, Vec3::new(3.0, 0.5, 0.0)), Vec3::new(side, 0.0, 0.0));
        }
    }

    /// A quarter turn of a square profile, its faces facing out of it, trimmed and split by the
    /// plane through the axis halfway round: each wall left keeps facing out (#13640, #19447).
    /// Some of its faces are turned over in the record (`forward: false`), which the kernel
    /// refused before #13640 ("SMLib numbers the body's faces unlike its record").
    #[test]
    fn a_revolved_profile_trims_and_splits_with_its_walls_facing_out() {
        use std::f64::consts::FRAC_PI_8;
        let sq = Loop2::polygon(&[Vec2::new(2.0, 0.0), Vec2::new(3.0, 0.0), Vec2::new(3.0, 1.0), Vec2::new(2.0, 1.0)]);
        let ring =
            revolve_sheet(&Plane::XY, std::slice::from_ref(&sq.segs), Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, std::f64::consts::FRAC_PI_2).unwrap();
        // the turn runs from +x towards +z or -z about +y
        let s = if measure(&ring).unwrap().bbox.max.z > 1.0 { 1.0 } else { -1.0 };
        let radial = |a: f64| Vec3::new(a.det_cos(), 0.0, s * a.det_sin());
        // a point on each wall at angle a round the turn, with the way it faces out of the square
        let walls = |a: f64| {
            [
                (radial(a) * 2.0 + Vec3::Y * 0.5, radial(a) * -1.0),
                (radial(a) * 3.0 + Vec3::Y * 0.5, radial(a)),
                (radial(a) * 2.5, Vec3::new(0.0, -1.0, 0.0)),
                (radial(a) * 2.5 + Vec3::Y, Vec3::Y),
            ]
        };
        let normal = |body: &Body, p: Vec3| {
            let faces = crate::blend::Faces::of(body).unwrap();
            let on = |f: usize| {
                let surface = ExactSurface::new(faces.rec.faces.get(f)?.parameters()).ok()?;
                surface.point(surface.project(p, None, 1e-6)?).filter(|q| q.dist(p) < 1e-6)
            };
            let found: Vec<Vec3> = (0..faces.rec.faces.len()).filter(|f| on(*f).is_some()).filter_map(|f| faces.normal_at(f, p, 1e-6)).collect();
            // after the split, a wall's two pieces share its surface: they must face alike
            let first = *found.first().unwrap_or_else(|| panic!("no face through {p:?}"));
            assert!(found.iter().all(|n| n.dist(first) < 1e-9), "faces through {p:?} disagree: {found:?}");
            first
        };
        let faces_out = |body: &Body, a: f64| {
            for (p, out) in walls(a) {
                let n = normal(body, p);
                assert!(n.dist(out) < 1e-6, "at {p:?}: {n:?} vs {out:?}");
            }
        };
        faces_out(&ring, FRAC_PI_8);
        let halfway = Plane::new(Vec3::ZERO, Vec3::Y, radial(2.0 * FRAC_PI_8)).unwrap();
        let tool = crate::SplitTool::Plane(halfway);
        let kept = trim(&ring, &tool, walls(FRAC_PI_8)[1].0).unwrap();
        assert_eq!(kept.face_count(), 4);
        faces_out(&kept, FRAC_PI_8);
        let all: Vec<usize> = (0..ring.face_count()).collect();
        let split = crate::split_faces(&ring, &all, &tool).unwrap();
        assert_eq!(split.face_count(), 8);
        faces_out(&split, FRAC_PI_8);
        faces_out(&split, 3.0 * FRAC_PI_8);
    }

    #[test]
    fn revolve_sheet_refuses_bad_input() {
        let rev = |chain: Vec<Seg2>, sweep: f64| revolve_sheet(&Plane::XY, &[chain], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, sweep);
        let line = |a: (f64, f64), b: (f64, f64)| Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) };
        assert!(rev(vec![line((-1.0, 0.0), (1.0, 1.0))], 1.0).is_err(), "crosses the axis");
        assert!(rev(vec![line((0.0, 0.0), (0.0, 1.0))], 1.0).is_err(), "on the axis");
        assert!(rev(vec![line((1.0, 0.0), (1.0, 1.0))], 0.0).is_err(), "zero angle");
        assert!(rev(vec![line((1.0, 0.0), (1.0, 1.0))], 7.0).is_err(), "more than a turn");
        assert!(rev(vec![line((1.0, 0.0), (1.0, 1.0))], f64::NAN).is_err());
        let touching = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)]);
        assert!(rev(touching.segs, 1.0).is_err(), "a closed curve touching the axis");
        assert!(revolve_sheet(&Plane::XY, &[], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, 1.0).is_err());
        assert!(revolve_sheet(&Plane::XY, &[vec![line((1.0, 0.0), (1.0, 1.0))]], Vec2::new(0.0, 0.0), Vec2::new(0.0, 0.0), 0.0, 1.0).is_err());
    }

    /// A circle of radius 1 on XZ swept along 20 up y, a right-angle corner, 10 along x, a half
    /// turn of radius 10 and 6 back: the path runs on past the plane halving the corner, and
    /// only the walls at the corner are cut there. Each run's tube is 2π × 1 × its length (the
    /// mitre's cut averages out to the centre line, and a half torus is 2π × its tube radius ×
    /// its centre line by Pappus): 2π × (20 + 10 + 10π + 6). Then the path the other way round,
    /// from the end of the 6, with the circle on YZ there.
    #[test]
    fn a_sweep_corner_trims_only_the_walls_beside_it() {
        use crate::PathSeg;
        use std::f64::consts::{PI, TAU};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let circle = |center: Vec2| vec![Seg2::Arc { center, radius: 1.0, start: 0.0, sweep: TAU }];
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        let over = PathSeg::Line { a: at(0.0, 20.0), b: at(10.0, 20.0) };
        let round = PathSeg::Arc { a: at(10.0, 20.0), center: at(10.0, 10.0), axis: -Vec3::Z, angle: PI };
        let last = PathSeg::Line { a: at(10.0, 0.0), b: at(4.0, 0.0) };
        let area = |plane: &Plane, center: Vec2, path: &[PathSeg]| {
            let swept = sweep_sheet(plane, std::slice::from_ref(&circle(center)), path).unwrap();
            assert!(swept.is_surface());
            measure(&swept).unwrap().area
        };
        let want = TAU * (36.0 + 10.0 * PI);
        let got = area(&Plane::XZ, Vec2::ZERO, &[up, over, round, last]);
        assert!(rel(got, want) < 2e-3, "{got} vs {want}");
        let turned = [last.reversed(), round.reversed(), over.reversed(), up.reversed()];
        let side = Plane { origin: at(4.0, 0.0), ..Plane::YZ };
        let got = area(&side, Vec2::ZERO, &turned);
        assert!(rel(got, want) < 2e-3, "{got} vs {want}");
    }

    /// A wall 1 high standing 1 in from the path (from (-1, 0, 0) to (-1, 0, 1)) swept along 20 up
    /// y, a right-angle corner and a half turn of radius 4 about (0, 16) bending on to the left
    /// (#42844). Before the corner it is cut 1 tan 45° short of it: 19. Round the arc it runs on a
    /// circle of radius 3 about (0, 16), which stands 4 sin 45° behind the plane halving the
    /// corner (normal (-1, 1)/√2): the wall is past that plane from a = asin(4 sin 45° / 3) - π/4
    /// = 0.44556 round the arc to π - π/4 - asin(4 sin 45° / 3) = 1.12524, and behind it again
    /// from there on, far from the corner, where the cut keeps it: 19 + 3 (π - a). Then the path
    /// the other way round, from the end of the arc, the wall on YZ there 1 toward the centre.
    #[test]
    fn a_sweep_corner_keeps_the_walls_that_cross_its_plane_again_further_on() {
        use crate::PathSeg;
        use cad_geom::det::DetMath;
        use std::f64::consts::{FRAC_PI_4, PI};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let wall = |a: Vec2, b: Vec2| vec![vec![Seg2::Line { a, b }]];
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        let round = PathSeg::Arc { a: at(0.0, 20.0), center: at(0.0, 16.0), axis: Vec3::Z, angle: PI };
        let a = (4.0 * FRAC_PI_4.det_sin() / 3.0).det_asin() - FRAC_PI_4;
        let want = 19.0 + 3.0 * (PI - a);
        let swept = sweep_sheet(&Plane::XZ, &wall(Vec2::new(-1.0, 0.0), Vec2::new(-1.0, -1.0)), &[up, round]).unwrap();
        let got = measure(&swept).unwrap().area;
        assert!(rel(got, want) < 1e-6, "{got} vs {want}");
        let side = Plane { origin: at(0.0, 12.0), ..Plane::YZ };
        let swept = sweep_sheet(&side, &wall(Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0)), &[round.reversed(), up.reversed()]).unwrap();
        let got = measure(&swept).unwrap().area;
        assert!(rel(got, want) < 1e-6, "{got} vs {want}");
    }

    /// A circle of radius 1 swept along 20 up y, a right-angle corner and a half turn about
    /// (0, 20 - r) bending on to the left (#42844). The arc's centre stands r sin 45° behind the
    /// plane halving the corner, so the arc comes at most r (1 - sin 45°) past it, an eighth of a
    /// turn on. With r = 3 that is 0.8787, and the circle's inside stays behind the plane round the
    /// whole arc: no cut on the plane parts the walls beside the corner from those further on, and
    /// the sweep is refused where the path turns back, at (0, 17) + 3 (-1, 1)/√2. With r = 3.5
    /// (1.0251) and 4 (1.1716) the whole circle comes past the plane, and each point of it, d in
    /// from the path (d = cos φ), runs on a circle of radius r - d: before the corner 20 - d
    /// long, carried on past it -d where d < 0, and round the arc (r - d) π less, where d > 0,
    /// (r - d) (asin(r sin 45° / (r - d)) - π/4) before it comes past the plane. The area is that
    /// summed over the circle.
    #[test]
    fn a_sweep_corner_into_an_arc_that_turns_back_before_the_circle_is_past_its_plane_is_refused() {
        use crate::PathSeg;
        use cad_geom::det::DetMath;
        use std::f64::consts::{FRAC_PI_4, PI, TAU};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let circle = vec![vec![Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: TAU }]];
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        let round = |r: f64| PathSeg::Arc { a: at(0.0, 20.0), center: at(0.0, 20.0 - r), axis: Vec3::Z, angle: PI };
        let err = sweep_sheet(&Plane::XZ, &circle, &[up, round(3.0)]).unwrap_err().to_string();
        assert!(err.contains("(0.000, 20.000, 0.000) the path turns back at (-2.121, 19.121, 0.000)"), "{err}");
        for r in [3.5, 4.0] {
            let n = 100_000;
            let want: f64 = (0..n)
                .map(|i| {
                    let d = (TAU * (f64::from(i) + 0.5) / f64::from(n)).det_cos();
                    let arc = if d > 0.0 { PI - ((r * FRAC_PI_4.det_sin() / (r - d)).det_asin() - FRAC_PI_4) } else { PI };
                    (20.0 - d + (-d).max(0.0) + (r - d) * arc) * TAU / f64::from(n)
                })
                .sum();
            let got = measure(&sweep_sheet(&Plane::XZ, &circle, &[up, round(r)]).unwrap()).unwrap().area;
            assert!(rel(got, want) < 1e-6, "{r}: {got} vs {want}");
        }
    }

    /// A profile of one parabola on XZ, square to the path, reaching in from it (along -x) as far
    /// as `1 - 4 (t - 65/128)²` (controls -0.031494140625, 1.999755859375, 0.031005859375): 1 at
    /// its farthest, between two of 65 samples of it, which reach only 0.999755859375. Swept along
    /// 20 up y, a right-angle corner and a half turn of radius r = 3.413796788256595 bending on to
    /// the left, which comes r (1 - sin 45°) = 0.9998779296875 past the plane halving the corner:
    /// the profile's farthest point stays 1.22e-4 behind that plane, and the sweep is refused.
    #[test]
    fn a_free_form_profile_at_a_corner_is_measured_to_its_farthest_point() {
        use crate::PathSeg;
        use std::f64::consts::PI;
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let parabola = vec![vec![Seg2::Conic {
            a: Vec2::new(0.031_494_140_625, 0.0),
            apex: Vec2::new(-1.999_755_859_375, -0.5),
            b: Vec2::new(-0.031_005_859_375, -1.0),
            w: 1.0,
        }]];
        let r = 3.413_796_788_256_595;
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        let round = PathSeg::Arc { a: at(0.0, 20.0), center: at(0.0, 20.0 - r), axis: Vec3::Z, angle: PI };
        let err = sweep_sheet(&Plane::XZ, &parabola, &[up, round]).unwrap_err().to_string();
        assert!(err.contains("the path turns back"), "{err}");
    }

    /// Paths of 20 up y, a right-angle corner, then a run that comes back close to that corner,
    /// swept by a circle on XZ: only the walls beside the corner are cut there, so each wall is
    /// whole. A circle of radius r centred on the path sweeps 2π × r × the length of each run (the
    /// mitre's cut averages out to the centre line; an arc's torus by Pappus). The run of 5 along
    /// x, three quarters of a turn of radius R = 5 − d down to (d, 20 − R) and 13 up crosses
    /// itself d from the corner: 2π × r × (20 + 5 + 1.5πR + 13), for d = 2 and r = 1 (327.587),
    /// for d at the mitre's reach, 1.1 × (1 + √2) for r = 1 (1.1r clear of the mitre's plane is
    /// 1.1r × √2 along the line, and 1.1r more), and for r = 0.5 (163.794). Then a single arc of
    /// radius 5 turning 330° from the corner, which ends 2.6 from it: 2π × (20 + 5 × 11π/6). Then
    /// a plain corner, 20 and 10: 2π × 30.
    #[test]
    fn a_sweep_path_crossing_itself_beside_a_corner_keeps_its_walls() {
        use crate::PathSeg;
        use std::f64::consts::{PI, SQRT_2, TAU};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let area = |radius: f64, path: &[PathSeg]| {
            let circle = [vec![Seg2::Arc { center: Vec2::ZERO, radius, start: 0.0, sweep: TAU }]];
            measure(&sweep_sheet(&Plane::XZ, &circle, path).unwrap()).unwrap().area
        };
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        for (radius, d) in [(1.0, 2.0), (1.0, 1.1 * (1.0 + SQRT_2)), (0.5, 2.0)] {
            let r = 5.0 - d;
            let path = [
                up,
                PathSeg::Line { a: at(0.0, 20.0), b: at(5.0, 20.0) },
                PathSeg::Arc { a: at(5.0, 20.0), center: at(5.0, 20.0 - r), axis: -Vec3::Z, angle: 1.5 * PI },
                PathSeg::Line { a: at(d, 20.0 - r), b: at(d, 33.0 - r) },
            ];
            let want = TAU * radius * (38.0 + 1.5 * PI * r);
            let got = area(radius, &path);
            assert!(rel(got, want) < 2e-3, "radius {radius}, crossing at {d}: {got} vs {want}");
        }
        let round = PathSeg::Arc { a: at(0.0, 20.0), center: at(0.0, 15.0), axis: -Vec3::Z, angle: 11.0 * PI / 6.0 };
        let (got, want) = (area(1.0, &[up, round]), TAU * (20.0 + 55.0 * PI / 6.0));
        assert!(rel(got, want) < 2e-3, "{got} vs {want}");
        let over = PathSeg::Line { a: at(0.0, 20.0), b: at(10.0, 20.0) };
        let (got, want) = (area(1.0, &[up, over]), TAU * 30.0);
        assert!(rel(got, want) < 2e-3, "{got} vs {want}");
    }

    /// The path of #43185, a closed D: a line up y from (0, 0) to (0, L), L = 3.810085582209034,
    /// and a half circle of radius R = L/2 about (0, R) back down through (R, R), two right-angle
    /// corners turning right, both planes halving them through the half circle's middle. The
    /// profile is a line from (-a, 0) to (a, h) on XZ, a = 0.5545930341504695, h =
    /// 3.2124335885456263: a point of it d = u in from the path (toward +x) runs along the line
    /// L - 2d tan 45° between the two planes, and on a circle of radius R - d round the half
    /// circle, carried on -2d tan 45° past the two corners where d < 0, and past each plane from
    /// asin(R sin 45° / (R - d)) - π/4 on where d > 0 (the half circle comes R (1 - sin 45°) =
    /// 0.558 past each plane, past the profile's 0.5546). Behind each plane again round the middle
    /// of the half circle, far from the corner, the walls stay. The area is that summed along the
    /// profile, 33.058; it lost the half circle's walls behind the two planes, 14.30.
    #[test]
    fn a_closed_d_keeps_the_walls_beyond_the_planes_of_its_corners_round_the_half_circle() {
        use crate::PathSeg;
        use cad_geom::det::DetMath;
        use std::f64::consts::{FRAC_PI_4, PI};
        let (l, a, h) = (3.810_085_582_209_034, 0.554_593_034_150_469_5, 3.212_433_588_545_626_3);
        let r = 0.5 * l;
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let profile = vec![vec![Seg2::Line { a: Vec2::new(-a, 0.0), b: Vec2::new(a, h) }]];
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, l) };
        let round = PathSeg::Arc { a: at(0.0, l), center: at(0.0, r), axis: -Vec3::Z, angle: PI };
        let n = 100_000;
        let length = (4.0 * a * a + h * h).sqrt();
        let want: f64 = (0..n)
            .map(|i| {
                let d = a * (2.0 * (f64::from(i) + 0.5) / f64::from(n) - 1.0);
                let arc = if d > 0.0 {
                    (r - d) * (PI - 2.0 * ((r * FRAC_PI_4.det_sin() / (r - d)).det_asin() - FRAC_PI_4))
                } else {
                    -2.0 * d + (r - d) * PI
                };
                (l - 2.0 * d + arc) * length / f64::from(n)
            })
            .sum();
        let got = measure(&sweep_sheet(&Plane::XZ, &profile, &[up, round]).unwrap()).unwrap().area;
        assert!(rel(got, want) < 1e-6, "{got} vs {want}");
        // The same D turned half a turn about the middle of its half circle, which is moved to the
        // origin: the path starts there, half way round the arc (heading up y, the D on its
        // right as before), and has no end there.
        let half = |a: Vec3| PathSeg::Arc { a, center: at(r, 0.0), axis: -Vec3::Z, angle: 0.5 * PI };
        let side = PathSeg::Line { a: at(r, r), b: at(r, -r) };
        let got = measure(&sweep_sheet(&Plane::XZ, &profile, &[half(at(0.0, 0.0)), side, half(at(r, -r))]).unwrap()).unwrap().area;
        assert!(rel(got, want) < 1e-6, "started mid-arc: {got} vs {want}");
    }

    /// A closed square of side 20 drawn to start half way along a side, swept by a circle of
    /// radius 1 about the path. The path has no end where it starts, so no corner's cut takes it
    /// for one. A point of the circle d in from the path runs 20 - 2d tan 45° along each side,
    /// carried on past both corners where d < 0, and the circle's d sums to nothing: 2π × 1 × 80,
    /// as from a corner. Drawn to start 0.5 before a corner (#43185) it is not refused either.
    #[test]
    fn a_closed_square_drawn_to_start_on_a_side_has_no_end_there() {
        use crate::PathSeg;
        use std::f64::consts::TAU;
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let line = |a: Vec3, b: Vec3| PathSeg::Line { a, b };
        let circle = vec![vec![Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: TAU }]];
        let square = |before: f64| {
            let (top, bottom) = (before, before - 20.0);
            [
                line(at(0.0, 0.0), at(0.0, top)),
                line(at(0.0, top), at(20.0, top)),
                line(at(20.0, top), at(20.0, bottom)),
                line(at(20.0, bottom), at(0.0, bottom)),
                line(at(0.0, bottom), at(0.0, 0.0)),
            ]
        };
        let got = measure(&sweep_sheet(&Plane::XZ, &circle, &square(10.0)).unwrap()).unwrap().area;
        let want = TAU * 80.0;
        assert!(rel(got, want) < 1e-6, "{got} vs {want}");
        assert!(sweep_sheet(&Plane::XZ, &circle, &square(0.5)).is_ok());
    }

    /// 20 up y, a right-angle corner and an arc of radius 3 through a twelfth of a turn bending on
    /// to the left, with a circle of radius 1 about the path: the arc ends 3 sin 75° - 3 sin 45° =
    /// 0.7765 past the plane halving the corner, the circle's inside, 2 sin 75° - 3 sin 45° =
    /// -0.189, still behind it, and its walls would be left out from the corner to the end. The
    /// sweep is refused and says where the path ends: (0, 17) + 3 (cos 120°, sin 120°).
    #[test]
    fn a_sweep_ending_before_its_profile_is_past_a_corners_plane_is_refused() {
        use crate::PathSeg;
        use std::f64::consts::{PI, TAU};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let circle = vec![vec![Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: TAU }]];
        let up = PathSeg::Line { a: at(0.0, 0.0), b: at(0.0, 20.0) };
        let round = PathSeg::Arc { a: at(0.0, 20.0), center: at(0.0, 17.0), axis: Vec3::Z, angle: PI / 6.0 };
        let err = sweep_sheet(&Plane::XZ, &circle, &[up, round]).unwrap_err().to_string();
        assert!(err.contains("the path ends at (-1.500, 19.598, 0.000)"), "{err}");
    }

    /// A line along x swept up z: straight (length × height), then on round a quarter turn
    /// (a quarter cylinder of radius 5 about an axis along x: 10 × 5π/2, the arc taking up the
    /// line's far edge), and along a path with a corner (mitred ruled walls, 10 × both legs); a
    /// closed square's four walls; a 3D point path.
    #[test]
    fn sweep_sheet_areas() {
        use crate::PathSeg;
        use std::f64::consts::FRAC_PI_2;
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let up = PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 5.0) };
        let area = |b: &Body| measure(b).unwrap().area;
        let straight = sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[up]).unwrap();
        assert!(straight.is_surface() && rel(area(&straight), 50.0) < 1e-9);
        let bend = PathSeg::Arc { a: Vec3::new(0.0, 0.0, 5.0), center: Vec3::new(0.0, 5.0, 5.0), axis: -Vec3::X, angle: FRAC_PI_2 };
        let smooth = sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[up, bend]).unwrap();
        assert!(smooth.is_surface());
        let want = 50.0 + 10.0 * 5.0 * FRAC_PI_2;
        assert!(rel(area(&smooth), want) < 2e-3, "{} vs {want}", area(&smooth)); // (measured on meshes)
        let over = PathSeg::Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(0.0, 5.0, 5.0) };
        let cornered = sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[up, over]).unwrap();
        assert!(cornered.is_surface() && rel(area(&cornered), 100.0) < 1e-9, "{}", area(&cornered));
        let sq = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(4.0, 4.0), Vec2::new(0.0, 4.0)]);
        let walls = sweep_sheet(&Plane::XY, std::slice::from_ref(&sq.segs), &[up]).unwrap();
        assert!(walls.is_surface() && walls.face_count() == 4 && rel(area(&walls), 80.0) < 1e-9);
        let pts: Vec<Vec3> = (0..=10).map(|i| Vec3::new(0.0, 0.0, i as f64)).collect();
        assert!(rel(area(&sweep_sheet_points(&Plane::XY, std::slice::from_ref(&line), &pts).unwrap()), 100.0) < 1e-6);
        // A point path through a quarter circle of radius 30 in the YZ plane: the path is its
        // lines (no wall is fitted through the points), a wall along each of the 40, together
        // 10 × the polyline's length, within 10⁻⁴ of the cylinder's 10 × 15π.
        let arc: Vec<Vec3> = (0..=40)
            .map(|i| {
                let t = i as f64 / 40.0 * FRAC_PI_2;
                Vec3::new(0.0, 30.0 * (1.0 - t.det_cos()), 30.0 * t.det_sin())
            })
            .collect();
        let curved = sweep_sheet_points(&Plane::XY, std::slice::from_ref(&line), &arc).unwrap();
        assert_eq!(curved.face_count(), 40, "a wall along each line");
        let want = 10.0 * 30.0 * FRAC_PI_2;
        assert!(rel(area(&curved), want) < 2e-3, "{} vs {want}", area(&curved)); // (measured on meshes)
        // A bent chain along the same path: two walls along each line, sharing every seam: the
        // profile's two segments at each of the 41 points and its three vertices along each of
        // the 40 lines.
        let bent = vec![line[0], Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 5.0) }];
        let two = sweep_sheet_points(&Plane::XY, &[bent], &arc).unwrap();
        assert_eq!(two.face_count(), 2 * 40);
        assert_eq!(two.edge_count(), 2 * 41 + 3 * 40, "the walls share their seams");
    }

    /// #37441: a line 2 high through the path, square to the path's plane, swept round
    /// right-angle corners and tangent quarter arcs of radius 10 (5π long), keeps nothing past a
    /// corner: one wall for each path segment, together 2 × the path's length, as every wall ends
    /// at the corner itself. With the line 1 to the right of the path instead, the right turn
    /// takes 1 off both lines beside it and the left-hand arc runs at radius 11:
    /// 2 × (9 + 9 + 11π/2).
    #[test]
    fn a_strip_swept_round_a_corner_and_an_arc_ends_at_the_corner() {
        use crate::PathSeg;
        use std::f64::consts::{FRAC_PI_2, PI};
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let line = |a: Vec3, b: Vec3| PathSeg::Line { a, b };
        // A quarter turn, to the left or to the right.
        let left = |a: Vec3, center: Vec3| PathSeg::Arc { a, center, axis: Vec3::Z, angle: FRAC_PI_2 };
        let right = |a: Vec3, center: Vec3| PathSeg::Arc { a, center, axis: -Vec3::Z, angle: FRAC_PI_2 };
        let up = line(at(0.0, 0.0), at(0.0, 10.0));
        let over = line(at(0.0, 10.0), at(10.0, 10.0));
        let after = left(at(10.0, 10.0), at(10.0, 20.0));
        let before = right(at(0.0, 10.0), at(10.0, 10.0));
        let bend = right(at(0.0, 10.0), at(0.0, 0.0));
        let back_left = left(at(10.0, 0.0), at(20.0, 0.0));
        let far = line(at(0.0, 10.0), at(20.0, 10.0));
        let half = PathSeg::Arc { a: at(20.0, 10.0), center: at(20.0, 0.0), axis: -Vec3::Z, angle: PI };
        let cases = [
            ("no arc", 0.0, vec![up, over], 40.0),
            ("arc after the corner", 0.0, vec![up, over, after], 2.0 * (20.0 + 5.0 * PI)),
            ("arc before the corner", 0.0, vec![up, before, line(at(10.0, 20.0), at(10.0, 30.0))], 2.0 * (20.0 + 5.0 * PI)),
            ("arcs on both sides", 0.0, vec![up, before, right(at(10.0, 20.0), at(20.0, 20.0))], 2.0 * (10.0 + 10.0 * PI)),
            (
                "arc between two corners",
                0.0,
                vec![up, over, after, line(at(20.0, 20.0), at(20.0, 30.0)), line(at(20.0, 30.0), at(30.0, 30.0))],
                2.0 * (40.0 + 5.0 * PI),
            ),
            ("beside the path", 1.0, vec![up, over, after], 2.0 * (18.0 + 11.0 * FRAC_PI_2)),
            // The path meets the mitre plane x + y = 10 again where two of its segments join:
            // the walls beyond it are the path's own and stay.
            ("S-bend", 0.0, vec![up, bend, back_left], 2.0 * (10.0 + 10.0 * PI)),
            ("hairpin", 0.0, vec![up, far, half, line(at(20.0, -10.0), at(5.0, -10.0))], 2.0 * (45.0 + 10.0 * PI)),
            ("S-bend and a corner", 0.0, vec![up, bend, back_left, line(at(20.0, -10.0), at(20.0, 0.0))], 2.0 * (20.0 + 10.0 * PI)),
        ];
        for (name, x, path, want) in cases {
            let strip = vec![Seg2::Line { a: Vec2::new(x, -1.0), b: Vec2::new(x, 1.0) }];
            let swept = sweep_sheet(&Plane::XZ, &[strip], &path).unwrap();
            assert!(swept.is_surface(), "{name}");
            let got = measure(&swept).unwrap().area;
            assert!(rel(got, want) < 1e-6, "{name}: {got} vs {want}");
            assert_eq!(swept.face_count(), path.len(), "{name}: a wall for each segment");
        }
        // Farther to the right than the path is long, no wall comes near its mitre: the two walls
        // lie past it whole, and are left as they are, not refused.
        let strip = vec![Seg2::Line { a: Vec2::new(15.0, -1.0), b: Vec2::new(15.0, 1.0) }];
        assert_eq!(sweep_sheet(&Plane::XZ, &[strip], &[up, over]).unwrap().face_count(), 2);
    }

    /// A line drawn part way along a path is swept along the whole path, as the solid sweep's
    /// profile is, and gives the walls it gives when drawn at the path's start (#2816): on the
    /// straight leg and in the bend, round a smooth bend and round a corner, turning with the
    /// path, only moving along it, and twisted. A line drawn 3 before the start keeps that lead.
    #[test]
    fn a_line_part_way_along_the_path_is_swept_along_all_of_it() {
        use crate::{PathSeg, SweepOptions, SweepOrientation};
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};
        let line = vec![Seg2::Line { a: Vec2::new(-1.0, 0.5), b: Vec2::new(9.0, 0.5) }];
        let up = PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 5.0) };
        let centre = Vec3::new(0.0, 5.0, 5.0);
        let bend = PathSeg::Arc { a: Vec3::new(0.0, 0.0, 5.0), center: centre, axis: -Vec3::X, angle: FRAC_PI_2 };
        let over = PathSeg::Line { a: Vec3::new(0.0, 0.0, 5.0), b: Vec3::new(0.0, 5.0, 5.0) };
        let at = |z: f64| Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY };
        // The plane the start's plane is turned to half way round the bend.
        let out = Vec3::new(0.0, -FRAC_PI_4.det_cos(), FRAC_PI_4.det_sin());
        let in_bend = Plane { origin: centre + out * 5.0, x: Vec3::X, y: -out };
        let follow = SweepOptions::default();
        let moved = SweepOptions { orientation: SweepOrientation::Parallel, ..SweepOptions::default() };
        let twisted = SweepOptions { twist: 0.5, ..SweepOptions::default() };
        let extent = |plane: &Plane, path: &[PathSeg], ctl: &SweepOptions| {
            let b = sweep_sheet_with(plane, std::slice::from_ref(&line), path, ctl).unwrap();
            assert!(b.is_surface());
            let m = measure(&b).unwrap();
            (m.area, m.bbox.min, m.bbox.max)
        };
        for (name, path, ctl, planes) in [
            ("straight", vec![up], &follow, vec![at(1.0), at(4.0), at(5.0)]),
            ("bend", vec![up, bend], &follow, vec![at(1.0), at(4.0), in_bend]),
            ("corner", vec![up, over], &follow, vec![at(1.0), at(4.0)]),
            ("moved only", vec![up], &moved, vec![at(1.0), at(4.0)]),
            ("twisted", vec![up], &twisted, vec![at(1.0), at(4.0)]),
        ] {
            let (area, lo, hi) = extent(&Plane::XY, &path, ctl);
            for plane in planes {
                let (a, l, h) = extent(&plane, &path, ctl);
                assert!(
                    rel(a, area) < 1e-6 && l.dist(lo) < 1e-6 && h.dist(hi) < 1e-6,
                    "{name} from {:?}: {a} {l:?} {h:?}, not {area} {lo:?} {hi:?}",
                    plane.origin
                );
            }
        }
        let (area, lo, hi) = extent(&at(-3.0), &[up], &follow);
        assert!(rel(area, 50.0) < 1e-9 && (lo.z + 3.0).abs() < 1e-6 && (hi.z - 2.0).abs() < 1e-6, "{area} {lo:?} {hi:?}");
    }

    /// A profile kept parallel to itself round a sharp corner slides on without a mitre: a wall for
    /// each line and each profile segment, joined at the corner. Its area is the line's travel
    /// square to it, times its length: an upright line 2 long goes along both legs whole, one 2 long
    /// in x travels 10 in y on each leg of (0, 0), (0, 10), (10, 20), and none of (0, 10) to (25, 10).
    #[test]
    fn a_profile_kept_parallel_round_a_corner_joins_its_walls_there() {
        let options = crate::SweepOptions { orientation: crate::SweepOrientation::Parallel, ..crate::SweepOptions::default() };
        let path = |points: &[(f64, f64)]| -> Vec<crate::PathSeg> {
            points.windows(2).map(|w| crate::PathSeg::Line { a: Vec3::new(w[0].0, w[0].1, 0.0), b: Vec3::new(w[1].0, w[1].1, 0.0) }).collect()
        };
        let upright = vec![Seg2::Line { a: Vec2::new(0.0, -1.0), b: Vec2::new(0.0, 1.0) }];
        let level = vec![Seg2::Line { a: Vec2::new(-1.0, 0.0), b: Vec2::new(1.0, 0.0) }];
        let cases = [
            (&upright, path(&[(0.0, 0.0), (0.0, 10.0), (10.0, 20.0)]), 2, 2.0 * (10.0 + 200f64.sqrt())),
            (&upright, path(&[(0.0, 0.0), (0.0, 10.0), (25.0, 10.0)]), 2, 70.0),
            (&upright, path(&[(0.0, 0.0), (0.0, 10.0), (25.0, 10.0), (25.0, -5.0)]), 3, 100.0),
            (&level, path(&[(0.0, 0.0), (0.0, 10.0), (10.0, 20.0)]), 2, 40.0),
        ];
        for (profile, path, walls, want) in cases {
            let body = sweep_sheet_with(&Plane::XZ, std::slice::from_ref(profile), &path, &options).unwrap();
            let area = measure(&body).unwrap().area;
            assert!((area - want).abs() < 1e-9 * want, "{path:?}: {area}, not {want}");
            // One wall more for each leg, and the edge the walls share at each corner is one.
            assert_eq!((body.face_count(), body.edge_count()), (walls, 3 * walls + 1), "{path:?}");
        }
        // Straight back along itself the second wall would lie on the first.
        let back = path(&[(0.0, 0.0), (0.0, 10.0), (0.0, 4.0)]);
        let refused = sweep_sheet_with(&Plane::XZ, &[upright], &back, &options).unwrap_err();
        assert!(refused.to_string().contains("turns back on itself"), "{refused}");
    }

    /// A line swept along a closed 3D sketch spline (eight fit points round a circle of radius 20)
    /// follows the spline exactly: one wall, closed round the path, not a wall along each line of
    /// the spline's samples (#17828). In a plane, the line square to it, the wall is a band of the
    /// line's length times the spline's: its length from its exact spans, not its samples.
    #[test]
    fn sweep_sheet_along_a_closed_spline_is_one_closed_wall() {
        use crate::{PointPath, PointPiece, SpaceBezier, SweepOptions};
        let ring = |z: &dyn Fn(usize) -> f64| -> Vec<Vec3> {
            (0..=8)
                .map(|i| {
                    let t = std::f64::consts::TAU * (i % 8) as f64 / 8.0;
                    Vec3::new(20.0 * t.det_cos(), 20.0 * t.det_sin(), z(i % 8))
                })
                .collect()
        };
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 5.0) }];
        let flat = ring(&|_| 0.0);
        let path = PointPath { pieces: vec![PointPiece::Spline { fit: flat.clone(), reversed: false }] };
        // The profile stands on the path's start, square to it: x out from the centre, y up.
        let plane = Plane { origin: Vec3::new(20.0, 0.0, 0.0), x: Vec3::X, y: Vec3::Z };
        let band = sweep_sheet_point_path_with(&plane, std::slice::from_ref(&line), &path, &SweepOptions::default()).unwrap();
        let length: f64 =
            solidcraft_geom::catmull_rom::beziers(&flat).unwrap().into_iter().map(|p| SpaceBezier::cubic(p).unwrap().length().unwrap()).sum();
        // One wall, its two ends one seam: the seam and the line's two ends round the path.
        assert!(band.is_surface() && band.face_count() == 1 && band.edge_count() == 3, "{} faces, {} edges", band.face_count(), band.edge_count());
        let area = measure(&band).unwrap().area;
        assert!(rel(area, 5.0 * length) < 1e-6, "{area} vs {}", 5.0 * length);
        // As the reported path: the fit points up and down by 5 in turn, a line out from it in
        // the plane of the path's start. Its frame closes round the path, so the wall does too.
        let wavy = ring(&|i| if i % 2 == 0 { 9.0 } else { 4.0 });
        let path = PointPath { pieces: vec![PointPiece::Spline { fit: wavy, reversed: false }] };
        let flat_at = Plane { origin: Vec3::new(0.0, 0.0, 9.0), x: Vec3::X, y: Vec3::Y };
        let radial = vec![Seg2::Line { a: Vec2::new(20.0, 0.0), b: Vec2::new(28.0, 0.0) }];
        let wall = sweep_sheet_point_path_with(&flat_at, &[radial], &path, &SweepOptions::default()).unwrap();
        assert!(wall.is_surface() && wall.face_count() == 1 && wall.edge_count() == 3, "{} faces, {} edges", wall.face_count(), wall.edge_count());
    }

    #[test]
    fn sweep_sheet_refuses_bad_input() {
        use crate::PathSeg;
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let up = PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 5.0) };
        assert!(sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[]).is_err());
        assert!(sweep_sheet(&Plane::XY, &[], &[up]).is_err());
        assert!(sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[PathSeg::Line { a: Vec3::ZERO, b: Vec3::ZERO }]).is_err());
        let no_axis = PathSeg::Arc { a: Vec3::ZERO, center: Vec3::new(0.0, 5.0, 0.0), axis: Vec3::ZERO, angle: 1.0 };
        assert!(sweep_sheet(&Plane::XY, std::slice::from_ref(&line), &[no_axis]).is_err());
        assert!(sweep_sheet_points(&Plane::XY, std::slice::from_ref(&line), &[Vec3::ZERO]).is_err());
        assert!(sweep_sheet_points(&Plane::XY, std::slice::from_ref(&line), &[Vec3::ZERO, Vec3::new(f64::NAN, 0.0, 0.0)]).is_err());
        let nan = crate::PointPath::polyline(vec![Vec3::ZERO, Vec3::new(0.0, 0.0, f64::NAN), Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 10.0)]);
        assert!(sweep_sheet_point_path_with(&Plane::XY, std::slice::from_ref(&line), &nan, &crate::SweepOptions::default()).is_err());
    }

    /// A lofted sheet's walls face the side Surface Extrude's would at the first section: a cone
    /// between two circles faces out from its axis, in either section order and with a circle
    /// drawn either way round, as a solid loft's faces do; a strip between two lines faces its
    /// first line's direction crossed with the sketch normal. The legacy build faces the cone in.
    #[test]
    fn loft_sheet_faces_follow_the_first_section() {
        use std::f64::consts::TAU;
        let at = |z: f64| Plane::XY.offset(z);
        let circle = |r: f64, sweep: f64| vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep }];
        // The unit normal of the face of `body` whose surface passes through `p`.
        let normal = |body: &Body, p: Vec3| {
            let faces = crate::blend::Faces::of(body).unwrap();
            let on = |f: usize| {
                let surface = ExactSurface::new(faces.rec.faces.get(f)?.parameters()).ok()?;
                surface.point(surface.project(p, None, 1e-6)?).filter(|q| q.dist(p) < 1e-6)
            };
            let found: Vec<Vec3> = (0..faces.rec.faces.len()).filter(|f| on(*f).is_some()).filter_map(|f| faces.normal_at(f, p, 1e-6)).collect();
            assert_eq!(found.len(), 1, "one face through {p:?}: {found:?}");
            found[0]
        };
        // On the cone from radius 10 at z = 0 to radius 6 at z = 20, its outward normal.
        let (p, out) = (Vec3::new(0.0, 7.6923, 11.5385), Vec3::new(0.0, 5.0, 1.0).normalized().unwrap());
        let on_cone = Vec3::new(0.0, 10.0 - 4.0 * p.z / 20.0, p.z);
        for (a, b) in [((0.0, 10.0, TAU), (20.0, 6.0, TAU)), ((20.0, 6.0, TAU), (0.0, 10.0, TAU)), ((0.0, 10.0, -TAU), (20.0, 6.0, -TAU))] {
            let cone = loft_sheet(&[(at(a.0), circle(a.1, a.2)), (at(b.0), circle(b.1, b.2))]).unwrap();
            let n = normal(&cone, on_cone);
            assert!(n.dot(out) > 0.999, "{a:?} to {b:?}: {n:?}");
        }
        let legacy =
            loft_sheet_with_rails_legacy_sides(&[(at(0.0), circle(10.0, TAU)), (at(20.0), circle(6.0, TAU))], &[], &[], crate::RailFit::Scale)
                .unwrap();
        assert!(normal(&legacy, on_cone).dot(out) < -0.999);
        let line = |a: f64, b: f64| Seg2::Line { a: Vec2::new(a, 0.0), b: Vec2::new(b, 0.0) };
        for (first, side) in [(line(0.0, 10.0), -1.0), (line(10.0, 0.0), 1.0)] {
            let strip = loft_sheet(&[(at(0.0), vec![first]), (at(5.0), vec![line(0.0, 10.0)])]).unwrap();
            let n = normal(&strip, Vec3::new(5.0, 0.0, 2.5));
            assert!((n.y - side).abs() < 1e-9, "{first:?}: {n:?}");
        }
    }

    /// The faces of `body` that `p` lies on, each with its outward normal there.
    fn normals_at(body: &Body, p: Vec3) -> Vec<(usize, Vec3)> {
        let faces = crate::blend::Faces::of(body).unwrap();
        let at = solidcore_ops::query::Query::new(body.record()).faces_at(p, 1e-6);
        at.into_iter().map(|(_, f)| (f, faces.normal_at(f, p, 1e-6).unwrap())).collect()
    }

    /// A lofted sheet of several faces faces one way (#36364). One curve with two corners,
    /// (0, 0) to (10, 0) to (10, 10) to (20, 10), is skinned into three flat walls, of which only
    /// the middle one holds the curve's middle. Along the curve they face its direction crossed
    /// with +z, so -y, +x and -y, and the other way round when it runs backwards, whether the
    /// loft goes up or down. The walls keep the order and the names the skin made them with, and
    /// the sheet thickens.
    #[test]
    fn loft_sheet_faces_split_from_one_curve_face_one_way() {
        let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (20.0, 10.0)];
        // the middles of the three walls of a loft 5 high, and the way they face
        let walls = [
            (Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
            (Vec3::new(10.0, 5.0, 0.0), Vec3::X),
            (Vec3::new(15.0, 10.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
        ];
        for (backwards, height) in [(false, 5.0), (false, -5.0), (true, 5.0), (true, -5.0)] {
            let section = |z: f64, number: usize| {
                let mut ctrl: Vec<[f64; 4]> = corners.iter().map(|(x, y)| [*x, *y, z, 1.0]).collect();
                if backwards {
                    ctrl.reverse();
                }
                let segs = ctrl.windows(2).map(|w| Seg2::Line { a: Vec2::new(w[0][0], w[0][1]), b: Vec2::new(w[1][0], w[1][1]) }).collect();
                let curve = solidcraft_geom::bspline::CurveN { degree: 1, knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0], ctrl };
                crate::loft_rails::Section {
                    plane: Some(Plane::XY.offset(z)),
                    curves: vec![curve],
                    numbers: vec![vec![number]],
                    segs,
                    pieces: vec![3],
                }
            };
            let matched = [section(0.0, 0), section(height, 1)];
            let rows: Vec<_> = matched.iter().map(|s| s.curves.clone()).collect();
            let build = |faced: bool| {
                let (r, sources) = imp::lofted(&rows, [Default::default(); 2], false, false).unwrap();
                named_sheet(r, sources, &matched, false, faced).unwrap()
            };
            // each face's wall (by its place in `walls`) and its normal there
            let faces = |body: &Body| -> Vec<(usize, Vec3)> {
                let on = |f: usize| {
                    let at = |(p, _): &(Vec3, Vec3)| normals_at(body, *p + Vec3::Z * (0.5 * height)).into_iter().find(|(g, _)| *g == f);
                    walls.iter().enumerate().find_map(|(k, w)| Some((k, at(w)?.1))).unwrap()
                };
                (0..body.face_count()).map(on).collect()
            };
            let (plain, sheet) = (build(false), build(true));
            let what = format!("backwards {backwards}, height {height}");
            assert_eq!(sheet.face_count(), 3, "{what}");
            let order = |b: &Body| faces(b).iter().map(|(k, _)| *k).collect::<Vec<_>>();
            assert_eq!(order(&sheet), order(&plain), "{what}");
            assert_eq!(faces_from(&sheet), vec![vec![0, 1]; 3], "{what}");
            for (k, n) in faces(&sheet) {
                let want = walls[k].1 * if backwards { -1.0 } else { 1.0 };
                assert!(n.dist(want) < 1e-9, "{what}, wall {k}: {n:?}");
            }
            // 30 along the curve and 5 high; 1 thick, a mitre adds a square at one corner and
            // takes one off at the other
            let solid = thicken(&sheet, 1.0, false).unwrap();
            assert!(rel(measure(&solid).unwrap().volume, 150.0) < 1e-9, "{what}: {}", measure(&solid).unwrap().volume);
        }
    }

    /// A loft from a regular outline (corners 20 out) to a circle 40 above it, thickened by 1
    /// (#41241). Beside a corner the two walls touch at the circle, and there the crossing of their
    /// offsets turned onto its other branch: from seven sides to a circle of radius 12 or 17 the
    /// wall was refused for that kink. The fast run still refuses it, for the certified run that
    /// follows, which takes the rules for touching walls. The issue's own loft, from a hexagon
    /// inwards, is built by the usual rules.
    ///
    /// The volumes are the walls' slabs by Steiner's formula: ended at the mirror planes through
    /// the edges inwards, and with the wedges d^2 tan(theta / 2) along each edge outwards.
    #[test]
    fn a_loft_from_corners_to_a_circle_thickens() {
        use crate::validation::{Validation, check_kept, validating};
        for (sides, radius, t, want, fast) in
            [(6, 15.0, -1.0, 4136.198, true), (7, 12.0, 1.0, 4021.9873 + 76.5068, false), (7, 17.0, 1.0, 4604.4210 + 68.7290, false)]
        {
            let what = format!("{sides} sides to {radius}, by {t}");
            let corner = |i: usize| {
                let a = std::f64::consts::TAU * (i % sides) as f64 / sides as f64;
                Vec2::new(20.0 * cad_geom::det::cos(a), 20.0 * cad_geom::det::sin(a))
            };
            let outline = (0..sides).map(|i| Seg2::Line { a: corner(i), b: corner(i + 1) }).collect();
            let circle = Loop2::circle_from(Vec2::ZERO, radius, 0.0).segs;
            let joins = [vec![false; sides], (0..circle.len()).map(|i| i > 0).collect()];
            let shape = LoftShape { homogeneous_spacing: true, steady_halves: true, ..LoftShape::default() };
            let secs = [(Plane::XY, outline), (Plane::XY.offset(40.0), circle)];
            let sheet = loft_sheet_shaped(&secs, &joins, &[], crate::RailFit::Scale, true, &shape).unwrap();
            let built = |rigor| {
                crate::with_rigor(rigor, || {
                    validating(Validation::EachFeature, || {
                        let made = thicken(&sheet, t, false)?;
                        check_kept(&made).map(|()| made)
                    })
                    .0
                })
            };
            let quick = built(crate::rigor::Rigor::Fast);
            assert_eq!(quick.is_ok(), fast, "{what}: {:?}", quick.err());
            let solid = built(crate::rigor::Rigor::Certified).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!((solid.validity(), solid.face_count()), (vec![], 4 * sides), "{what}");
            let volume = measure(&solid).unwrap().volume;
            assert!(rel(volume, want) < 2e-5, "{what}: {volume}");
        }
    }

    /// Two walls that leave the first section's plane to both sides: from (0, 0) to (10, 0) to
    /// (10, 10) at z = 0, to a chain in a tilted plane, at z = 5 along the first wall and falling
    /// to z = -15 along the second. The sheet still faces one way (#36364): the way its first
    /// wall does, +x crossed with +z, so -y.
    #[test]
    fn loft_sheet_walls_leaving_to_both_sides_face_one_way() {
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let fall = Vec3::new(0.0, 10.0, -20.0);
        let tilted = Plane::new(Vec3::new(0.0, 0.0, 5.0), Vec3::X, fall.normalized().unwrap()).unwrap();
        let first = vec![line([0.0, 0.0], [10.0, 0.0]), line([10.0, 0.0], [10.0, 10.0])];
        let second = vec![line([0.0, 0.0], [13.0, 0.0]), line([13.0, 0.0], [13.0, fall.len()])];
        let sheet = loft_sheet(&[(Plane::XY, first), (tilted, second)]).unwrap();
        assert_eq!(sheet.face_count(), 2);
        assert_eq!(solidcore_ops::record_check::faces_facing_apart(sheet.record()), None);
        // only the first wall lies in y = 0 there
        let normals: Vec<Vec3> = normals_at(&sheet, Vec3::new(5.0, 0.0, 2.5)).into_iter().map(|(_, n)| n).collect();
        assert!(matches!(normals[..], [n] if n.dist(Vec3::new(0.0, -1.0, 0.0)) < 1e-9), "{normals:?}");
    }

    /// A first wall in the section's own plane has no side, so the next one decides (#36364).
    /// (0, 0, 0) to (10, 0, 0) to (10, 10, 0) is lofted to (0, -5, 0), (15, -5, 0), (15, 5, ±10):
    /// the first wall is flat in z = 0. The second runs along +y, so it is to face +y crossed with
    /// +z, +x. At its middle, (12.5, 2.5, ±2.5), it runs (5, -5, ±5) across and (0, 10, ±5)
    /// along, whose cross product is (-75, -25, 50) where it rises and (75, 25, 50) where it falls.
    /// So the skin faces -x where it rises, and is turned, to (3, 1, -2)/√14, and faces +x where it
    /// falls, and stays, (3, 1, 2)/√14. The same in a tilted plane, where rounding leaves the first
    /// wall's normal not quite square to the side asked for.
    #[test]
    fn loft_sheet_first_wall_in_the_sections_plane_leaves_the_side_to_the_next() {
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        for plane in [Plane::XY, Plane::from_normal(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap()] {
            let world = |x: f64, y: f64, z: f64| plane.x * x + plane.y * y + plane.normal() * z;
            for up in [1.0, -1.0] {
                let tilted = Plane::new(world(0.0, -5.0, 0.0), plane.x, world(0.0, 1.0, up).normalized().unwrap()).unwrap();
                let first = vec![line([0.0, 0.0], [10.0, 0.0]), line([10.0, 0.0], [10.0, 10.0])];
                let second = vec![line([0.0, 0.0], [15.0, 0.0]), line([15.0, 0.0], [15.0, 200f64.sqrt()])];
                let sheet = loft_sheet(&[(plane, first), (tilted, second)]).unwrap();
                assert_eq!(sheet.face_count(), 2);
                assert_eq!(solidcore_ops::record_check::faces_facing_apart(sheet.record()), None);
                let normals: Vec<Vec3> = normals_at(&sheet, world(12.5, 2.5, 2.5 * up)).into_iter().map(|(_, n)| n).collect();
                let want = world(3.0, 1.0, -2.0 * up) * (1.0 / 14f64.sqrt());
                assert!(matches!(normals[..], [n] if n.dist(want) < 1e-6), "{up}: {normals:?} against {want:?}");
            }
        }
    }

    /// Sheets lofted between open lines and closed loops: a ruled strip (even when the second
    /// line runs the other way, or is in two pieces: one flat face, the first line split in half
    /// to match and both halves in one skin), a smooth strip through three, the walls between two
    /// squares, and a cylinder through three circles.
    #[test]
    fn loft_sheet_areas() {
        use std::f64::consts::PI;
        let at = |z: f64| Plane::XY.offset(z);
        let line = |a: f64, b: f64| Seg2::Line { a: Vec2::new(a, 0.0), b: Vec2::new(b, 0.0) };
        let area = |b: &Body| measure(b).unwrap().area;
        let strip = loft_sheet(&[(at(0.0), vec![line(0.0, 10.0)]), (at(5.0), vec![line(0.0, 10.0)])]).unwrap();
        assert!(strip.is_surface() && rel(area(&strip), 50.0) < 1e-6, "{}", area(&strip));
        let turned = loft_sheet(&[(at(0.0), vec![line(0.0, 10.0)]), (at(5.0), vec![line(10.0, 0.0)])]).unwrap();
        assert!(rel(area(&turned), 50.0) < 1e-6, "not twisted: {}", area(&turned));
        let pieces = loft_sheet(&[(at(0.0), vec![line(0.0, 10.0)]), (at(5.0), vec![line(0.0, 5.0), line(5.0, 10.0)])]).unwrap();
        assert!(rel(area(&pieces), 50.0) < 1e-6 && pieces.face_count() == 1, "{}", area(&pieces));
        let three = loft_sheet(&[(at(0.0), vec![line(0.0, 10.0)]), (at(5.0), vec![line(0.0, 10.0)]), (at(10.0), vec![line(0.0, 10.0)])]).unwrap();
        assert!(rel(area(&three), 100.0) < 1e-3, "{}", area(&three)); // (measured on meshes)
        let sq = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]);
        let walls = loft_sheet(&[(at(0.0), sq.segs.clone()), (at(4.0), sq.segs.clone())]).unwrap();
        assert!(walls.is_surface() && walls.face_count() == 4 && rel(area(&walls), 160.0) < 1e-6, "{}", area(&walls));
        let circle = Loop2::circle(Vec2::ZERO, 2.0).segs;
        let tube = loft_sheet(&[(at(0.0), circle.clone()), (at(5.0), circle.clone()), (at(10.0), circle)]).unwrap();
        assert!(tube.is_surface());
        let want = 2.0 * PI * 2.0 * 10.0;
        assert!(rel(area(&tube), want) < 2e-3, "{} vs {want}", area(&tube)); // (measured on meshes)
    }

    /// A sheet lofted through three open sections of two cubics each, meeting tangent at x = 5
    /// at a height and with handles that change from one plane to the next, is one sheet: its
    /// two walls share the seam between them (#14048, where each column was skinned on its own
    /// and the walls ended up to 0.33 mm apart, with an edge of their own each). Split Body by
    /// either wall then cuts a box it crosses into two closed bodies, each the box's five faces
    /// it reaches and the two walls' pieces, whose volumes add up to the box.
    #[test]
    fn loft_sheet_walls_through_three_sections_share_their_seam() {
        let at = |z: f64| Plane::XY.offset(z);
        // y at the ends and at the join, the join's handles to the left and to the right
        let chain = |ends: f64, join: f64, left: f64, right: f64| {
            let p = Vec2::new;
            vec![
                Seg2::Cubic { p0: p(0.0, ends), p1: p(2.0, ends), p2: p(5.0 - left, join), p3: p(5.0, join) },
                Seg2::Cubic { p0: p(5.0, join), p1: p(5.0 + right, join), p2: p(8.0, ends), p3: p(10.0, ends) },
            ]
        };
        let sheet =
            loft_sheet(&[(at(0.0), chain(0.0, 0.0, 1.0, 1.0)), (at(5.0), chain(1.0, 6.0, 3.0, 0.5)), (at(10.0), chain(0.0, 2.0, 0.5, 2.5))]).unwrap();
        let r = sheet.record();
        assert_eq!((r.faces.len(), r.edges.len(), r.vertices.len()), (2, 7, 6), "the walls share one seam");
        assert_eq!(r.edges.iter().filter(|e| e.uses.len() == 1).count(), 6, "free edges: the sheet's rim only");
        let bx = crate::box_solid(Vec3::new(1.0, -5.0, 1.0), Vec3::new(9.0, 10.0, 9.0)).unwrap();
        for face in 0..2 {
            let parts = crate::split_body(&bx, &crate::SplitTool::Face { body: &sheet, face }).unwrap();
            let got: Vec<_> = parts.iter().map(|b| (!b.is_surface(), b.face_count(), b.lumps().unwrap().len())).collect();
            assert_eq!(got, vec![(true, 7, 1); 2], "split by wall {face}");
            let v: f64 = parts.iter().map(|b| measure(b).unwrap().volume).sum();
            assert!(rel(v, 8.0 * 15.0 * 8.0) < 1e-9, "split by wall {face}: {v}");
        }
    }

    #[test]
    fn loft_sheet_refuses_bad_input() {
        let at = |z: f64| Plane::XY.offset(z);
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let sq = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0)]).segs;
        assert!(loft_sheet(&[(at(0.0), line.clone())]).is_err(), "one section");
        assert!(loft_sheet(&[(at(0.0), line.clone()), (at(1.0), sq)]).is_err(), "open and closed");
        assert!(loft_sheet(&[(at(0.0), line.clone()), (at(1.0), vec![])]).is_err(), "an empty section");
        let gap = vec![line[0], Seg2::Line { a: Vec2::new(11.0, 0.0), b: Vec2::new(12.0, 0.0) }];
        assert!(loft_sheet(&[(at(0.0), line.clone()), (at(1.0), gap)]).is_err(), "a section with a gap");
        let nan = vec![Seg2::Line { a: Vec2::new(f64::NAN, 0.0), b: Vec2::new(1.0, 0.0) }];
        assert!(loft_sheet(&[(at(0.0), line), (at(1.0), nan)]).is_err());
    }

    #[test]
    fn extrude_sheet_refuses_bad_input() {
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        assert!(extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, 0.0).is_err());
        assert!(extrude_sheet(&Plane::XY, std::slice::from_ref(&line), 0.0, f64::NAN).is_err());
        assert!(extrude_sheet(&Plane::XY, &[], 0.0, 1.0).is_err());
        assert!(extrude_sheet(&Plane::XY, &[vec![]], 0.0, 1.0).is_err());
        let gap = vec![line[0], Seg2::Line { a: Vec2::new(11.0, 0.0), b: Vec2::new(12.0, 0.0) }];
        assert!(extrude_sheet(&Plane::XY, &[gap], 0.0, 1.0).is_err());
        let nan = vec![Seg2::Line { a: Vec2::new(0.0, f64::NAN), b: Vec2::new(1.0, 0.0) }];
        assert!(extrude_sheet(&Plane::XY, &[nan], 0.0, 1.0).is_err());
    }

    /// A box taken apart into its six faces (each a 10 × 10 surface) and stitched back into
    /// the same solid; two picked faces come off on their own, the other four stay together;
    /// a one-face body has nothing to take apart.
    #[test]
    fn unstitch_a_box_and_stitch_it_back() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (pieces, rest) = unstitch(&b, &[]).unwrap();
        assert!(rest.is_none() && pieces.len() == 6);
        for p in &pieces {
            assert!(p.is_surface() && p.face_count() == 1 && rel(measure(p).unwrap().area, 100.0) < 1e-9);
        }
        let back = stitch(&pieces.iter().collect::<Vec<_>>(), 1e-6).unwrap();
        assert!(!back.is_surface() && rel(measure(&back).unwrap().volume, 1000.0) < 1e-9);
        let (two, rest) = unstitch(&b, &[Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 5.0, 0.0)]).unwrap();
        let rest = rest.unwrap();
        assert!(two.len() == 2 && rest.is_surface() && rest.face_count() == 4);
        assert!(unstitch(&two[0], &[]).is_err());
    }

    /// The four walls of a 20 mm square tube (#34051): one sheet of 4 faces, 12 edges (4 between
    /// the walls, 8 round the rims, all 8 open) and 8 vertices.
    fn square_tube() -> Body {
        use solidcore_record::{Seg2, Vec2};
        let corners = [Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)];
        let segs: Vec<Seg2> = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
        extrude_sheet(&Plane::XY, &[segs], 0.0, 20.0).unwrap()
    }

    /// Faces, edges, vertices and open edges of a body.
    fn counts(b: &Body) -> (usize, usize, usize, usize) {
        let r = b.record();
        (r.faces.len(), r.edges.len(), r.vertices.len(), b.open_edge_count().unwrap())
    }

    /// The tube opened along its edge at (0, 0) (#34051): that edge becomes one open edge on each
    /// of its two walls (12 + 1 = 13 edges, 8 + 2 = 10 open), both from (0, 0, 0) to (0, 0, 20),
    /// so 20 long; each of its ends, where only the cut joined the two walls, becomes two vertices
    /// (8 + 2 = 10). The walls stay one body, 4 × 20 × 20 = 1600 mm², each face the tube's own.
    /// Opened along the opposite edge at (20, 20) too, it falls into two Ls of two walls, each
    /// 2 × 400 = 800 mm² with 1 shared edge, 2 cut edges and 4 rim edges (7, 6 of them open) and
    /// 6 vertices; the L holding the tube's first face keeps the tube's place.
    #[test]
    fn a_tube_opened_along_an_edge_stays_one_body() {
        let tube = square_tube();
        assert_eq!(counts(&tube), (4, 12, 8, 8));
        let (pieces, rest) = unstitch_edges(&tube, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        let open = rest.unwrap();
        assert!(pieces.is_empty());
        assert_eq!(counts(&open), (4, 13, 10, 10));
        assert!(open.is_surface() && rel(measure(&open).unwrap().area, 1600.0) < 1e-9);
        let r = open.record();
        let at = |v: u32| v3(r.vertices[v as usize].point);
        let cut: Vec<f64> = r
            .edges
            .iter()
            .filter(|e| e.uses.len() == 1 && e.vertices.iter().all(|&v| at(v).x.abs() < 1e-9 && at(v).y.abs() < 1e-9))
            .map(|e| at(e.vertices[0]).dist(at(e.vertices[1])))
            .collect();
        assert_eq!(cut.len(), 2);
        assert!(cut.iter().all(|l| (l - 20.0).abs() < 1e-9), "{cut:?}");
        // Both cut edges come from the one edge of the tube at (0, 0), the others from their own.
        let kept = open.history().unwrap();
        assert!(kept.faces.iter().all(|f| f.change == Change::Kept));
        let t = tube.record();
        let on_axis = |r: &Brep, e: &b::Edge| {
            e.vertices.iter().all(|&v| v3(r.vertices[v as usize].point).x.abs() < 1e-9 && v3(r.vertices[v as usize].point).y.abs() < 1e-9)
        };
        let axis = t.edges.iter().position(|e| on_axis(t, e)).unwrap();
        let from: Vec<&[EdgeOrigin]> = (0..r.edges.len()).filter(|&i| on_axis(r, &r.edges[i])).map(|i| kept.edges[i].origins.as_slice()).collect();
        assert_eq!(from, vec![[EdgeOrigin::Edge { operand: 0, edge: axis }].as_slice(); 2]);

        let (pieces, rest) = unstitch_edges(&tube, &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(20.0, 20.0, 10.0)]).unwrap();
        let rest = rest.unwrap();
        assert_eq!(pieces.len(), 1);
        for l in [&rest, &pieces[0]] {
            assert_eq!(counts(l), (2, 7, 6, 6));
            assert!(rel(measure(l).unwrap().area, 800.0) < 1e-9);
        }
    }

    /// An edge picked that bounds one face only is open already: refused, naming the point. The
    /// same edge picked twice opens once. A pick near no edge is refused.
    #[test]
    fn an_open_edge_is_not_opened_again() {
        let tube = square_tube();
        let rim = unstitch_edges(&tube, &[Vec3::new(10.0, 0.0, 0.0)]).unwrap_err();
        assert!(rim.to_string().contains("the edge at (10.000, 0.000, 0.000) bounds one face only"), "{rim}");
        let (_, once) = unstitch_edges(&tube, &[Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 0.0, 15.0)]).unwrap();
        assert_eq!(counts(&once.unwrap()), (4, 13, 10, 10));
        let (_, open) = unstitch_edges(&tube, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        assert!(unstitch_edges(&open.unwrap(), &[Vec3::new(0.0, 0.0, 10.0)]).is_err());
        assert!(unstitch_edges(&tube, &[Vec3::new(500.0, 500.0, 500.0)]).is_err());
        assert!(unstitch_edges(&tube, &[]).is_err());
    }

    /// A 20 mm box opened along one edge: a surface body of its 6 faces, 6 × 400 = 2400 mm², the
    /// cut edge open on each of its two faces (12 + 1 = 13 edges, 2 open). Its ends keep their
    /// vertices (8): the third face at each corner still joins the two walls round it.
    #[test]
    fn a_box_opened_along_an_edge_is_one_surface_body() {
        let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let (pieces, rest) = unstitch_edges(&b, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        let open = rest.unwrap();
        assert!(pieces.is_empty() && open.is_surface());
        assert_eq!(counts(&open), (6, 13, 8, 2));
        assert!(rel(measure(&open).unwrap().area, 2400.0) < 1e-9);
    }

    /// An L of two walls (#34051), 50 and 80 long and 40 high, opened along the edge they share:
    /// two bodies of one wall each, 50 × 40 = 2000 and 80 × 40 = 3200 mm², as Unstitch taking
    /// either face out leaves them.
    #[test]
    fn an_l_opened_along_its_corner_is_two_bodies_as_unstitched_faces() {
        use solidcore_record::{Seg2, Vec2};
        let l = vec![Seg2::Line { a: Vec2::new(0.0, 50.0), b: Vec2::new(0.0, 0.0) }, Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(80.0, 0.0) }];
        let l = extrude_sheet(&Plane::XY, &[l], 0.0, 40.0).unwrap();
        let areas = |bodies: Vec<Body>| {
            let mut a: Vec<f64> = bodies.iter().map(|b| measure(b).unwrap().area).collect();
            a.sort_by(f64::total_cmp);
            a
        };
        let (pieces, rest) = unstitch_edges(&l, &[Vec3::new(0.0, 0.0, 20.0)]).unwrap();
        let opened = areas(pieces.into_iter().chain(rest).collect());
        let (pieces, rest) = unstitch(&l, &[Vec3::new(40.0, 0.0, 20.0)]).unwrap();
        let taken = areas(pieces.into_iter().chain(rest).collect());
        assert_eq!((opened.len(), taken.len()), (2, 2));
        for (k, want) in [2000.0, 3200.0].into_iter().enumerate() {
            assert!(rel(opened[k], want) < 1e-9 && rel(taken[k], want) < 1e-9, "{opened:?} {taken:?}");
        }
    }

    /// A whole turn of a 10 mm circle extruded 20 (#34051): one face whose seam at (10, 0) it uses
    /// twice, its two rims closed edges each from one vertex on the seam (3 edges, 2 vertices, the
    /// 2 rims open). Opened along the seam: the seam an edge for each use (4 edges, 2 more open),
    /// and each rim's ends, joined only through the seam, apart (2 + 2 = 4 vertices). The area
    /// stays 2π × 10 × 20.
    #[test]
    fn a_whole_turn_opened_along_its_seam_stays_one_sheet() {
        use solidcore_record::{Seg2, Vec2};
        let circle = vec![Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: std::f64::consts::TAU }];
        let tube = extrude_sheet(&Plane::XY, &[circle], 0.0, 20.0).unwrap();
        assert_eq!(counts(&tube), (1, 3, 2, 2));
        assert!(tube.record().edges.iter().any(|e| e.uses.len() == 2 && e.uses[0].face == e.uses[1].face));
        let (pieces, rest) = unstitch_edges(&tube, &[Vec3::new(10.0, 0.0, 10.0)]).unwrap();
        let slit = rest.unwrap();
        assert!(pieces.is_empty());
        assert_eq!(counts(&slit), (1, 4, 4, 4));
        assert!(rel(measure(&slit).unwrap().area, std::f64::consts::TAU * 200.0) < 1e-6);
    }

    /// A solid cylinder of radius 10 and height 20 (3 faces; 3 edges: two rims and the side's
    /// seam; 2 vertices) opened along its bottom rim (#34051), a closed edge and the bottom cap's
    /// only edge: the cap comes off as a surface body of its own, a disc of area π·10² with its
    /// rim (1 face, 1 edge, 1 vertex, 1 open), and the side and top stay one surface body, area
    /// 2π·10·20 + π·10², with a rim of their own (2 faces; the copy of the rim, the top rim and the
    /// seam; 2 vertices; 1 open edge).
    #[test]
    fn a_cylinder_opened_along_a_rim_lets_its_cap_go() {
        use std::f64::consts::PI;
        let c = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 10.0, 20.0).unwrap();
        assert_eq!(counts(&c), (3, 3, 2, 0));
        let (pieces, rest) = unstitch_edges(&c, &[Vec3::new(0.0, 10.0, 0.0)]).unwrap();
        let mut bodies: Vec<Body> = pieces.into_iter().chain(rest).collect();
        bodies.sort_by_key(Body::face_count);
        let [cap, wall] = bodies.as_slice() else { panic!("two bodies: {}", bodies.len()) };
        assert!(cap.is_surface() && wall.is_surface());
        assert_eq!((counts(cap), counts(wall)), ((1, 1, 1, 1), (2, 3, 2, 1)));
        assert!(rel(measure(cap).unwrap().area, PI * 100.0) < 1e-6);
        assert!(rel(measure(wall).unwrap().area, PI * 400.0 + PI * 100.0) < 1e-6);
    }

    /// Three walls 10 wide and 5 high on one edge along (0, 0, z) (#34051): each wall extruded on
    /// its own, their records joined, and the later walls' edge on the axis and their vertices
    /// there put on the first wall's (each use turned where that edge runs the other way).
    fn three_walls() -> Body {
        use solidcore_record::{Seg2, Vec2};
        let arm = |x: f64, y: f64| extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(x, y) }]], 0.0, 5.0).unwrap();
        let walls = [arm(10.0, 0.0), arm(-10.0, 0.0), arm(0.0, 10.0)];
        let records: Vec<&Brep> = walls.iter().map(|w| w.record()).collect();
        let (mut parts, _) = Parts::joined(&records).unwrap();
        let points: Vec<Vec3> = parts.vertices.iter().map(|v| v3(v.point)).collect();
        let on_axis = |v: u32| points[v as usize].x.abs() < 1e-9 && points[v as usize].y.abs() < 1e-9;
        let same: Vec<u32> = (0..points.len() as u32)
            .map(|v| if on_axis(v) { (0..points.len() as u32).find(|&w| points[w as usize].dist(points[v as usize]) < 1e-9).unwrap() } else { v })
            .collect();
        for e in &mut parts.edges {
            for v in &mut e.vertices {
                *v = same[*v as usize];
            }
        }
        let spines: Vec<usize> = (0..parts.edges.len()).filter(|&e| parts.edges[e].vertices.iter().all(|&v| on_axis(v))).collect();
        assert_eq!(spines.len(), 3);
        let first = spines[0];
        let ends = parts.edges[first].vertices;
        for (f, _) in &mut parts.faces {
            for l in &mut f.loops {
                let b::Loop::Edges { edges } = l else { continue };
                for u in edges.iter_mut().filter(|u| u.edge as usize != first && spines.contains(&(u.edge as usize))) {
                    u.forward ^= parts.edges[u.edge as usize].vertices != ends;
                    u.edge = first as u32;
                }
            }
        }
        record_body(&parts.canonical().unwrap().brep).unwrap().0
    }

    /// The three walls opened along the edge they share (#34051): the edge is one for each of its
    /// three uses, and its ends one vertex for each wall: three bodies of one wall (4 edges, 4
    /// vertices, all 4 edges open), 10 × 5 = 50 mm² each.
    #[test]
    fn an_edge_of_three_faces_opens_into_three() {
        let t = three_walls();
        assert!(t.record().edges.iter().any(|e| e.uses.len() == 3), "the three walls share their edge");
        assert_eq!(counts(&t), (3, 10, 8, 9));
        let (pieces, rest) = unstitch_edges(&t, &[Vec3::new(0.0, 0.0, 2.5)]).unwrap();
        assert_eq!(pieces.len(), 2);
        for wall in pieces.iter().chain(rest.as_ref()) {
            assert_eq!(counts(wall), (1, 4, 4, 4));
            assert!(rel(measure(wall).unwrap().area, 50.0) < 1e-9);
        }
    }

    /// A patch thickened along its normal grows up; turned over, the same thickness grows down.
    /// A solid's faces are not turned over.
    #[test]
    fn reverse_faces_turns_the_thicken_side() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        let up = measure(&thicken(&s, 2.0, false).unwrap()).unwrap().bbox;
        let turned = reverse_faces(&s, &[]).unwrap();
        assert!(turned.is_surface() && turned.face_count() == 1);
        let down = measure(&thicken(&turned, 2.0, false).unwrap()).unwrap().bbox;
        assert!((up.min.z - down.min.z - 2.0).abs() < 1e-9 && (up.max.z - down.max.z - 2.0).abs() < 1e-9, "{up:?} vs {down:?}");
        assert!(reverse_faces(&box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap(), &[]).is_err());
    }

    /// A half tube wall (the arc of radius 5 from 0 to π, swept 10 up z) thickens out by 1 to the
    /// half tube between radii 5 and 6, π/2·(36 − 25)·10; turned over, in to the one between 4
    /// and 5, π/2·(25 − 16)·10, and so does its half x > 0 trimmed off after the turn, half of
    /// that (#13640). A square patch of 10 with a hole of 2 at its middle, turned over and
    /// trimmed at x = 5, keeps (100 − 4)/2 = 48, and thickened by 1 it grows on its turned side.
    #[test]
    fn a_turned_tube_wall_and_a_turned_holed_patch_keep_their_sides() {
        use std::f64::consts::PI;
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: PI }];
        let wall = extrude_sheet(&Plane::XY, &[arc], 0.0, 10.0).unwrap();
        let volume = |b: &Body| measure(&thicken(b, 1.0, false).unwrap()).unwrap().volume;
        let (out, inward) = (PI / 2.0 * 11.0 * 10.0, PI / 2.0 * 9.0 * 10.0);
        assert!(rel(volume(&wall), out) < 1e-9, "{} vs {out}", volume(&wall));
        let turned = reverse_faces(&wall, &[]).unwrap();
        assert!(rel(volume(&turned), inward) < 1e-9, "{} vs {inward}", volume(&turned));
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap());
        let quarter = trim(&turned, &cut, Vec3::new(4.0, 3.0, 5.0)).unwrap();
        assert!(rel(measure(&quarter).unwrap().area, 25.0 * PI) < 1e-6, "{}", measure(&quarter).unwrap().area);
        assert!(rel(volume(&quarter), inward / 2.0) < 1e-9, "{} vs {}", volume(&quarter), inward / 2.0);

        let square = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]);
        let hole = Loop2::polygon(&[Vec2::new(4.0, 4.0), Vec2::new(4.0, 6.0), Vec2::new(6.0, 6.0), Vec2::new(6.0, 4.0)]);
        let patch = patch_region(&Plane::XY, &Region2 { outer: square, holes: vec![hole] }).unwrap();
        let z = |b: &Body| {
            let bb = measure(&thicken(b, 1.0, false).unwrap()).unwrap().bbox;
            (bb.min.z, bb.max.z)
        };
        let (lo, hi) = z(&patch);
        let up: f64 = if hi > 0.5 { 1.0 } else { -1.0 };
        assert!((lo.min(hi) - up.min(0.0)).abs() < 1e-9 && (lo.max(hi) - up.max(0.0)).abs() < 1e-9, "{lo}..{hi}");
        let turned = reverse_faces(&patch, &[]).unwrap();
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let half = trim(&turned, &cut, Vec3::new(1.0, 1.0, 0.0)).unwrap();
        assert!(rel(measure(&half).unwrap().area, 48.0) < 1e-9, "{}", measure(&half).unwrap().area);
        for b in [&turned, &half] {
            let (lo, hi) = z(b);
            assert!((lo - (-up).min(0.0)).abs() < 1e-9 && (hi - (-up).max(0.0)).abs() < 1e-9, "{lo}..{hi} vs up {up}");
        }
    }

    /// Every analytic kind a sheet face of revolution holds (a cone, a sphere's zone, a torus's
    /// zone) turns over: turned, the face trims, and its offset by d and thickening by t are
    /// the unturned face's by −d and −t (its side is the other one, its surface the same)
    /// (#13640). None of them refuses its turn.
    #[test]
    fn turned_faces_of_revolution_offset_and_thicken_the_other_way() {
        use std::f64::consts::PI;
        let revolved = |seg: Seg2| revolve_sheet(&Plane::XZ, &[vec![seg]], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 0.0, PI).unwrap();
        let sheets = [
            ("cone", revolved(Seg2::Line { a: Vec2::new(2.0, 0.0), b: Vec2::new(6.0, 8.0) })),
            ("sphere zone", revolved(Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: -1.0, sweep: 2.0 })),
            ("torus zone", revolved(Seg2::Arc { center: Vec2::new(10.0, 0.0), radius: 2.0, start: 0.0, sweep: 2.0 })),
        ];
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::new(0.5, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        for (name, s) in &sheets {
            let all: Vec<usize> = (0..s.face_count()).collect();
            let turned = reverse_faces(s, &[]).unwrap_or_else(|e| panic!("{name}: {e}"));
            trim(&turned, &cut, Vec3::new(4.0, 0.1, 1.0)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let area = |b: &Body, d: f64| measure(&crate::offset_surface(b, &all, d, 0.01).unwrap()).unwrap().area;
            let volume = |b: &Body, t: f64| measure(&thicken(b, t, false).unwrap()).unwrap().volume;
            assert!(rel(area(&turned, 0.5), area(s, -0.5)) < 1e-9, "{name}: {} vs {}", area(&turned, 0.5), area(s, -0.5));
            assert!(rel(volume(&turned, 0.5), volume(s, -0.5)) < 1e-9, "{name}: {} vs {}", volume(&turned, 0.5), volume(s, -0.5));
        }
    }

    /// An L of two walls (30 along x at y = 0, then 20 along y at x = 30, 20 up z) with only the
    /// first turned over: each face keeps its own side, the first's −y now +y and the second's
    /// +x as it was, and trimmed at x = 10 the half kept faces so too (#13640). Its faces face
    /// apart, so Thicken, which grows a sheet one way, refuses it by name (on main it gave the
    /// slabs of the faces' natural sides, the turn ignored). Both turned, the walls thicken into
    /// the corner's inside, (30·2 + 20·2 − 2·2)·20 = 1920.
    #[test]
    fn a_sheet_turned_in_part_keeps_each_faces_side() {
        let l =
            vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(30.0, 0.0) }, Seg2::Line { a: Vec2::new(30.0, 0.0), b: Vec2::new(30.0, 20.0) }];
        let s = extrude_sheet(&Plane::XY, &[l], 0.0, 20.0).unwrap();
        let sides = |b: &Body| {
            let mut v: Vec<(i64, Vec3)> =
                b.faces(0.01).unwrap().iter().map(|f| ((f.centroid.x * 1e3).round() as i64, f.plane_normal.unwrap())).collect();
            v.sort_by_key(|(x, _)| *x);
            v
        };
        let near = |a: Vec3, b: Vec3| a.dist(b) < 1e-9;
        let before = sides(&s);
        let m = reverse_faces(&s, &[Vec3::new(10.0, 0.0, 10.0)]).unwrap();
        let after = sides(&m);
        assert!(near(before[0].1, Vec3::new(0.0, -1.0, 0.0)) && near(before[1].1, Vec3::X), "{before:?}");
        assert!(near(after[0].1, Vec3::Y) && near(after[1].1, Vec3::X), "{after:?}");
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::new(10.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let half = sides(&trim(&m, &cut, Vec3::new(20.0, 0.0, 5.0)).unwrap());
        assert!(half.len() == 2 && near(half[0].1, Vec3::Y) && near(half[1].1, Vec3::X), "{half:?}");
        let e = thicken(&m, 2.0, false).unwrap_err().to_string();
        assert_eq!(
            e,
            "invalid input: not supported yet: thickening a sheet whose faces face different ways (faces 0 and 1): turn them to one side with Reverse Normal first"
        );
        // turned to one side, it thickens: both walls turned, into the corner's inside
        let both = reverse_faces(&s, &[]).unwrap();
        assert!(rel(measure(&thicken(&both, 2.0, false).unwrap()).unwrap().volume, 1920.0) < 1e-9);
    }

    /// A wall (the line y = 0 from x = 0 to 10, swept 10 up z) offset by 2 moves to y = ±2 along
    /// its normal; turned over, the same offset moves it 2 the other way, and so does a half of
    /// it trimmed off at x = 5 after the turn (#13640). Thickened by 1, the turned wall grows on
    /// that side too.
    #[test]
    fn a_turned_wall_offsets_and_thickens_to_its_new_side() {
        let line = vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) }];
        let wall = extrude_sheet(&Plane::XY, &[line], 0.0, 10.0).unwrap();
        let turned = reverse_faces(&wall, &[]).unwrap();
        let y = |b: &Body| {
            let bb = measure(b).unwrap().bbox;
            (bb.min.y, bb.max.y)
        };
        let (a, _) = y(&crate::offset_surface(&wall, &[0], 2.0, 0.01).unwrap());
        let side = if a > 1.0 { 1.0 } else { -1.0 };
        assert!(((a - 2.0 * side).abs()) < 1e-9, "{a}");
        let (b, _) = y(&crate::offset_surface(&turned, &[0], 2.0, 0.01).unwrap());
        assert!((b + 2.0 * side).abs() < 1e-9, "{b} vs side {side}");
        let cut = crate::SplitTool::Plane(Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let half = crate::trim(&turned, &cut, Vec3::new(1.0, 0.0, 5.0)).unwrap();
        let (c, _) = y(&crate::offset_surface(&half, &[0], 2.0, 0.01).unwrap());
        assert!((c + 2.0 * side).abs() < 1e-9, "{c} vs side {side}");
        let (lo, hi) = y(&thicken(&turned, 1.0, false).unwrap());
        let (want_lo, want_hi) = if side > 0.0 { (-1.0, 0.0) } else { (0.0, 1.0) };
        assert!((lo - want_lo).abs() < 1e-9 && (hi - want_hi).abs() < 1e-9, "{lo}..{hi} vs side {side}");
        let (lo, hi) = y(&thicken(&half, 1.0, false).unwrap());
        assert!((lo - want_lo).abs() < 1e-9 && (hi - want_hi).abs() < 1e-9, "half: {lo}..{hi} vs side {side}");
    }

    /// A box's top taken away without healing: a five-face surface; patching the opening and
    /// stitching closes the same box. Every face, or none, is refused.
    #[test]
    fn remove_faces_leaves_the_gap_open() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let top = nearest_face(&b, Vec3::new(5.0, 5.0, 10.0)).unwrap();
        let open = remove_faces(&b, &[top]).unwrap();
        assert!(open.is_surface() && open.face_count() == 5);
        assert!(rel(measure(&open).unwrap().area, 500.0) < 1e-9);
        let lid = patch_edges(&open, &[Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)])
            .unwrap();
        let back = stitch(&[&open, &lid], 1e-6).unwrap();
        assert!(!back.is_surface() && rel(measure(&back).unwrap().volume, 1000.0) < 1e-9);
        assert!(remove_faces(&b, &(0..6).collect::<Vec<_>>()).is_err());
        assert!(remove_faces(&b, &[]).is_err());
    }

    /// Faces that are not planes or cylinders thicken onto fitted surfaces. A sphere's cap above
    /// z = 5 (polar angles to 60°: solid angle π) thickened out by 1 is that sector of the shell
    /// between radii 10 and 11, π/3·(11³ − 10³); a torus patch (a symmetric share of the torus, by its area) thickened out by 1 is that
    /// share of the shell 2π²R((r+1)² − r²). Thickened in by its radius, to the sphere's centre,
    /// the cap is the solid sector over it, the cone from its rim to the centre with the cap on
    /// top: 2π/3·R³(1 − cos 60°); thickened in past the centre, refused.
    #[test]
    fn thicken_curved_faces_onto_fitted_surfaces() {
        use crate::{sphere, torus};
        use std::f64::consts::PI;
        let ball = sphere(Vec3::ZERO, 10.0).unwrap();
        let caps = crate::split_by_plane(&ball, &Plane::from_normal(Vec3::new(0.0, 0.0, 5.0), Vec3::Z).unwrap()).unwrap();
        let cap = caps.into_iter().find(|b| measure(b).unwrap().bbox.min.z > 5.0 - 1e-6).unwrap();
        let patch = copy_faces(&cap, &[Vec3::new(0.0, 0.0, 10.0)]).unwrap();
        assert!(rel(measure(&patch).unwrap().area, 2.0 * PI * 10.0 * 5.0) < 2e-3, "the cap");
        let shell = thicken(&patch, 1.0, false).unwrap();
        assert!(!shell.is_surface());
        let want = PI / 3.0 * (1331.0 - 1000.0);
        let v = measure(&shell).unwrap().volume;
        assert!(rel(v, want) < 3e-3, "{v} vs {want}"); // (measured on meshes)
        let sector = thicken(&patch, -10.0, false).unwrap();
        let want = 2.0 * PI / 3.0 * 1000.0 * 0.5;
        let v = measure(&sector).unwrap().volume;
        assert!(rel(v, want) < 3e-3, "{v} vs {want}"); // (measured on meshes)
        assert!(thicken(&patch, -11.0, false).is_err());
        // A torus patch (R 20, r 5): between the tube radii r and r + 1 over its own angles, θ round
        // the tube and φ round the axis (read off its mesh): the volume is
        // Δφ·[R((r+1)² − r²)/2·Δθ + ((r+1)³ − r³)/3·(sin θ1 − sin θ0)].
        // SMLib makes a torus one face: the patch is the piece of it with x, y > 0 and z > 1
        // (bounded by iso lines both ways: planes through the axis, and z = 1 round the tube).
        let mut ring = torus(Vec3::ZERO, 20.0, 5.0).unwrap();
        for (o, n) in [(Vec3::ZERO, Vec3::X), (Vec3::ZERO, Vec3::Y), (Vec3::new(0.0, 0.0, 1.0), Vec3::Z)] {
            let pieces = crate::split_by_plane(&ring, &Plane::from_normal(o, n).unwrap()).unwrap();
            ring = pieces.into_iter().find(|b| (measure(b).unwrap().bbox.min - o).dot(n) > -1e-6).unwrap();
        }
        let (c, s) = (std::f64::consts::FRAC_PI_4.det_cos(), std::f64::consts::FRAC_PI_4.det_sin());
        let face = copy_faces(&ring, &[Vec3::new((20.0 + 5.0 * c) * c, (20.0 + 5.0 * c) * s, 5.0 * s)]).unwrap();
        let mesh = face.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
        let angles: Vec<(f64, f64)> =
            mesh.positions.iter().map(|p| (p.z.det_atan2((p.x * p.x + p.y * p.y).sqrt() - 20.0), p.y.det_atan2(p.x))).collect();
        let span = |f: &dyn Fn(&(f64, f64)) -> f64| {
            let (lo, hi) = angles.iter().map(f).fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
            (lo, hi)
        };
        let ((t0, t1), (p0, p1)) = (span(&|a| a.0), span(&|a| a.1));
        assert!(t1 - t0 < PI && p1 - p0 < PI, "a patch within half a turn each way: {t0}..{t1}, {p0}..{p1}");
        let (r, rr, big) = (5.0f64, 6.0f64, 20.0);
        let want = (p1 - p0) * (big * (rr * rr - r * r) / 2.0 * (t1 - t0) + (rr.det_powi(3) - r.det_powi(3)) / 3.0 * (t1.det_sin() - t0.det_sin()));
        let v = measure(&thicken(&face, 1.0, false).unwrap()).unwrap().volume;
        assert!(rel(v, want) < 3e-3, "{v} vs {want}"); // (measured on meshes)
    }

    /// The walls built face by face say what each came from (#38581): the two walls of a tapered
    /// loft, y = 0 and x = 40 + 0.8 z, thickened 0.6 one way give each face kept and offset
    /// once, a wall on each of the six rim edges, and a new triangle at each end of the crease.
    #[test]
    fn walls_built_face_by_face_keep_their_history() {
        use solidcraft_kernel_api::profiles::{ProfileCurve, Profiles as _};

        let face = |corners: [[f64; 3]; 4]| {
            let sides: Vec<ProfileCurve> =
                corners.iter().zip(corners.iter().cycle().skip(1)).map(|(start, end)| ProfileCurve::Line { start: *start, end: *end }).collect();
            crate::backend::Solidcore.planar_faces(&sides).unwrap()
        };
        let a = face([[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [56.0, 0.0, 20.0], [0.0, 0.0, 20.0]]);
        let b = face([[40.0, 0.0, 0.0], [40.0, 30.0, 0.0], [56.0, 42.0, 20.0], [56.0, 0.0, 20.0]]);
        let sheet = stitch(&[&a, &b], 0.0).unwrap();
        let wall = flat_walls(&sheet, 0.6, false).unwrap();
        let history = wall.history().unwrap();
        let count = |wanted: fn(&[FaceOrigin]) -> bool| history.faces.iter().filter(|f| wanted(&f.origins)).count();
        assert_eq!(history.faces.len(), 12);
        assert_eq!(count(|o| matches!(o, [FaceOrigin::Face { operand: 0, .. }])), 2);
        assert_eq!(count(|o| matches!(o, [FaceOrigin::Offset { operand: 0, .. }])), 2);
        assert_eq!(count(|o| matches!(o, [FaceOrigin::Edge { operand: 0, .. }])), 6);
        assert_eq!(count(<[FaceOrigin]>::is_empty), 2);
        let kept = history.edges.iter().filter(|e| matches!(e.origins.as_slice(), [EdgeOrigin::Edge { operand: 0, .. }])).count();
        assert_eq!(kept, sheet.edge_count());
    }

    /// A sheet of three flat faces with an outside and an inside corner that lean as they go up,
    /// thickened by 0.6, half each way. Its faces are 880 mm² (40 long below and 48 above, 20 high),
    /// 30 sqrt(8² + 20²) and 520 (30 long below and 22 above). What the wall gains outside a corner
    /// it loses inside, so its volume is 0.6 times their area. It reaches 0.3 to both sides of each face.
    /// A fast run builds it, whether or not a run with the proofs would follow, and so does that
    /// run; built face by face ([`flat_walls`]) it is the same wall.
    #[test]
    fn thicken_a_sheet_of_leaning_corners_half_each_way() {
        use crate::rigor::{CertifiedRetry, Rigor};
        use solidcraft_kernel_api::profiles::{ProfileCurve, Profiles as _};

        let face = |corners: [[f64; 3]; 4]| {
            let sides: Vec<ProfileCurve> =
                corners.iter().zip(corners.iter().cycle().skip(1)).map(|(start, end)| ProfileCurve::Line { start: *start, end: *end }).collect();
            crate::backend::Solidcore.planar_faces(&sides).unwrap()
        };
        let a = face([[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [48.0, 0.0, 20.0], [0.0, 0.0, 20.0]]);
        let b = face([[40.0, 0.0, 0.0], [40.0, 30.0, 0.0], [48.0, 30.0, 20.0], [48.0, 0.0, 20.0]]);
        let c = face([[40.0, 30.0, 0.0], [70.0, 30.0, 0.0], [70.0, 30.0, 20.0], [48.0, 30.0, 20.0]]);
        let sheet = stitch(&[&a, &b, &c], 0.0).unwrap();

        let slant = 464f64.sqrt();
        let volume = 0.6 * (880.0 + 30.0 * slant + 520.0);
        // A point inside each face, and the way square to it.
        let middles = [
            (Vec3::new(22.0, 0.0, 10.0), Vec3::Y),
            (Vec3::new(44.0, 15.0, 10.0), Vec3::new(20.0 / slant, 0.0, -8.0 / slant)),
            (Vec3::new(57.0, 30.0, 10.0), Vec3::Y),
        ];
        let is_the_wall = |wall: &Body, how: &str| {
            let v = measure(wall).unwrap().volume;
            assert!(!wall.is_surface() && wall.validity().is_empty() && rel(v, volume) < 1e-9, "{how}: {v}, not {volume}");
            for (at, way) in middles {
                let asked = [-0.31, -0.29, 0.29, 0.31].map(|off| at + way * off);
                let expected = [crate::PointClass::Outside, crate::PointClass::Inside, crate::PointClass::Inside, crate::PointClass::Outside];
                assert_eq!(wall.classify_points(&asked).unwrap(), expected, "{how}: at {at}");
            }
        };
        for (rigor, retried) in [(Rigor::Fast, true), (Rigor::Certified, true), (Rigor::Fast, false)] {
            let _scope = CertifiedRetry::follows(retried);
            let wall = crate::with_rigor(rigor, || thicken(&sheet, 0.6, true)).unwrap();
            is_the_wall(&wall, &format!("{rigor:?}, retried: {retried}"));
            assert_eq!(wall.face_count(), 22, "{rigor:?}, retried: {retried}");
        }
        is_the_wall(&flat_walls(&sheet, 0.6, true).unwrap(), "face by face");
    }

    /// Two floors 50 x 60 that turn down by a small angle a at the edge they share, thickened half
    /// each way and joined to the wall that stands on that edge, 22 high and as thick. The floors'
    /// wall has the volume 2·50·60·t: the mitre gives one floor what it takes from the other. With
    /// h = t/2, the wall adds 60·t·(22 − h), and where the floor falls away under it the triangle
    /// from the mitre at h·tan(a/2) to its side at h: 60·½·(h − h·tan(a/2))²·tan a. In both orders
    /// it is one solid of 11 faces and 27 edges, and no edge of the floors' wall is wider than the
    /// floors' own (#43010).
    #[test]
    fn two_floors_that_are_nearly_flat_are_mitred_and_join_the_wall_on_their_edge() {
        use solidcraft_kernel_api::profiles::{ProfileCurve, Profiles as _};

        let face = |corners: [[f64; 3]; 4]| {
            let sides: Vec<ProfileCurve> =
                corners.iter().zip(corners.iter().cycle().skip(1)).map(|(start, end)| ProfileCurve::Line { start: *start, end: *end }).collect();
            crate::backend::Solidcore.planar_faces(&sides).unwrap()
        };
        let widest = |body: &Body| body.record().edges.iter().map(|e| e.tolerance).fold(0.0_f64, f64::max);
        let upright = face([[0.0, 0.0, 0.0], [0.0, 60.0, 0.0], [0.0, 60.0, 22.0], [0.0, 0.0, 22.0]]);
        let left = face([[-50.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 60.0, 0.0], [-50.0, 60.0, 0.0]]);
        for degrees in [0.001_f64, 0.003, 0.005, 0.01, 0.02, 0.1, 0.45, 1.0] {
            let (sin, cos) = cad_geom::det::sin_cos(-degrees.to_radians());
            let right = face([[0.0, 0.0, 0.0], [50.0 * cos, 0.0, 50.0 * sin], [50.0 * cos, 60.0, 50.0 * sin], [0.0, 60.0, 0.0]]);
            let floors = stitch(&[&left, &right], 0.0).unwrap();
            for t in [0.5, 1.0, 2.0] {
                let case = format!("{degrees} degrees, {t} mm");
                assert_eq!(turns_too_little(&floors, t, true), degrees < 0.5, "{case}");
                let (floor, wall) = (flat_walls(&floors, t, true).unwrap(), thicken(&upright, t, true).unwrap());
                let v = measure(&floor).unwrap().volume;
                assert!(rel(v, 6000.0 * t) < 1e-9 && floor.validity().is_empty(), "{case}: {v}");
                assert!(widest(&floor) <= widest(&floors), "{case}: {}", widest(&floor));
                let h = 0.5 * t;
                let under = 30.0 * (h - h * cad_geom::det::tan(0.5 * degrees.to_radians())).det_powi(2) * (sin / cos).abs();
                let want = 6000.0 * t + 60.0 * t * (22.0 - h) + under;
                for (one, other) in [(&floor, &wall), (&wall, &floor)] {
                    let made = crate::boolean(one, other, crate::BoolOp::Union).unwrap().unwrap();
                    let v = measure(&made).unwrap().volume;
                    assert!((v - want).abs() < 1e-6, "{case}: {v}, not {want}");
                    assert!(made.validity().is_empty() && !made.is_surface(), "{case}");
                    assert_eq!((made.face_count(), made.edge_count()), (11, 27), "{case}");
                }
            }
        }
    }

    /// The two floors above and the wall on their edge, sewn in all six orders and thickened by 1 mm,
    /// half each way: the lower faces' planes z = -h and x·sin a + z·cos a = -h (h = 0.5) meet at
    /// x = -h·tan(a/2), and that is where the one edge between them lies. SMLib left it anywhere from
    /// there to three times as far, by the order (#43010). The sheets keep their order at each angle.
    #[test]
    fn nearly_flat_floors_under_a_wall_share_the_edge_their_lower_faces_meet_in() {
        use solidcraft_kernel_api::profiles::{ProfileCurve, Profiles as _};

        let face = |corners: [[f64; 3]; 4]| {
            let sides: Vec<ProfileCurve> =
                corners.iter().zip(corners.iter().cycle().skip(1)).map(|(start, end)| ProfileCurve::Line { start: *start, end: *end }).collect();
            crate::backend::Solidcore.planar_faces(&sides).unwrap()
        };
        let upright = face([[0.0, 0.0, 0.0], [0.0, 60.0, 0.0], [0.0, 60.0, 22.0], [0.0, 0.0, 22.0]]);
        let left = face([[-50.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 60.0, 0.0], [-50.0, 60.0, 0.0]]);
        for degrees in [0.01_f64, 0.03, 0.05, 0.1, 0.3, 0.45] {
            let (sin, cos) = cad_geom::det::sin_cos(-degrees.to_radians());
            let right = face([[0.0, 0.0, 0.0], [50.0 * cos, 0.0, 50.0 * sin], [50.0 * cos, 60.0, 50.0 * sin], [0.0, 60.0, 0.0]]);
            let want = -0.5 * cad_geom::det::tan(0.5 * degrees.to_radians());
            let (l, r, w) = (&left, &right, &upright);
            for (order, sheets) in [[l, r, w], [l, w, r], [r, l, w], [r, w, l], [w, l, r], [w, r, l]].iter().enumerate() {
                let sewn = stitch_sheets_straight_on(sheets, 0.0).unwrap();
                // The faces come as the sheets do.
                let numbered: Vec<_> = sewn.history().unwrap().faces.iter().flat_map(|f| f.origins.clone()).collect();
                assert_eq!(numbered, [0, 1, 2].map(|operand| FaceOrigin::Face { operand, face: 0 }), "{degrees} degrees, order {order}");
                let made = thicken_creases_meet(&sewn, 1.0, true).unwrap();
                let record = made.kernel_record();
                let at: Vec<f64> = record
                    .edges
                    .iter()
                    .filter_map(|e| {
                        let [a, b] = e.vertices.map(|v| record.vertices.get(v as usize).map(|v| v.point));
                        a.zip(b)
                    })
                    .filter(|(a, b)| (a[1] - b[1]).abs() > 59.0 && [a, b].iter().all(|p| p[0].abs() < 0.1 && (p[2] + 0.5).abs() < 0.1))
                    .flat_map(|(a, b)| [a[0], b[0]])
                    .collect();
                assert!(at.len() == 2 && at.iter().all(|x| (x - want).abs() < 1e-7), "{degrees} degrees, order {order}: {at:?}, not {want}");
            }
        }
    }

    /// The two floors above, 0.003 to 0.02 degrees off flat, and the wall on their edge sewn into
    /// one sheet and thickened by 1 mm, half each way, cancelled after each tenth of the times the
    /// work asks whether it was: the answer is the cancel, never a refusal of the walls (#43010).
    #[test]
    fn a_cancel_while_nearly_flat_floors_thicken_is_passed_on() {
        use solidcraft_kernel_api::profiles::{ProfileCurve, Profiles as _};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct After(usize, AtomicUsize);
        impl crate::watch::Watch for After {
            fn cancelled(&self) -> bool {
                self.1.fetch_add(1, Ordering::Relaxed) >= self.0
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        let face = |corners: [[f64; 3]; 4]| {
            let sides: Vec<ProfileCurve> =
                corners.iter().zip(corners.iter().cycle().skip(1)).map(|(start, end)| ProfileCurve::Line { start: *start, end: *end }).collect();
            crate::backend::Solidcore.planar_faces(&sides).unwrap()
        };
        let upright = face([[0.0, 0.0, 0.0], [0.0, 60.0, 0.0], [0.0, 60.0, 22.0], [0.0, 0.0, 22.0]]);
        let left = face([[-50.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 60.0, 0.0], [-50.0, 60.0, 0.0]]);
        for degrees in [0.003_f64, 0.01, 0.02] {
            let (sin, cos) = cad_geom::det::sin_cos(-degrees.to_radians());
            let right = face([[0.0, 0.0, 0.0], [50.0 * cos, 0.0, 50.0 * sin], [50.0 * cos, 60.0, 50.0 * sin], [0.0, 60.0, 0.0]]);
            let sheet = stitch_sheets_straight_on(&[&left, &right, &upright], 0.0).unwrap();
            let run = |after: usize| {
                let watch = Arc::new(After(after, AtomicUsize::new(0)));
                let made = crate::watch::watching(watch.clone(), || thicken(&sheet, 1.0, true));
                (made, watch.1.load(Ordering::Relaxed))
            };
            let (whole, asked) = run(usize::MAX);
            assert!(measure(&whole.unwrap()).unwrap().volume > 7_000.0 && asked > 0, "{degrees} degrees: asked {asked} times");
            for tenth in 0..10 {
                let (made, _) = run(asked * tenth / 10);
                let said = made.map(|b| b.face_count()).map_err(|e| e.to_string());
                assert!(said.as_ref().is_err_and(|e| e.contains("cancelled")), "{degrees} degrees, {tenth} tenths of {asked}: {said:?}");
            }
        }
    }

    /// The sheets a loft makes thicken face by face (#38581): (0,0)-(40,0)-(40,30) at z = 0 to
    /// (0,0)-(56,0)-(56,42) at z = 20, through 3D paths, through sketch segments, and through a
    /// third section half way, (0,0)-(48,0)-(48,36) at z = 10, which lies on the same two planes
    /// and makes the edges up the loft splines of degree 2. No edge of them is held as a line.
    /// The volume is the thickness times the two walls' areas half way through it: 960 and 36 L,
    /// L = sqrt(16² + 20²), each longer by o L at offset o out from the corner. Which side a
    /// loft's sheet faces is the loft's to say, so the outward sign is read from the wall y = 0.
    /// One way, [`thicken`] gives the same; half each way SMLib thickens some of these itself,
    /// with a corner of its own, so only the construction is held to the closed form there.
    #[test]
    fn a_lofts_own_sheet_thickens_face_by_face() {
        use crate::{PointPath, PointPiece};

        let space = |x: f64, y: f64, z: f64| {
            let (start, corner, end) = (Vec3::new(0.0, 0.0, z), Vec3::new(x, 0.0, z), Vec3::new(x, y, z));
            SpaceLoftSection::Space(PointPath { pieces: vec![PointPiece::Polyline(vec![start, corner]), PointPiece::Polyline(vec![corner, end])] })
        };
        let flat = |x: f64, y: f64, z: f64| {
            let (start, corner, end) = (Vec2::ZERO, Vec2::new(x, 0.0), Vec2::new(x, y));
            (Plane::XY.offset(z), vec![Seg2::Line { a: start, b: corner }, Seg2::Line { a: corner, b: end }])
        };
        let (low, middle, high) = ((40.0, 30.0, 0.0), (48.0, 36.0, 10.0), (56.0, 42.0, 20.0));
        let at = |(x, y, z): (f64, f64, f64)| flat(x, y, z);
        let sheets = [
            (
                "3D paths",
                loft_sheet_space_with_rails(&[space(low.0, low.1, low.2), space(high.0, high.1, high.2)], &[], crate::RailFit::default()).unwrap(),
            ),
            ("two sketches", loft_sheet(&[at(low), at(high)]).unwrap()),
            ("three sketches", loft_sheet(&[at(low), at(middle), at(high)]).unwrap()),
        ];
        let l = cad_geom::det::sqrt(656.0);
        for (what, sheet) in &sheets {
            assert_eq!((sheet.face_count(), sheet.edge_count()), (2, 7), "{what}");
            assert!((0..7).all(|e| sheet.edge_line(e).is_none()), "{what}: a loft's edges are splines");
            let normals = [0, 1].map(|f| sheet.planar_face(f).unwrap().normal());
            let out = if normals.iter().any(|n| n.y < -0.5) { 0.6 } else { -0.6 };
            for (thickness, symmetric, half_way, faces) in [(out, false, 36.6, 12), (-out, false, 35.4, 12), (0.6, true, 36.0, 14)] {
                let volume = 0.6 * (960.0 + half_way * l);
                let mut walls = vec![flat_walls(sheet, thickness, symmetric).unwrap()];
                if !symmetric {
                    walls.push(thicken(sheet, thickness, symmetric).unwrap());
                }
                for wall in &walls {
                    let got = measure(wall).unwrap().volume;
                    assert!(!wall.is_surface(), "{what} {thickness} {symmetric}");
                    assert!(rel(got, volume) < 1e-9, "{what} {thickness} {symmetric}: {got} vs {volume}");
                    assert_eq!(wall.face_count(), faces, "{what} {thickness} {symmetric}");
                }
            }
        }
    }

    /// Three faces of a box meeting at a corner (sharp edges), thickened out by 1: each face's
    /// offset extended until the offsets meet, as SMLib thickens across a convex sharp edge (and
    /// other CAD does): three slabs, a 1 × 1 × 10 block along each sharp edge and a unit cube at
    /// the corner, 3·100 + 3·10 + 1 = 331 = 11³ − 10³; a closed solid that every check accepts.
    /// Into the inside corner, and half each way, the same with the offsets trimmed where they
    /// cross.
    #[test]
    fn thicken_a_box_corner_across_its_sharp_edges() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let corner = copy_faces(&b, &[Vec3::new(5.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0)]).unwrap();
        assert!(corner.is_surface() && corner.face_count() == 3);
        let t = thicken(&corner, 1.0, false).unwrap();
        assert!(!t.is_surface());
        let want = 300.0 + 30.0 + 1.0;
        let v = measure(&t).unwrap().volume;
        assert!(rel(v, want) < 1e-9, "{v} vs {want}");
        assert!(t.validity().is_empty(), "{:?}", t.validity());
        // Into the inside corner the offsets are trimmed where they meet: 10³ − 9³; half each way,
        // 10.5³ − 9.5³.
        for (t, symmetric, want) in [(-1.0, false, 1000.0 - 729.0), (1.0, true, 10.5f64.det_powi(3) - 9.5f64.det_powi(3))] {
            let t = thicken(&corner, t, symmetric).unwrap();
            let v = measure(&t).unwrap().volume;
            assert!(rel(v, want) < 1e-9 && t.validity().is_empty(), "{v} vs {want}");
        }
    }

    /// A half circle of radius 5 extruded 10 as a sheet on each origin plane, thickened by 1, 2
    /// and 4 out, in and half each way: a half tube between radii r0 and r1, π/2·(r1² − r0²)·10,
    /// closed by a half ring at each end and a strip along each side (6 faces, 12 edges, 8
    /// vertices), that every check accepts. The end rings lie square to the extrusion whatever
    /// axis it runs along (#13348: off the XY plane the rings went onto planes through the axis).
    #[test]
    fn thicken_a_half_tube_on_every_origin_plane() {
        use std::f64::consts::PI;
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: PI }];
        for (name, plane) in [("XY", Plane::XY), ("YZ", Plane::YZ), ("XZ", Plane::XZ)] {
            let sheet = extrude_sheet(&plane, std::slice::from_ref(&arc), 0.0, 10.0).unwrap();
            for t in [1.0, 2.0, 4.0] {
                for (thickness, symmetric, r0, r1) in [(t, false, 5.0, 5.0 + t), (-t, false, 5.0 - t, 5.0), (t, true, 5.0 - t / 2.0, 5.0 + t / 2.0)] {
                    let what = format!("{name}, {thickness} mm, symmetric {symmetric}");
                    let b = thicken(&sheet, thickness, symmetric).unwrap_or_else(|e| panic!("{what}: {e}"));
                    assert!(!b.is_surface() && b.shell_count() == 1, "{what}");
                    assert_eq!((b.face_count(), b.edge_count(), b.vertex_count()), (6, 12, 8), "{what}");
                    assert!(b.validity().is_empty(), "{what}: {:?}", b.validity());
                    let (v, want) = (measure(&b).unwrap().volume, PI / 2.0 * (r1 * r1 - r0 * r0) * 10.0);
                    assert!(rel(v, want) < 1e-9, "{what}: {v} vs {want}");
                    // The four flat faces: the rings square to the extrusion at 0 and 10 along it,
                    // the strips in the sketch's x axis' plane through the axis.
                    let n = plane.normal().normalized().unwrap();
                    let mut rings = Vec::new();
                    let mut strips = 0;
                    for f in (0..b.face_count()).filter_map(|i| b.planar_face(i)) {
                        let m = f.normal().normalized().unwrap();
                        if (m.dot(n).abs() - 1.0).abs() < 1e-9 {
                            rings.push(f.origin.dot(n));
                        } else {
                            assert!(
                                (m.dot(plane.y).abs() - 1.0).abs() < 1e-9 && f.origin.dot(plane.y).abs() < 1e-9,
                                "{what}: a strip off the axis plane: {f:?}"
                            );
                            strips += 1;
                        }
                    }
                    rings.sort_by(f64::total_cmp);
                    assert!(
                        rings.len() == 2 && rings[0].abs() < 1e-9 && (rings[1] - 10.0).abs() < 1e-9 && strips == 2,
                        "{what}: rings at {rings:?}, {strips} strips"
                    );
                }
            }
        }
    }

    /// A flat patch whose outline has a half circle: the 10 x 10 square with a half disc of radius 5
    /// on its top side (the arc from (10, 10) over (5, 15) to (0, 10)). Thickened 2 (and half each
    /// way), the solid is the prism of that outline, not of the chord polygon the arc spans.
    /// Area A = 100 + 12.5 pi; volume = 2 A = 278.5398; centre of mass y = (100 * 5 + 12.5 pi *
    /// (10 + 4 * 5 / (3 pi))) / A = 7.0082; surface = 2 A + 2 * (30 + 5 pi) = 369.9557 (two caps and
    /// the walls, perimeter 30 + 5 pi); six faces (two caps, three line walls, one arc wall).
    #[test]
    fn thicken_a_patch_with_a_half_circle_edge_keeps_the_arc() {
        use std::f64::consts::PI;
        let (a, b, c) = (Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0));
        let origin = Vec2::new(0.0, 0.0);
        let segs = vec![
            Seg2::Line { a: origin, b: a },
            Seg2::Line { a, b },
            Seg2::Arc { center: Vec2::new(5.0, 10.0), radius: 5.0, start: 0.0, sweep: PI },
            Seg2::Line { a: c, b: origin },
        ];
        let patch = patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: Vec::new() }).unwrap();
        let area = 100.0 + 12.5 * PI;
        let cy = (100.0 * 5.0 + 12.5 * PI * (10.0 + 20.0 / (3.0 * PI))) / area;
        for (symmetric, z0, z1) in [(true, -1.0, 1.0), (false, 0.0, 2.0)] {
            let what = format!("symmetric {symmetric}");
            let t = thicken(&patch, 2.0, symmetric).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(t.face_count(), 6, "{what}");
            assert!(t.validity().is_empty(), "{what}: {:?}", t.validity());
            let m = measure(&t).unwrap();
            assert!(rel(m.volume, 2.0 * area) < 1e-9, "{what}: volume {} vs {}", m.volume, 2.0 * area);
            assert!(rel(m.area, 2.0 * area + 2.0 * (30.0 + 5.0 * PI)) < 1e-9, "{what}: area {}", m.area);
            assert!((m.centroid.y - cy).abs() < 1e-6 && (m.centroid.z - 0.5 * (z0 + z1)).abs() < 1e-9, "{what}: {:?}", m.centroid);
            assert!(
                (m.bbox.max.y - 15.0).abs() < 1e-6 && (m.bbox.min.z - z0).abs() < 1e-9 && (m.bbox.max.z - z1).abs() < 1e-9,
                "{what}: {:?}",
                m.bbox
            );
        }
    }

    /// A square sheet of side s in z = 0 trimmed by the wall of a cylinder of radius s/2 to the disc
    /// that touches all its sides, thickened by s/10 (#34865): `pi (s/2)² s/10` at every size. The
    /// fitted lift of the disc's trims is refused at 20000 and 200000 mm, and at 32768 mm lost
    /// 2.6e-5 of the volume with no message.
    #[test]
    fn thicken_a_large_square_sheet_trimmed_to_a_disc() {
        use std::f64::consts::PI;
        for s in [20.0, 2000.0, 16384.0, 19999.0, 20000.0, 20001.0, 32768.0, 200_000.0] {
            let r = 0.5 * s;
            let corners = [Vec2::new(0.0, 0.0), Vec2::new(s, 0.0), Vec2::new(s, s), Vec2::new(0.0, s)];
            let square = patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }).unwrap();
            let tool = copy_faces(&cylinder(Vec3::new(r, r, -s), Vec3::Z, r, 2.0 * s).unwrap(), &[Vec3::new(s, r, 0.0)]).unwrap();
            let disc = crate::trim_sheet_keep(&square, &tool, crate::TrimKeep::Side(Vec3::new(r, r, 0.0))).unwrap();
            for t in [0.1 * s, -0.1 * s] {
                let body = thicken(&disc, t, false).unwrap_or_else(|e| panic!("side {s}, thickness {t}: {e}"));
                assert!(body.validity().is_empty(), "side {s}, thickness {t}: {:?}", body.validity());
                let (volume, want) = (measure(&body).unwrap().volume, PI * r * r * t.abs());
                assert!(rel(volume, want) < 1e-7, "side {s}, thickness {t}: {volume} against {want}");
            }
        }
    }

    /// Patches over slots whose tops a cylinder (axis along y, radius R) cut hollow, thickened to
    /// either side (#38395). A round end is half a circle in the patch's own parameters; continued
    /// past its ends to meet its neighbours it runs round that circle about ten times, and its
    /// offset took its ends on two different turns: the other half of the circle, a wall of 6.03
    /// for 9.19 with no message, or a refusal. Offset Surface did the same: on the third slot 0.2
    /// to one side it made 76.2 mm² of 243.4.
    ///
    /// The walls to the two sides of a sheet of area A are `A t ± t² ∫H + t³/3 ∫K` (Steiner). The
    /// patch bends with the cylinder, one way only: K = 0 and |H| = 1/(2 R), so each wall is within
    /// `t / (2 R)` of `A t`, and the two together are `2 A t`. The offset sheets' areas are
    /// `A ± 2 t ∫H + t² ∫K`: each within `t / R` of A, and together `2 A`. The patch is fitted, not
    /// the cylinder itself: 1e-4 is left for that.
    #[test]
    fn thicken_and_offset_a_patch_over_a_slot_in_a_hollow_top_to_either_side() {
        use std::f64::consts::PI;
        // half the slot's width, half its straight length, the cylinder's radius
        let slots = [(3.5, 3.8, 20.5), (3.1785433, 2.9218063, 20.50915), (5.126315738991209, 7.724663731574385, 21.892059637610437)];
        for (w, l, r) in slots {
            let high = r + 3.0;
            let (a, b, c, d) = (Vec2::new(w, -l), Vec2::new(w, l), Vec2::new(-w, l), Vec2::new(-w, -l));
            let segs = vec![
                Seg2::Line { a, b },
                Seg2::Arc { center: Vec2::new(0.0, l), radius: w, start: 0.0, sweep: PI },
                Seg2::Line { a: c, b: d },
                Seg2::Arc { center: Vec2::new(0.0, -l), radius: w, start: PI, sweep: PI },
            ];
            let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
            let block = crate::extrude(&Plane::XY, &[region], 0.0, high).unwrap().pop().unwrap();
            let tool = cylinder(Vec3::new(0.0, -50.0, high), Vec3::Y, r, 100.0).unwrap();
            let cup = crate::boolean(&block, &tool, crate::BoolOp::Cut).unwrap().unwrap();
            let side = high - (r * r - w * w).sqrt();
            let rim = [Vec3::new(w, 0.0, side), Vec3::new(0.0, l + w, 3.0), Vec3::new(-w, 0.0, side), Vec3::new(0.0, -l - w, 3.0)];
            let cover = patch_edges(&cup, &rim).unwrap();
            let area = measure(&cover).unwrap().area;
            for t in [0.02, 0.05, 0.1, 0.2, 0.3] {
                let walls = [t, -t].map(|t| {
                    let wall = thicken(&cover, t, false).unwrap_or_else(|e| panic!("slot {w} x {l}, {t}: {e}"));
                    assert!(wall.validity().is_empty(), "slot {w} x {l}, {t}: {:?}", wall.validity());
                    assert_eq!(wall.face_count(), 6, "slot {w} x {l}, {t}");
                    measure(&wall).unwrap().volume
                });
                for v in walls {
                    assert!(rel(v, area * t) < t / (2.0 * r) + 1e-4, "slot {w} x {l}, {t}: {v} against {}", area * t);
                }
                let both = walls[0] + walls[1];
                assert!(rel(both, 2.0 * area * t) < 1e-4, "slot {w} x {l}, {t}: {both} against {}", 2.0 * area * t);
                let sheets = [t, -t].map(|t| {
                    let sheet = crate::offset_surface(&cover, &[0], t, 0.01).unwrap_or_else(|e| panic!("slot {w} x {l}, offset {t}: {e}"));
                    assert_eq!((sheet.face_count(), sheet.edge_count()), (1, 4), "slot {w} x {l}, offset {t}");
                    measure(&sheet).unwrap().area
                });
                for a in sheets {
                    assert!(rel(a, area) < t / r + 1e-4, "slot {w} x {l}, offset {t}: {a} against {area}");
                }
                let both = sheets[0] + sheets[1];
                assert!(rel(both, 2.0 * area) < 1e-4, "slot {w} x {l}, offset {t}: {both} against {}", 2.0 * area);
            }
        }
    }

    /// A half-disc sector: radius 5, the arc of sweep pi from (5, 0) over (0, 5) to (-5, 0), closed by
    /// the diameter through the centre. Area A = 12.5 pi = 39.2699. Thickened by t (one side, either
    /// way, or half each way) the solid is the prism of the sector, volume t * A: 2 A = 78.5398 for 2
    /// and 1e-3 A = 0.0392699 for 1e-3. Each variant is that volume or refused in words, never a
    /// different volume reported valid.
    #[test]
    fn thicken_a_half_disc_sector_is_its_prism_or_refused() {
        use std::f64::consts::PI;
        let segs = vec![
            Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-5.0, 0.0), b: Vec2::new(5.0, 0.0) },
        ];
        let patch = patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: Vec::new() }).unwrap();
        let area = 12.5 * PI;
        for (t, symmetric) in [(2.0, true), (2.0, false), (-2.0, false), (1e-3, true)] {
            let what = format!("thickness {t} symmetric {symmetric}");
            match thicken(&patch, t, symmetric) {
                Err(e) => assert!(!e.to_string().is_empty(), "{what}: refused without words"),
                Ok(body) => {
                    assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
                    let m = measure(&body).unwrap();
                    assert!(rel(m.volume, t.abs() * area) < 1e-9, "{what}: volume {} vs {}", m.volume, t.abs() * area);
                }
            }
        }
    }

    // y = 5 - x²/20, extruded along z. The underlying surface has a knot at z = 5,
    // just inside the trim. The two upright edges themselves are straight.
    #[test]
    fn thicken_a_sheet_trimmed_just_past_a_surface_knot() {
        let section = [(-10.0, 0.0), (-5.0, 5.0), (0.0, 5.0), (5.0, 5.0), (10.0, 0.0)];
        let u = vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let bottom = 5.0 - 1e-7;
        let row = |z| section.map(|(x, y)| Vec3::new(x, y, z));
        let points = [row(bottom), row(10.0)].concat();
        let v = vec![bottom / 10.0, bottom / 10.0, 1.0, 1.0];
        let sheet = tensor_sheet(&NurbsSurface::new([2, 1], [u.clone(), v], &points, &[1.0; 10]).unwrap()).unwrap();
        let mut record = sheet.record().clone();
        record.faces[0].surface = b::Surface::Spline {
            u_knots: u,
            v_knots: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            points: section.map(|(x, y)| vec![[x, y, 0.0], [x, y, 5.0], [x, y, 10.0]]).to_vec(),
        };
        let sheet = surface_body(&record).unwrap();
        // The cross section turns through π/2 and has length 10(√2 + asinh(1)).
        let length = 10.0 * (2f64.sqrt() + 1f64.det_asinh());
        for t in [1.0, -1.0] {
            let wall = crate::validating(crate::Validation::EachStep, || thicken(&sheet, t, false)).0.unwrap();
            let expected = (10.0 - bottom) * (length - t * std::f64::consts::FRAC_PI_4);
            let m = measure(&wall).unwrap();
            assert_eq!((m.faces, m.edges), (6, 12));
            assert!((m.volume - expected).abs() < 1e-4, "{} vs {expected}", m.volume);
        }
    }

    /// A saddle B-spline patch thickened by 1.5 holds the volume its offsets sweep: by Steiner,
    /// the offset's area is quadratic in the distance, so Simpson's rule over sampled offsets
    /// (Offset Surface at 0, ¾ and 1.5) is exact.
    #[test]
    fn thicken_a_bspline_patch_by_its_sampled_offsets() {
        let b = box_solid(Vec3::new(-14.0, -14.0, 0.0), Vec3::new(14.0, 14.0, 20.0)).unwrap();
        let tool = crate::cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
        let cup = crate::boolean(&b, &tool, crate::BoolOp::Cut).unwrap().unwrap();
        let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
        let rim = [Vec3::new(14.0, 0.0, z(14.0)), Vec3::new(0.0, 14.0, z(0.0)), Vec3::new(-14.0, 0.0, z(-14.0)), Vec3::new(0.0, -14.0, z(0.0))];
        let cover = patch_edges(&cup, &rim).unwrap();
        let t = 1.5;
        let area = |d: f64| measure(&crate::offset_surface(&cover, &[0], d, 0.01).unwrap()).unwrap().area;
        let want = t / 6.0 * (area(0.0) + 4.0 * area(t / 2.0) + area(t));
        let v = measure(&thicken(&cover, t, false).unwrap()).unwrap().volume;
        assert!(rel(v, want) < 2e-3, "{v} vs {want}"); // (measured on meshes)
    }

    /// A cone frustum's side (radii 10 and 5, 10 high) thickened out by 1: a cone has no Gaussian
    /// curvature, so its offset's area grows linearly and the volume is t·π·L·(r1 + r2 + t·cos β),
    /// L the slant length and β the angle between the normal and the radius (cos β = 10/L).
    #[test]
    fn thicken_a_cone_frustum_side() {
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(5.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let frustum = crate::revolve(&xz, &[region], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 2.0 * std::f64::consts::PI).unwrap().remove(0);
        // The side comes in several pieces round the axis: picked all the way round.
        let round: Vec<Vec3> =
            (0..8).map(|k| f64::from(k) * std::f64::consts::FRAC_PI_4).map(|a| Vec3::new(7.5 * a.det_cos(), 7.5 * a.det_sin(), 5.0)).collect();
        let side = copy_faces(&frustum, &round).unwrap();
        let l = 125f64.sqrt();
        assert!(rel(measure(&side).unwrap().area, std::f64::consts::PI * 15.0 * l) < 2e-3, "the whole side");
        let v = measure(&thicken(&side, 1.0, false).unwrap()).unwrap().volume;
        let want = std::f64::consts::PI * l * (15.0 + 10.0 / l);
        assert!(rel(v, want) < 3e-3, "{v} vs {want}"); // (measured on meshes)
    }

    /// #32854: a cone lofted up to a tiny tip circle (radius 2e-5) and thickened outward must
    /// build both at the origin and far from the origin (at scale 1 and scale 1000) with the
    /// exact Pappus volume, rather than failing regularity certification with `not proved regular`.
    #[test]
    fn issue_32854_thicken_lofted_cone_near_tip_far_from_origin() {
        use std::f64::consts::{PI, TAU};

        let exact_vol = |r0: f64, r1: f64, h: f64, t: f64| -> f64 {
            let dr = r0 - r1;
            let slant = (h * h + dr * dr).sqrt();
            PI * t * (slant * (r0 + r1) + t * h)
        };
        assert!((exact_vol(15.00002, 2e-5, 20.0, 2.0) - (415_001.0 / 500.0) * PI).abs() < 1e-9);
        assert!((exact_vol(15_000.000_02, 2e-5, 20_000.0, 2000.0) - 830_000_002_000.0 * PI).abs() < 1e-3);

        let circle = |r: f64| vec![Seg2::Arc { center: Vec2::ZERO, radius: r, start: 0.0, sweep: TAU }];
        let plane = |o: [f64; 3]| Plane { origin: Vec3::new(o[0], o[1], o[2]), x: Vec3::X, y: Vec3::Y };

        let cases = [
            ("s1 origin t=2", 15.00002, 2e-5, 20.0, 2.0, [0.0, 0.0, 0.0]),
            ("s1 (1e5,0,0) t=2", 15.00002, 2e-5, 20.0, 2.0, [100_000.0, 0.0, 0.0]),
            ("s1 (3e5,0,0) t=2", 15.00002, 2e-5, 20.0, 2.0, [300_000.0, 0.0, 0.0]),
            ("s1 (0,0,5e4) t=2", 15.00002, 2e-5, 20.0, 2.0, [0.0, 0.0, 50_000.0]),
            ("s1 (0,-1e5,0) t=2", 15.00002, 2e-5, 20.0, 2.0, [0.0, -100_000.0, 0.0]),
            ("s1 (1e5,-2e5,5e4) t=2", 15.00002, 2e-5, 20.0, 2.0, [100_000.0, -200_000.0, 50_000.0]),
            ("s1 (0,-2e5,0) t=2", 15.00002, 2e-5, 20.0, 2.0, [0.0, -200_000.0, 0.0]),
            ("s1 (1e5,-2e5,0) t=2", 15.00002, 2e-5, 20.0, 2.0, [100_000.0, -200_000.0, 0.0]),
            ("s1 (0,-4e5,0) t=2", 15.00002, 2e-5, 20.0, 2.0, [0.0, -400_000.0, 0.0]),
            ("s1 (1e5,-2e5,5e4) t=0.5", 15.00002, 2e-5, 20.0, 0.5, [100_000.0, -200_000.0, 50_000.0]),
            ("s1 (1e5,-2e5,5e4) t=1", 15.00002, 2e-5, 20.0, 1.0, [100_000.0, -200_000.0, 50_000.0]),
            ("s1 (1e5,-2e5,5e4) t=4", 15.00002, 2e-5, 20.0, 4.0, [100_000.0, -200_000.0, 50_000.0]),
            ("s1000 origin t=2000", 15_000.000_02, 2e-5, 20_000.0, 2000.0, [0.0, 0.0, 0.0]),
            ("s1000 (1e5,-2e5,5e4) t=2000", 15_000.000_02, 2e-5, 20_000.0, 2000.0, [100_000.0, -200_000.0, 50_000.0]),
        ];

        let mut failures = Vec::new();
        crate::validation::validating(crate::validation::Validation::EachStep, || {
            for (label, r0, r1, h, t, o) in cases {
                let want = exact_vol(r0, r1, h, t);
                let secs = [(plane(o), circle(r0)), (plane([o[0], o[1], o[2] + h]), circle(r1))];
                let joins = [vec![false], vec![false]];
                let sheet = match loft_sheet_shaped(&secs, &joins, &[], crate::RailFit::Scale, true, &LoftShape::default()) {
                    Ok(s) => s,
                    Err(e) => {
                        failures.push(format!("{label}: loft failed: {e}"));
                        continue;
                    }
                };
                match thicken(&sheet, t, false) {
                    Ok(solid) => {
                        let got = measure(&solid).unwrap().volume;
                        if !got.is_finite() || rel(got, want) > 1e-4 {
                            failures.push(format!("{label}: vol={got:.6} vs want={want:.6}"));
                        }
                    }
                    Err(e) => failures.push(format!("{label}: thicken failed: {e}")),
                }
            }
        });
        assert!(failures.is_empty(), "#32854 failures ({}):\n{}", failures.len(), failures.join("\n"));
    }

    #[test]
    fn patch_and_thicken_a_square() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        assert!(s.is_surface());
        let t = thicken(&s, 2.0, false).unwrap();
        assert!(!t.is_surface());
        assert!(rel(measure(&t).unwrap().volume, 200.0) < 1e-9);
        let t = thicken(&s, 2.0, true).unwrap();
        let m = measure(&t).unwrap();
        assert!(rel(m.volume, 200.0) < 1e-9 && (m.bbox.min.z + 1.0).abs() < 1e-9, "{:?}", m.bbox);
    }

    fn open_rectangle(origin: Vec3, x: Vec3, y: Vec3, w: f64, h: f64) -> Body {
        let outer = Loop2::polygon(&[Vec2::ZERO, Vec2::new(w, 0.0), Vec2::new(w, h), Vec2::new(0.0, h)]);
        patch_region(&Plane { origin, x, y }, &Region2 { outer, holes: vec![] }).unwrap()
    }

    fn check_open_walls(sheet: &Body, thickness: f64, symmetric: bool, volume: f64, topology: (usize, usize, usize)) {
        assert!(Pieces::of(sheet.record(), &[]).count > 1);
        assert!(meetings(sheet).unwrap().is_empty());
        let wall = thicken(sheet, thickness, symmetric).unwrap();
        crate::validation::check_kept(&wall).unwrap();
        assert!(wall.validity().is_empty(), "{:?}", wall.validity());
        let got = measure(&wall).unwrap().volume;
        assert!(rel(got, volume) < 1e-9, "{got} vs {volume}");
        assert_eq!((wall.face_count(), wall.shell_count(), wall.material_region_count()), topology);
    }

    /// Each outward-facing rectangle stops g short of every edge. A centred wall mitres
    /// to the neighbouring planes. Outward slabs on their own stay apart, leaving the
    /// box empty and contributing just their areas times the thickness.
    #[test]
    fn thicken_across_open_box_seams() {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        let g = 0.0001;
        let (w, d, h) = (100.0 - 2.0 * g, 60.0 - 2.0 * g, 20.0 - 2.0 * g);
        let walls = [
            open_rectangle(Vec3::new(g, 0.0, g), x, z, w, h),
            open_rectangle(Vec3::new(g, 60.0, g), z, x, h, w),
            open_rectangle(Vec3::new(0.0, g, g), z, y, h, d),
            open_rectangle(Vec3::new(100.0, g, g), y, z, d, h),
            open_rectangle(Vec3::new(g, g, 0.0), y, x, d, w),
            open_rectangle(Vec3::new(g, g, 20.0), x, y, w, d),
        ];
        let full = stitch(&walls.iter().collect::<Vec<_>>(), 1e-5).unwrap();
        let shell = 102.0 * 62.0 * 22.0 - 98.0 * 58.0 * 18.0;
        check_open_walls(&full, 2.0, true, shell, (12, 2, 1));
        check_open_walls(&full, 2.0, false, 4.0 * (w * d + w * h + d * h), (36, 6, 6));

        // With just the two walls, only their common edge gains the missing strip.
        let corner = stitch(&[&walls[0], &walls[2]], 1e-5).unwrap();
        check_open_walls(&corner, 2.0, true, 2.0 * (w + d + 2.0 * g) * h, (8, 1, 1));
    }

    /// Across a right-angle seam the mitre restores g to both legs. Facing apart
    /// (#40614), the independent slabs overlap in a square of side 0.5 − g.
    #[test]
    fn thicken_across_an_open_fold_keeps_both_walls() {
        let g = 0.0001;
        let legs = 31.0 + 25.0;
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        let a = open_rectangle(x * g, x, z, 31.0, 18.5);
        let b = open_rectangle(y * g, z, y, 18.5, 25.0);
        let apart = open_rectangle(y * g, y, z, 25.0, 18.5);
        check_open_walls(&stitch(&[&a, &b], 1e-5).unwrap(), 1.0, true, (legs + 2.0 * g) * 18.5, (8, 1, 1));
        check_open_walls(&stitch(&[&a, &apart], 1e-5).unwrap(), 1.0, true, (legs - (0.5 - g) * (0.5 - g)) * 18.5, (10, 1, 1));
    }

    /// The first fold of `thicken_across_an_open_fold_keeps_both_walls`, thickened half each way and
    /// mitred across its open seam: its top and its foot are one L each, on an edge of either leg.
    /// [`thicken`] leaves the two without an origin, as saved designs have them; [`thicken_walls`]
    /// asked for every wall records them as made in place of both edges, on the same wall.
    #[test]
    fn a_wall_mitred_across_an_open_fold_names_every_edge_it_stands_on() {
        let g = 0.0001;
        let a = open_rectangle(Vec3::X * g, Vec3::X, Vec3::Z, 31.0, 18.5);
        let b = open_rectangle(Vec3::Y * g, Vec3::Z, Vec3::Y, 18.5, 25.0);
        let sheet = stitch(&[&a, &b], 1e-5).unwrap();
        for (every_wall, unnamed, on_two_edges) in [(false, 2, 0), (true, 0, 2)] {
            let wall = thicken_walls(&sheet, 1.0, true, Walls { every_wall, ..Walls::default() }).unwrap();
            let volume = measure(&wall).unwrap().volume;
            assert!(rel(volume, (31.0 + 25.0 + 2.0 * g) * 18.5) < 1e-9, "every wall {every_wall}: {volume}");
            let faces = &wall.history().expect("a history").faces;
            let on_edges = |f: &&FaceProv| f.origins.len() == 2 && f.origins.iter().all(|o| matches!(o, FaceOrigin::Edge { operand: 0, .. }));
            let counts = (faces.iter().filter(|f| f.origins.is_empty()).count(), faces.iter().filter(on_edges).count());
            assert_eq!((faces.len(), counts), (8, (unnamed, on_two_edges)), "every wall {every_wall}: {faces:?}");
        }
    }

    /// Opposite L sections, each 20 high. Their four legs total 105. Each inside mitre
    /// subtracts a square of side t, each outside mitre adds one, and a centred wall has
    /// neither correction. Where the heights overlap, the two outside walls share two
    /// such squares, the centred walls share one and the inside walls share no area.
    #[test]
    fn thicken_stitched_folded_sheets_keeps_both_walls() {
        let folded = |x, y, z| {
            let plane = Plane { origin: Vec3::new(0.0, 0.0, z), ..Plane::XY };
            let lines = vec![Seg2::Line { a: Vec2::new(x, 0.0), b: Vec2::ZERO }, Seg2::Line { a: Vec2::ZERO, b: Vec2::new(0.0, y) }];
            extrude_sheet(&plane, &[lines], 0.0, 20.0).unwrap()
        };
        let a = folded(30.0, 25.0, 0.0);
        for z in [20.0, -20.0, 10.0, 15.0, 25.0] {
            let b = folded(-28.0, -22.0, z);
            let sheet = stitch(&[&a, &b], 1e-3).unwrap();
            let overlap = (20.0 - z.abs()).max(0.0);
            for t in [1.0, 2.0] {
                let straight = 20.0 * 105.0 * t;
                for (d, symmetric, want) in [
                    (t, false, straight - 40.0 * t * t),
                    (-t, false, straight + (40.0 - 2.0 * overlap) * t * t),
                    (t, true, straight - overlap * t * t),
                ] {
                    let case = format!("z={z}, thickness={d}, symmetric={symmetric}");
                    let wall = thicken(&sheet, d, symmetric).unwrap_or_else(|e| panic!("{case}: {e}"));
                    let got = measure(&wall).unwrap().volume;
                    assert!(rel(got, want) < 1e-9, "{case}: {got} vs {want}");
                    assert!(wall.validity().is_empty(), "{case}: {:?}", wall.validity());
                    let joined = z.abs() <= 20.0 && (symmetric || d < 0.0);
                    assert_eq!(wall.material_region_count(), if joined { 1 } else { 2 }, "{case}");
                }
            }
        }
    }

    /// Three 40 × 20 sheets on the Z axis, 120° apart, stitched and thickened by 1 half each way
    /// (#37023): three 40 × 1 walls 20 tall. Two of them overlap, with h = 1/2, where y runs from
    /// 0 to h between x = 0 and x = min(√3·y, (2h − y)/√3) of one wall's frame, an area of
    /// h²/√3; the three meet in no area. So the section is 3·40 − 3·h²/√3 = 120 − √3/4 and the
    /// volume 2400 − 5√3.
    ///
    /// To one side, two of the sheets are sewn and their walls mitred: on the side of the 120°
    /// between them each loses a triangle of legs 1 and cot 60° = 1/√3, on the other side each
    /// gains one, a section of 80 ∓ 1/√3. On the inner side the third wall is clear of them:
    /// 20·(120 − 1/√3) = 2400 − 20/√3. On the outer side it lies across one of them in a section
    /// of √3/2 (between x = 0 and x = (1 − u/2)·2/√3 for u from 0 to 1):
    /// 20·(120 + 1/√3 − √3/2) = 2400 − 10/√3. Which side is which follows the pair sewn.
    #[test]
    fn thicken_three_sheets_on_one_edge_keeps_every_wall() {
        let h = 3f64.sqrt() / 2.0;
        let sheet = |x: Vec3| {
            let r = Region2 {
                outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(40.0, 20.0), Vec2::new(0.0, 20.0)]),
                holes: vec![],
            };
            patch_region(&Plane { origin: Vec3::ZERO, x, y: Vec3::Z }, &r).unwrap()
        };
        let (a, b, c) = (sheet(Vec3::X), sheet(Vec3::new(-0.5, h, 0.0)), sheet(Vec3::new(-0.5, -h, 0.0)));
        let s = stitch(&[&a, &b, &c], 1e-3).unwrap();
        let t = thicken(&s, 1.0, true).unwrap();
        let v = measure(&t).unwrap().volume;
        let want = 2400.0 - 5.0 * 3f64.sqrt();
        assert!(!t.is_surface() && rel(v, want) < 1e-9 && t.validity().is_empty(), "{v} vs {want}");
        let mut sides = [1.0, -1.0].map(|one_side| {
            let t = thicken(&s, one_side, false).unwrap();
            assert!(!t.is_surface());
            measure(&t).unwrap().volume
        });
        sides.sort_by(f64::total_cmp);
        let want = [2400.0 - 20.0 / 3f64.sqrt(), 2400.0 - 10.0 / 3f64.sqrt()];
        assert!(sides.iter().zip(want).all(|(&v, w)| rel(v, w) < 1e-9), "{sides:?} vs {want:?}");
    }

    /// Sheets 38.11, 19.97 and 37.81 long and 50 tall on the Z axis at 0°, 240° and 120°,
    /// thickened by 1 to one side (#37023). Stitch sews two of them, whose walls turn into the
    /// 120° between them and are mitred; the third's wall is in another third of the turn. Each
    /// of the two sewn walls has a triangle of legs 1 and cot 60° = 1/√3 beyond the mitre, so
    /// they share 2 · 1/(2√3) = 1/√3 of section: (38.11 + 19.97 + 37.81)·50 − 50/√3 =
    /// 4794.5 − 28.867513 = 4765.632487.
    #[test]
    fn thicken_a_star_to_one_side_keeps_the_walls_it_has() {
        let h = 3f64.sqrt() / 2.0;
        let sheet = |x: Vec3, length: f64| {
            let r = Region2 {
                outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(length, 0.0), Vec2::new(length, 50.0), Vec2::new(0.0, 50.0)]),
                holes: vec![],
            };
            patch_region(&Plane { origin: Vec3::ZERO, x, y: Vec3::Z }, &r).unwrap()
        };
        let (a, b, c) = (sheet(Vec3::X, 38.11), sheet(Vec3::new(-0.5, -h, 0.0), 19.97), sheet(Vec3::new(-0.5, h, 0.0), 37.81));
        let s = stitch(&[&a, &b, &c], 1e-3).unwrap();
        let t = thicken(&s, 1.0, false).unwrap();
        let v = measure(&t).unwrap().volume;
        let want = 4794.5 - 50.0 / 3f64.sqrt();
        assert!(!t.is_surface() && rel(v, want) < 1e-9, "{v} vs {want}");
    }

    /// A 50 × 40 floor and a web 50 wide and 10 along its slope, leaning 30° from the floor's
    /// middle, thickened by 1 to one side (#37023). With the web above and the floor's wall
    /// below, the two share nothing: 50·40 + 50·10 = 2500. With the web below and the floor's
    /// wall above, the same.
    #[test]
    fn thicken_a_leaning_web_to_one_side_keeps_both_walls() {
        let h = 3f64.sqrt() / 2.0;
        let sheet = |plane: Plane, height: f64| {
            let r = Region2 {
                outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(50.0, 0.0), Vec2::new(50.0, height), Vec2::new(0.0, height)]),
                holes: vec![],
            };
            patch_region(&plane, &r).unwrap()
        };
        let webbed = |up: f64| {
            let floor = sheet(Plane::XY, 40.0);
            let web = sheet(Plane { origin: Vec3::new(50.0, 20.0, 0.0), x: -Vec3::X, y: Vec3::new(0.0, 0.5, up * h) }, 10.0);
            stitch(&[&floor, &web], 1e-3).unwrap()
        };
        for up in [1.0, -1.0] {
            let t = thicken(&webbed(up), -up, false).unwrap();
            let v = measure(&t).unwrap().volume;
            assert!(!t.is_surface() && rel(v, 2500.0) < 1e-9, "{up}: {v}");
        }
    }

    /// Sheets 41.3, 23.6, 34.9 and 17.2 long and 50 tall on the Z axis along +X, +Y, −X and −Y
    /// (#37023). Stitch sews the first two and the last two, each pair on its own edge along the
    /// axis, so no edge is free and none has three faces. Each pair is a mitred angle of 90°: to
    /// one side by 1 its section is the two lengths less the square corner counted twice (inside
    /// the angle) or plus the corner left open (outside). Inside both angles the walls only touch
    /// along the axis: (41.3 + 23.6 − 1 + 34.9 + 17.2 − 1) · 50 = 115 · 50 = 5750. Outside both,
    /// the pairs' sections are 65.9 and 53.1, and each runs 1 past the axis across a wall of the
    /// other: the walls along +X and −Y share a unit square, those along +Y and −X another, so
    /// (65.9 + 53.1 − 2) · 50 = 5850. Half each way the sections are 64.9 and 52.1, sharing the
    /// unit square on the axis: 116 · 50 = 5800.
    #[test]
    fn thicken_four_sheets_sewn_in_pairs_on_one_edge_keeps_every_wall() {
        let sheet = |x: Vec3, length: f64| {
            let r = Region2 {
                outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(length, 0.0), Vec2::new(length, 50.0), Vec2::new(0.0, 50.0)]),
                holes: vec![],
            };
            patch_region(&Plane { origin: Vec3::ZERO, x, y: Vec3::Z }, &r).unwrap()
        };
        let (a, b) = (sheet(Vec3::X, 41.3), sheet(Vec3::Y, 23.6));
        let (c, d) = (sheet(-Vec3::X, 34.9), sheet(-Vec3::Y, 17.2));
        let s = stitch(&[&a, &b, &c, &d], 1e-3).unwrap();
        let t = thicken(&s, 1.0, true).unwrap();
        let v = measure(&t).unwrap().volume;
        assert!(!t.is_surface() && rel(v, 5800.0) < 1e-9 && t.validity().is_empty(), "{v}");
        let mut sides = [1.0, -1.0].map(|one_side| {
            let t = thicken(&s, one_side, false).unwrap();
            assert!(!t.is_surface());
            measure(&t).unwrap().volume
        });
        sides.sort_by(f64::total_cmp);
        assert!(sides.iter().zip([5750.0, 5850.0]).all(|(&v, w)| rel(v, w) < 1e-9), "{sides:?}");
    }

    /// A 100 × 80 floor and a 100 × 50 web standing on its middle, thickened by 3 half each way
    /// (#37023): the slabs are 100·80·3 = 24000 and 100·50·3 = 15000, and share the web's foot
    /// inside the floor, 100·3·1.5 = 450: 38550.
    #[test]
    fn thicken_a_tee_keeps_the_whole_floor() {
        let sheet = |plane: Plane, height: f64| {
            let r = Region2 {
                outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Vec2::new(100.0, height), Vec2::new(0.0, height)]),
                holes: vec![],
            };
            patch_region(&plane, &r).unwrap()
        };
        let floor = sheet(Plane::XY, 80.0);
        let web = sheet(Plane { origin: Vec3::new(0.0, 40.0, 0.0), x: Vec3::X, y: Vec3::Z }, 50.0);
        let s = stitch(&[&floor, &web], 1e-3).unwrap();
        let t = thicken(&s, 3.0, true).unwrap();
        let v = measure(&t).unwrap().volume;
        assert!(!t.is_surface() && rel(v, 38550.0) < 1e-9 && t.validity().is_empty(), "{v}");
    }

    /// `sheet` thickened by `thickness` is one valid solid of `volume` that has both skins of
    /// every face.
    fn check_whole_wall(what: &str, sheet: &Body, thickness: f64, symmetric: bool, volume: f64) {
        let case = format!("{what}, thickness={thickness}, symmetric={symmetric}");
        let wall = thicken(sheet, thickness, symmetric).unwrap_or_else(|e| panic!("{case}: {e}"));
        let got = measure(&wall).unwrap().volume;
        assert!(rel(got, volume) < 1e-9, "{case}: {got} vs {volume}");
        assert!(!wall.is_surface() && wall.validity().is_empty(), "{case}: {:?}", wall.validity());
        assert_eq!(wall.material_region_count(), 1, "{case}");
        let origins: BTreeSet<FaceOrigin> = wall.history().unwrap().faces.iter().flat_map(|f| f.origins.clone()).collect();
        for face in 0..sheet.face_count() {
            for skin in [FaceOrigin::Face { operand: 0, face }, FaceOrigin::Offset { operand: 0, face }] {
                assert!(origins.contains(&skin), "{case}: no {skin:?}");
            }
        }
    }

    /// Two 50 × 50 floors side by side, the second with 20 high walls on its two long free edges
    /// (#41938): the folds end where the first floor starts, and it was left out of the wall.
    ///
    /// The sheet is 2·2500 + 2·1000 = 7000 mm². A wall centred on a square fold neither gains nor
    /// loses there: 7000·t. On one side, each of the two folds, 50 long, gains or loses a square
    /// of side t: 7000·t ± 100·t².
    #[test]
    fn thicken_a_floor_that_runs_on_past_its_walls() {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        let sheets = |turned: bool| {
            // Each with its normal up or into the trough, or all of them the other way.
            let face = |origin, a, b, w, h| if turned { open_rectangle(origin, b, a, h, w) } else { open_rectangle(origin, a, b, w, h) };
            let parts = [
                face(Vec3::ZERO, x, y, 50.0, 50.0),
                face(x * 50.0, x, y, 50.0, 50.0),
                face(x * 50.0, z, x, 20.0, 50.0),
                face(x * 50.0 + y * 50.0, x, z, 50.0, 20.0),
            ];
            stitch(&parts.iter().collect::<Vec<_>>(), 1e-3).unwrap()
        };
        for turned in [false, true] {
            let sheet = sheets(turned);
            // The side the normals point to: into the trough, or out of it.
            let into = if turned { -1.0 } else { 1.0 };
            for t in [2.0, 6.0] {
                check_whole_wall("centred", &sheet, t, true, 7000.0 * t);
                check_whole_wall("into the trough", &sheet, t * into, false, 7000.0 * t - 100.0 * t * t);
                check_whole_wall("out of the trough", &sheet, -t * into, false, 7000.0 * t + 100.0 * t * t);
            }
        }
    }

    /// A round that runs on past a wall (#41938): a floor 40 wide that turns up at one side
    /// through a quarter round of radius 8, 60 long, with a 20 high wall on its other side for the
    /// first 30 only. Centred, every strip counts its area times t: 60·(40 + 4π) + 30·20.
    #[test]
    fn thicken_a_round_that_runs_on_past_a_wall() {
        let across = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let floor = line([0.0, 0.0], [40.0, 0.0]);
        let quarter = std::f64::consts::FRAC_PI_2;
        let round = Seg2::Arc { center: Vec2::new(40.0, 8.0), radius: 8.0, start: -quarter, sweep: quarter };
        let walled = extrude_sheet(&across, &[vec![line([0.0, 20.0], [0.0, 0.0]), floor, round]], 0.0, 30.0).unwrap();
        let plain = extrude_sheet(&across, &[vec![floor, round]], 30.0, 60.0).unwrap();
        let sheet = stitch(&[&walled, &plain], 1e-3).unwrap();
        for t in [2.0, -2.0] {
            check_whole_wall("round past a wall", &sheet, t, true, t.abs() * (60.0 * (40.0 + 4.0 * std::f64::consts::PI) + 600.0));
        }
    }

    /// Two square floors of side s beside each other, the second with a wall of height h up from
    /// each of its two edges square to their seam, thickened by t half each way (#41938: the first
    /// floor was left out, s²t too little, without a word). Half each way the mitres cancel along both
    /// creases: V = 2(s² + sh)t. A refusal that names the missing part is as true.
    #[test]
    fn thicken_two_floors_half_each_way_leaves_neither_out() {
        for s in [30.0, 50.0, 400.0] {
            let h = 0.4 * s;
            let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
            let faces = [
                open_rectangle(Vec3::ZERO, y, x, s, s),
                open_rectangle(x * s, y, x, s, s),
                open_rectangle(x * s, x, z, s, h),
                open_rectangle(Vec3::new(s, s, 0.0), x, z, s, h),
            ];
            let sheet = stitch(&faces.iter().rev().collect::<Vec<_>>(), 1e-6).unwrap();
            assert_eq!((sheet.face_count(), sheet.shell_count()), (4, 1), "side {s}");
            for t in [0.01 * s, 0.04 * s] {
                match thicken(&sheet, t, true) {
                    Ok(wall) => {
                        let (v, want) = (measure(&wall).unwrap().volume, 2.0 * (s * s + s * h) * t);
                        assert!(rel(v, want) < 1e-9 && wall.validity().is_empty(), "side {s}, by {t}: {v}, not {want}");
                    }
                    Err(e) => assert!(e.to_string().contains("missing the part of the sheet"), "side {s}, by {t}: {e}"),
                }
            }
        }
    }

    #[test]
    fn thicken_a_cylinder_side_and_a_box_top() {
        let c = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        // The side of the cylinder cut in half at x = 0, offset outward by 1: half of a ring.
        let halves = crate::split_by_plane(&c, &Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap()).unwrap();
        let cut = halves.into_iter().find(|b| measure(b).unwrap().bbox.min.x > -1e-6).unwrap();
        // (It comes in pieces round the axis: picked all the way round.)
        let round: Vec<Vec3> = (-4..=4).map(|k| f64::from(k) * 0.35).map(|a| Vec3::new(10.0 * a.det_cos(), 10.0 * a.det_sin(), 10.0)).collect();
        let half = copy_faces(&cut, &round).unwrap();
        assert!(rel(measure(&half).unwrap().area, std::f64::consts::PI * 10.0 * 20.0) < 1e-3, "the half side");
        let v = measure(&thicken(&half, 1.0, false).unwrap()).unwrap().volume;
        let want = std::f64::consts::PI * (121.0 - 100.0) / 2.0 * 20.0;
        assert!(rel(v, want) < 3e-4, "{v} vs {want}"); // (measured on meshes)
        // The whole side (one face, closed round its seam): the whole ring, inward.
        let side = copy_faces(&c, &[Vec3::new(7.0, 7.0, 10.0)]).unwrap();
        assert_eq!(side.face_count(), 1);
        let v = measure(&thicken(&side, -1.0, false).unwrap()).unwrap().volume;
        let want = std::f64::consts::PI * (100.0 - 81.0) * 20.0;
        assert!(rel(v, want) < 3e-4, "{v} vs {want}"); // (measured on meshes)
        // Two faces meeting at a sharp edge: two slabs and, the offsets extended until they
        // meet, the 1 × 1 × 10 block along the edge: 2·100 + 10.
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let two = copy_faces(&b, &[Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0)]).unwrap();
        let v = measure(&thicken(&two, 1.0, false).unwrap()).unwrap().volume;
        assert!(rel(v, 210.0) < 1e-9, "{v}");
    }

    /// A small round patch of a sphere shell's face, cut by a cylinder about a radial line,
    /// thickened by 0.03 (#23077: across the face's seam the wall merge's topology test left
    /// an offset face on a surface turned the whole way round under its old domain, and the
    /// export refused its trims as off the spline's knot range). The cap: polar angles 0 to
    /// 0.5 between radii `outer` − 1 and `outer`, revolved a whole turn about Z, so its seam
    /// lies in the XZ plane at x > 0. The patch: the outer face within a = 2.655 of the radial
    /// line at polar angle 0.25, in the seam's plane (two faces, across the seam) and turned 1
    /// rad about Z (one face, off it). The same case thickened out is a kernel case
    /// (`shell/23077-thicken-sphere-patch-across-its-seam*`); this one goes through
    /// SolidCraft's export, where the refusal was met.
    ///
    /// Thicken offsets the face along its normals, radially, and closes its sides along them:
    /// thickened from radius R0 to R1 the slab is the cone of half angle α (sin α = a/R, the
    /// patch's rim) between them, 2π(1 − cos α)(R1³ − R0³)/3, with R0, R1 = R, R + t out and
    /// R ∓ t/2 half each way. Inside the rim, the slab within r < a of the line is
    /// 2π/3·[ρ³ − (ρ² − r²)^(3/2)] from R0 to R1, wherever the seam runs (the issue's off-seam
    /// slices, 0.178217758, 0.411164981 and 0.060449535 between radii 0, 1.375, 2.5 and 2.625
    /// on the R 52.5 face, are these).
    ///
    /// The bound, from the input's tolerance τ (the patch's largest edge tolerance), never the
    /// result's: the measure integrates to 10⁻⁸ relative. A rim within τ of both the sphere
    /// and the cylinder r (normals at 90° − α_r, sin α_r = r/R) lies at most
    /// τ(1 + sin α_r)/cos α_r from the exact circle along the sphere; the walls carry it out
    /// radially, by at most R1/R, and the walls are at most 2πr·t·R1/R across, so the volume
    /// moves by at most 2πr·t·(R1/R)²·τ(1 + sin α_r)/cos α_r. The result's own edge
    /// tolerances stay within τ·R1/R, the offset of the input's.
    fn thicken_a_sphere_patch_across_its_seam(outer: f64) {
        use solidcraft_kernel_api::profiles::{ProfileCurve, Profiles as _};
        use std::f64::consts::{PI, TAU};
        let (a, t, top, inner) = (2.655, 0.03, 0.5f64, outer - 1.0);
        let arc = |r: f64| ProfileCurve::Arc { center: [0.0; 3], axis: [0.0, 1.0, 0.0], reference: [0.0, 0.0, 1.0], radius: r, start: 0.0, end: top };
        let at = |r: f64| [r * top.det_sin(), 0.0, r * top.det_cos()];
        // 1 − (1 − x)^(3/2) without cancellation.
        let shell = |x: f64| -(1.5 * (-x).det_ln_1p()).det_exp_m1();
        let tau = |b: &Body| b.record().edges.iter().map(|e| e.tolerance).fold(b.tolerance(), f64::max);
        let profile = [
            ProfileCurve::Line { start: [0.0, 0.0, inner], end: [0.0, 0.0, outer] },
            arc(outer),
            ProfileCurve::Line { start: at(outer), end: at(inner) },
            arc(inner),
        ];
        let cap = crate::backend::Solidcore.revolve_curves(&profile, [0.0; 3], [0.0, 0.0, 1.0], TAU, false, None).unwrap();
        let face = (0..cap.face_count())
            .find(|f| measure(&crate::offset_surface(&cap, &[*f], 0.0, 0.01).unwrap()).unwrap().bbox.max.z > outer - 0.1)
            .unwrap();
        let sheet = crate::offset_surface(&cap, &[face], 0.0, 0.01).unwrap();
        // The slab from R0 to R1 (its cone, and within r of the line), and the bound above.
        let cone = |r0: f64, r1: f64| {
            let s = a / outer;
            2.0 * PI * s * s / (1.0 + (1.0 - s * s).sqrt()) * (r1.det_powi(3) - r0.det_powi(3)) / 3.0
        };
        let within =
            |r: f64, r0: f64, r1: f64| 2.0 * PI / 3.0 * (r1.det_powi(3) * shell((r / r1).det_powi(2)) - r0.det_powi(3) * shell((r / r0).det_powi(2)));
        let bound = |v: f64, r: f64, r1: f64, tau: f64| {
            let s = r / outer;
            1e-8 * v + 2.0 * PI * r * t * (r1 / outer).det_powi(2) * tau * (1.0 + s) / (1.0 - s * s).sqrt()
        };
        for (turn, counts, what) in [(0.0f64, [2, 3, 6, 8, 4], "across the seam"), (1.0, [1, 1, 3, 3, 2], "off the seam")] {
            let what = format!("R {outer}, {what}");
            let dir = Vec3::new(0.25f64.det_sin() * turn.det_cos(), 0.25f64.det_sin() * turn.det_sin(), 0.25f64.det_cos());
            let tube = |r: f64| cylinder(dir * (outer - 20.0), dir, r, 40.0).unwrap();
            let patch = crate::boolean(&sheet, &tube(a), crate::BoolOp::Intersect).unwrap().unwrap();
            assert_eq!([patch.face_count(), patch.edge_count()], [counts[0], counts[1]], "{what}: the patch");
            let tau0 = tau(&patch);
            eprintln!("{what}: τ = {tau0}");
            let mut sides = vec![(t, false, outer, outer + t)];
            if turn == 0.0 {
                sides.push((t, true, outer - t / 2.0, outer + t / 2.0));
            }
            for (thickness, symmetric, r0, r1) in sides {
                let what = format!("{what}, symmetric {symmetric}");
                let slab = thicken(&patch, thickness, symmetric).unwrap_or_else(|e| panic!("{what}: {e}"));
                assert!(!slab.is_surface() && slab.validity().is_empty(), "{what}: {:?}", slab.validity());
                assert_eq!([slab.face_count(), slab.edge_count(), slab.vertex_count()], [counts[2], counts[3], counts[4]], "{what}");
                assert!(tau(&slab) <= tau0 * r1 / outer, "{what}: the slab's tolerance {} past {tau0}", tau(&slab));
                let (v, want) = (measure(&slab).unwrap().volume, cone(r0, r1));
                let room = bound(want, a, r1, tau0);
                eprintln!("{what}: {v} vs {want}: off by {:e}, bound {room:e}", (v - want).abs());
                assert!((v - want).abs() <= room, "{what}: {v} vs {want}");
                if symmetric || turn != 0.0 {
                    continue;
                }
                // The slab across the seam, cut within 1.375, 2.5 and 2.625 of the line.
                for r in [1.375, 2.5, 2.625] {
                    let core = crate::boolean(&slab, &tube(r), crate::BoolOp::Intersect).unwrap().unwrap();
                    assert!(core.validity().is_empty(), "{what}, within {r}: {:?}", core.validity());
                    let (v, want) = (measure(&core).unwrap().volume, within(r, r0, r1));
                    let room = bound(want, r, r1, tau0);
                    eprintln!("{what}, within {r}: {v} vs {want}: off by {:e}, bound {room:e}", (v - want).abs());
                    assert!((v - want).abs() <= room, "{what}, within {r}: {v} vs {want}");
                }
            }
        }
    }

    #[test]
    fn thicken_a_sphere_patch_across_its_faces_seam() {
        thicken_a_sphere_patch_across_its_seam(52.5);
    }

    /// The face of the cap below, R 50 (#23077 found it refused the same way).
    #[test]
    fn thicken_a_sphere_patch_across_the_seam_of_the_face_below() {
        thicken_a_sphere_patch_across_its_seam(50.0);
    }

    /// A box's six faces (20 mm) stitched to stay a surface: one closed shell round an empty
    /// region, 6 · 400 = 2400 in area, volume 0, its history the stitch's. The surface z = 8 trims
    /// it: the bottom and four walls 8 high, 400 + 4 · 20 · 8 = 1040, and it trims that surface to
    /// the 400 inside. Thickened half a millimetre each way it is the hollow box
    /// 21³ - 19³ = 2402. Stitched again it is the solid, 8000.
    #[test]
    fn a_stitch_that_stays_a_surface_is_trimmed_thickened_and_made_a_solid() {
        use crate::history::BodyHistory as _;
        let cube = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let sides = [(10.0, 10.0, 0.0), (10.0, 10.0, 20.0), (0.0, 10.0, 10.0), (20.0, 10.0, 10.0), (10.0, 0.0, 10.0), (10.0, 20.0, 10.0)];
        let sides: Vec<Body> = sides.iter().map(|&(x, y, z)| copy_faces(&cube, &[Vec3::new(x, y, z)]).unwrap()).collect();
        let refs: Vec<&Body> = sides.iter().collect();
        for requested in [false, true] {
            let shell = stitch_as_surface(&refs, 0.0, requested, false).unwrap();
            assert!(shell.is_surface() && shell.material_region_count() == 0);
            assert_eq!((shell.face_count(), shell.shell_count(), shell.open_edge_count().unwrap()), (6, 1, 0));
            assert!(shell.validity().is_empty(), "{:?}", shell.validity());
            let m = measure(&shell).unwrap();
            assert!(rel(m.area, 2400.0) < 1e-9 && m.volume.abs() < 1e-9, "{} {}", m.area, m.volume);
            let h = shell.history().unwrap();
            h.check(&shell, &refs).unwrap();
            assert_eq!(h.operands, 6);

            let at = Plane::XY.offset(8.0);
            let square = Loop2::polygon(&[Vec2::new(-5.0, -5.0), Vec2::new(25.0, -5.0), Vec2::new(25.0, 25.0), Vec2::new(-5.0, 25.0)]);
            let knife = patch_region(&at, &Region2 { outer: square, holes: vec![] }).unwrap();
            let (low, inside) = (Vec3::new(10.0, 10.0, 0.0), Vec3::new(10.0, 10.0, 8.0));
            let cut = crate::trim_sheet_keep(&shell, &knife, crate::TrimKeep::Side(low)).unwrap();
            let (a, b) = crate::mutual_trim(&shell, &knife, crate::TrimKeep::Side(low), crate::TrimKeep::Side(inside), false).unwrap();
            for part in [&cut, &a] {
                assert!(rel(measure(part).unwrap().area, 1040.0) < 1e-9 && part.face_count() == 5 && part.open_edge_count().unwrap() == 4);
            }
            assert!(rel(measure(&b).unwrap().area, 400.0) < 1e-9);
            assert!(crate::trim_sheet_keep(&cube, &knife, crate::TrimKeep::Side(low)).is_err(), "a solid is not trimmed");

            let wall = thicken(&shell, 1.0, true).unwrap();
            assert_eq!((wall.shell_count(), wall.material_region_count()), (2, 1));
            assert!(rel(measure(&wall).unwrap().volume, 2402.0) < 1e-7, "{}", measure(&wall).unwrap().volume);

            let solid = stitch(&[&shell], 0.0).unwrap();
            assert!(!solid.is_surface() && rel(measure(&solid).unwrap().volume, 8000.0) < 1e-9);
        }
        // An open result is the stitch's own.
        let open = stitch_as_surface(&refs[1..], 0.0, true, false).unwrap();
        assert!(open.is_surface() && open.open_edge_count().unwrap() == 4);
    }

    /// A stitch of a box's six faces and a square apart from them stays one surface body of a
    /// closed shell and an open one. STEP and IGES keep both (#35269 writes a closed surface's
    /// shell): seven faces come back, 6 · 400 + 100 = 2500 in area, none of them a solid's in STEP.
    #[test]
    fn a_surface_of_a_closed_and_an_open_shell_is_exported_whole() {
        let cube = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let sides = [(10.0, 10.0, 0.0), (10.0, 10.0, 20.0), (0.0, 10.0, 10.0), (20.0, 10.0, 10.0), (10.0, 0.0, 10.0), (10.0, 20.0, 10.0)];
        let mut parts: Vec<Body> = sides.iter().map(|&(x, y, z)| copy_faces(&cube, &[Vec3::new(x, y, z)]).unwrap()).collect();
        let square = Loop2::polygon(&[Vec2::new(40.0, 0.0), Vec2::new(50.0, 0.0), Vec2::new(50.0, 10.0), Vec2::new(40.0, 10.0)]);
        parts.push(patch_region(&Plane::XY, &Region2 { outer: square, holes: vec![] }).unwrap());
        let refs: Vec<&Body> = parts.iter().collect();
        let both = stitch_as_surface(&refs, 0.0, true, false).unwrap();
        assert!(both.is_surface() && both.material_region_count() == 0);
        assert_eq!((both.face_count(), both.shell_count(), both.open_edge_count().unwrap()), (7, 2, 4));

        let step = crate::step_export(&[&both], "t").unwrap();
        assert_eq!(step.matches("ADVANCED_FACE(").count(), 7, "{step}");
        assert_eq!((step.matches("CLOSED_SHELL(").count(), step.matches("OPEN_SHELL(").count()), (1, 1), "{step}");
        assert!(!step.contains("MANIFOLD_SOLID_BREP("), "{step}");
        let body = crate::ExportBody { name: "Both".into(), body: &both, color: None };
        let iges = crate::iges_export_bodies(&[body], &crate::StepHeader::default()).unwrap();
        for (kind, read) in [("STEP", crate::step_import(&step).unwrap()), ("IGES", crate::iges_import(&iges).unwrap())] {
            let faces: usize = read.bodies.iter().map(|b| b.body.face_count()).sum();
            let area: f64 = read.bodies.iter().map(|b| measure(&b.body).unwrap().area).sum();
            assert!(faces == 7 && rel(area, 2500.0) < 1e-9, "{kind}: {faces} faces, area {area}");
            assert!(kind == "IGES" || read.bodies.iter().all(|b| b.body.is_surface()), "{kind}: a surface came back a solid");
        }
    }

    /// A curved closed surface stitched to stay one: a cylinder's side and ends (radius 5, 10
    /// long), 2π · 5 · 10 + 2 · π · 5² = 150π in area, volume 0, and sound: its measure of no
    /// material is 0, which is no fault in a surface. Stitched again it is the solid π · 5² · 10
    /// = 250π.
    #[test]
    fn a_curved_stitch_that_stays_a_surface_is_sound() {
        use std::f64::consts::PI;
        let can = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let parts: Vec<Body> = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(1.0, 1.0, 10.0)]
            .iter()
            .map(|&p| copy_faces(&can, &[p]).unwrap())
            .collect();
        let refs: Vec<&Body> = parts.iter().collect();
        for requested in [false, true] {
            let shell = stitch_as_surface(&refs, 0.0, requested, false).unwrap();
            assert!(shell.is_surface() && shell.material_region_count() == 0);
            assert_eq!((shell.face_count(), shell.shell_count(), shell.open_edge_count().unwrap()), (3, 1, 0));
            assert!(shell.validity().is_empty(), "{:?}", shell.validity());
            let m = measure(&shell).unwrap();
            assert!(rel(m.area, 150.0 * PI) < 1e-9 && m.volume.abs() < 1e-9, "{} {}", m.area, m.volume);
            let solid = stitch(&[&shell], 0.0).unwrap();
            assert!(!solid.is_surface() && rel(measure(&solid).unwrap().volume, 250.0 * PI) < 1e-9, "{}", measure(&solid).unwrap().volume);
        }
    }

    /// The refusal of a gap too wide to close: what helps, and no size, which would be a guess.
    #[track_caller]
    fn assert_too_wide_a_gap(stitched: Result<Body>) {
        let refused = stitched.unwrap_err().to_string();
        assert!(refused.contains("too wide to close") && refused.contains("use a smaller tolerance"), "{refused}");
        assert!(!refused.contains(|c: char| c.is_ascii_digit()), "{refused}");
    }

    /// #41913: two square sheets, one level and one upright, `gap` above it. Up to half a millimetre
    /// they are sewn, both areas whole and six edges open. Over it a joined corner would need a
    /// tolerance above the 1 mm a body may have, so the refusal says the gap is too wide and what
    /// helps. The upright sheet leaning away (its lower edge 0.2 mm up at one end and 2 mm at the
    /// other) is refused for its wider end.
    #[test]
    fn a_stitch_across_too_wide_a_gap_says_so_and_what_helps() {
        for side in [100.0, 1000.0] {
            let slab = box_solid(Vec3::ZERO, Vec3::new(side, side, side)).unwrap();
            let level = copy_faces(&slab, &[Vec3::new(side / 2.0, side / 2.0, 0.0)]).unwrap();
            let upright = |gap: f64| {
                let raised = box_solid(Vec3::new(0.0, 0.0, gap), Vec3::new(side, side, side + gap)).unwrap();
                copy_faces(&raised, &[Vec3::new(0.0, side / 2.0, gap + side / 2.0)]).unwrap()
            };
            for (stays_surface, one_way) in [(false, false), (false, true), (true, false), (true, true)] {
                let sewn = |wall: &Body| match (stays_surface, one_way) {
                    (true, _) => stitch_as_surface(&[&level, wall], 10.0, true, one_way),
                    (false, true) => stitch_sheets_at_requested_tolerance(&[&level, wall], 10.0),
                    (false, false) => stitch_at_requested_tolerance(&[&level, wall], 10.0),
                };
                for gap in [0.0, 0.1, 0.4, 0.49] {
                    let body = sewn(&upright(gap)).unwrap();
                    assert_eq!((body.face_count(), body.open_edge_count().unwrap()), (2, 6), "{side} {gap}");
                    assert!(rel(measure(&body).unwrap().area, 2.0 * side * side) < 1e-6, "{side} {gap}");
                }
                for gap in [0.50001, 0.501, 1.0, 5.0] {
                    assert_too_wide_a_gap(sewn(&upright(gap)));
                }
            }
        }
        let upright = |low: f64, high: f64| {
            let corners = [(0.0, low), (100.0, high), (100.0, 100.0), (0.0, 100.0)].map(|(x, y)| Vec2::new(x, y));
            let segs = (0..4).map(|k| Seg2::Line { a: corners[k], b: corners[(k + 1) % 4] }).collect();
            let plane = Plane { origin: Vec3::ZERO, x: Vec3::Y, y: Vec3::Z };
            let slab = crate::extrude(&plane, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 5.0).unwrap().remove(0);
            copy_faces(&slab, &[Vec3::new(0.0, 50.0, 50.0)]).unwrap()
        };
        let slab = box_solid(Vec3::ZERO, Vec3::new(100.0, 100.0, 100.0)).unwrap();
        let level = copy_faces(&slab, &[Vec3::new(50.0, 50.0, 0.0)]).unwrap();
        assert_too_wide_a_gap(stitch_at_requested_tolerance(&[&level, &upright(0.2, 2.0)], 10.0));
        assert_eq!(stitch_at_requested_tolerance(&[&level, &upright(0.2, 0.4)], 10.0).unwrap().open_edge_count().unwrap(), 6);
    }

    /// #41913: a round and a square tube with a lid below them. The seam closes on itself, so its
    /// corners need a wider tolerance than the straight seam's: a lid 0.24 mm below is sewn, the
    /// tube's top the only rim left open, and one 0.3 mm below is refused, without naming a gap or
    /// a limit that don't hold there.
    #[test]
    fn a_tube_with_a_lid_too_far_below_it_is_refused_without_a_wrong_size() {
        let round = |from: f64, to: f64| cylinder(Vec3::new(0.0, 0.0, from), Vec3::Z, 10.0, to - from).unwrap();
        let square = |from: f64, to: f64| box_solid(Vec3::new(-10.0, -10.0, from), Vec3::new(10.0, 10.0, to)).unwrap();
        let sides = [Vec3::X, Vec3::Y, -Vec3::X, -Vec3::Y].map(|d| d * 10.0 + Vec3::Z * 10.0);
        let round_tube = copy_faces(&round(0.0, 20.0), &[sides[0]]).unwrap();
        let square_tube = copy_faces(&square(0.0, 20.0), &sides).unwrap();
        for (tube, open) in [(&round_tube, 1), (&square_tube, 4)] {
            let sewn = |gap: f64| {
                let below = if open == 1 { round(-gap - 5.0, -gap) } else { square(-gap - 5.0, -gap) };
                let lid = copy_faces(&below, &[Vec3::new(0.0, 0.0, -gap)]).unwrap();
                stitch_at_requested_tolerance(&[tube, &lid], 1.0)
            };
            assert_eq!(sewn(0.24).unwrap().open_edge_count().unwrap(), open);
            assert_too_wide_a_gap(sewn(0.3));
        }
    }

    /// #41872: two upright sheets joined along an edge, the taller one curved, thickened away from
    /// the corner between them. Over the shorter one's top the taller wall's offset steps from the
    /// corner to its own end, along an arc: a straight segment there is 0.0007 mm off it. The
    /// volume is that of the two at the lower height, and the taller wall's strip above:
    /// `t (r + t / 2) angle` in section. The issue works out 437.885 and 496.421 mm³ for the first
    /// pair by hand.
    #[test]
    fn a_curved_sheet_taller_than_the_one_it_joins_thickens_away_from_the_corner() {
        use std::f64::consts::{FRAC_PI_2, PI};
        // a wall of `radius` that leaves the corner at the origin along `heading` and turns left
        // over `angle`, or a straight one `length` long
        let arc = |heading: f64, radius: f64, angle: f64, height: f64| {
            let center = Vec2::new(-radius * heading.det_sin(), radius * heading.det_cos());
            let seg = Seg2::Arc { center, radius, start: heading - FRAC_PI_2, sweep: angle };
            extrude_sheet(&Plane::XY, &[vec![seg]], 0.0, height).unwrap()
        };
        let straight = |heading: f64, length: f64, height: f64| {
            let end = Vec2::new(length * heading.det_cos(), length * heading.det_sin());
            extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: end }]], 0.0, height).unwrap()
        };
        let volume = |a: &Body, b: &Body, t: f64| {
            let made = thicken(&stitch_at_requested_tolerance(&[a, b], 0.0).unwrap(), t, false).unwrap();
            assert!(!made.is_surface() && made.validity().is_empty(), "{:?}", made.validity());
            measure(&made).unwrap().volume
        };
        // the arc of the issue: 53.130 degrees
        let (heading, angle) = (24_f64.det_atan2(7.0) + FRAC_PI_2, 4_f64.det_atan2(3.0));
        for t in [0.5, 1.0, 2.0] {
            let strip = t * (25.0 + 0.5 * t) * angle;
            let level = volume(&arc(heading, 25.0, angle, 20.0), &straight(-FRAC_PI_2, 20.0, 20.0), t);
            for height in [20.1, 25.0, 60.0] {
                let v = volume(&arc(heading, 25.0, angle, height), &straight(-FRAC_PI_2, 20.0, 20.0), t);
                assert!((v - level - (height - 20.0) * strip).abs() < 1e-6 * v, "{t} {height}: {v}");
            }
            if t == 0.5 {
                assert!((level - 437.885).abs() < 1e-3, "{level}");
                assert!((level + 5.0 * strip - 496.421).abs() < 1e-3, "{level}");
            }
        }
        // two arcs, the second bending the other way round the corner
        for radius in [25.0, 100.0] {
            let second = |height: f64| arc(PI, 40.0, 0.4, height);
            let first = |height: f64| arc(0.5, radius, 0.3, height);
            let t = 1.0;
            let level = volume(&first(20.0), &second(20.0), t);
            let v = volume(&first(25.0), &second(20.0), t);
            let strips = [radius - 0.5 * t, radius + 0.5 * t].map(|r| level + 5.0 * t * r * 0.3);
            assert!(strips.iter().any(|want| (v - want).abs() < 1e-6 * v), "{radius}: {v}, not one of {strips:?}");
        }
    }

    /// #2693: thickening a closed sheet (sphere, box, or hexagonal torus) builds a hollow two-shell
    /// solid with exact analytic volume, while open sheets keep their existing single-shell behaviour
    /// and a thickness past curvature / room is refused clearly.
    #[test]
    fn thicken_closed_sheets_build_hollow_two_shell_solids() {
        use std::f64::consts::PI;

        let check_hollow = |body: &Body, want_v: f64, want_faces: usize, label: &str| {
            assert!(!body.is_surface(), "{label}: must be a closed solid");
            assert_eq!(body.shell_count(), 2, "{label}: expected 2 shells");
            assert_eq!(body.material_region_count(), 1, "{label}: expected 1 material region");
            assert_eq!(body.face_count(), want_faces, "{label}: face count");
            let r = body.record();
            assert_eq!(r.regions.len(), 3, "{label}: expected infinite + solid + void");
            assert!(!r.regions[1].void && r.regions[2].void, "{label}: {:?}", r.regions);
            assert!(body.validity().is_empty(), "{label}: {:?}", body.validity());
            let v = measure(body).unwrap().volume;
            assert!(rel(v, want_v) < 1e-7, "{label}: V {v} vs {want_v}");
        };

        // 1. Sphere sheet (R = 10, revolved semicircle full turn): +2, -2, symmetric 2 (±1).
        let semi = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 10.0, start: -std::f64::consts::FRAC_PI_2, sweep: PI }];
        let sphere_sheet = revolve_sheet(&Plane::XZ, &[semi], Vec2::ZERO, Vec2::new(0.0, 1.0), 0.0, 2.0 * PI).unwrap();
        assert_eq!(sphere_sheet.open_edge_count().unwrap(), 0);
        let sphere_v = |r: f64| (4.0 / 3.0) * PI * r * r * r;
        let s_pos = thicken(&sphere_sheet, 2.0, false).unwrap();
        let s_neg = thicken(&sphere_sheet, -2.0, false).unwrap();
        let s_sym = thicken(&sphere_sheet, 2.0, true).unwrap();
        let v_out = sphere_v(12.0) - sphere_v(10.0);
        let v_in = sphere_v(10.0) - sphere_v(8.0);
        let v_sym = sphere_v(11.0) - sphere_v(9.0);
        // Depending on the revolve's normal sense, +2 is either outward or inward and -2 the other.
        let (v_pos, v_neg) = (measure(&s_pos).unwrap().volume, measure(&s_neg).unwrap().volume);
        let sphere_outward = (v_pos - v_out).abs() < (v_pos - v_in).abs();
        check_hollow(&s_pos, if sphere_outward { v_out } else { v_in }, 2, "sphere +2");
        check_hollow(&s_neg, if sphere_outward { v_in } else { v_out }, 2, "sphere -2");
        check_hollow(&s_sym, v_sym, 2, "sphere sym 2");
        assert!((v_pos - v_neg).abs() > 500.0, "one-sided signs must differ: {v_pos} vs {v_neg}");
        // Curvature / room refusal on R = 10 sphere.
        let inward_too_thick = if sphere_outward { -12.0 } else { 12.0 };
        let err = thicken(&sphere_sheet, inward_too_thick, false).unwrap_err().to_string();
        assert!(!err.contains("invalid argument"), "expected clear refusal, got: {err}");
        assert!(thicken(&sphere_sheet, 24.0, true).is_err(), "symmetric 24 mm past R=10 must fail");

        // 2. Box sheet (20 x 20 x 20, all 6 faces stitched): +2, -2, symmetric 2 (±1).
        let box_b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let box_pts = [
            Vec3::new(10.0, 10.0, 0.0),
            Vec3::new(10.0, 10.0, 20.0),
            Vec3::new(0.0, 10.0, 10.0),
            Vec3::new(20.0, 10.0, 10.0),
            Vec3::new(10.0, 0.0, 10.0),
            Vec3::new(10.0, 20.0, 10.0),
        ];
        let box_faces: Vec<Body> = box_pts.iter().map(|p| copy_faces(&box_b, &[*p]).unwrap()).collect();
        let box_refs: Vec<&Body> = box_faces.iter().collect();
        let box_sheet = stitch(&box_refs, 0.0).unwrap();
        assert_eq!(box_sheet.open_edge_count().unwrap(), 0);
        let b_out = thicken(&box_sheet, 2.0, false).unwrap();
        let b_in = thicken(&box_sheet, -2.0, false).unwrap();
        let b_sym = thicken(&box_sheet, 2.0, true).unwrap();
        check_hollow(&b_out, 24.0_f64.det_powi(3) - 20.0_f64.det_powi(3), 12, "box +2");
        check_hollow(&b_in, 20.0_f64.det_powi(3) - 16.0_f64.det_powi(3), 12, "box -2");
        check_hollow(&b_sym, 22.0_f64.det_powi(3) - 18.0_f64.det_powi(3), 12, "box sym 2");
        // History on symmetric closed box: 6 Face origins (inner) + 6 Offset origins (outer).
        let bh = b_sym.history().expect("box sym history");
        let n_face = bh.faces.iter().filter(|f| matches!(f.origins.as_slice(), [FaceOrigin::Face { operand: 0, .. }])).count();
        let n_off = bh.faces.iter().filter(|f| matches!(f.origins.as_slice(), [FaceOrigin::Offset { operand: 0, .. }])).count();
        assert_eq!((n_face, n_off), (6, 6), "symmetric closed box history");
        let err = thicken(&box_sheet, -12.0, false).unwrap_err().to_string();
        assert!(err.contains("no room"), "expected clear no-room refusal, got: {err}");
        // Thickening an already-hollow solid is refused clearly.
        assert!(thicken(&b_out, 1.0, false).is_err());

        // 3. Hexagonal torus from #2693: regular hexagon circumradius 10 at x = 40 on XZ,
        //    swept round a circle of radius 40 on XY.
        //    Exact inradius r0 = 5 * sqrt(3). By Pappus, V(r) = 2*pi*40 * 2*sqrt(3)*r^2 = 160*sqrt(3)*pi*r^2.
        let r0 = 5.0 * 3.0_f64.sqrt();
        let hex_pts =
            [Vec2::new(50.0, 0.0), Vec2::new(45.0, r0), Vec2::new(35.0, r0), Vec2::new(30.0, 0.0), Vec2::new(35.0, -r0), Vec2::new(45.0, -r0)];
        let hex_segs: Vec<Seg2> = (0..6).map(|i| Seg2::Line { a: hex_pts[i], b: hex_pts[(i + 1) % 6] }).collect();
        let hex_plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
        let path = [crate::PathSeg::Arc { a: Vec3::new(40.0, 0.0, 0.0), center: Vec3::ZERO, axis: Vec3::Z, angle: 2.0 * PI }];
        let hex_torus = sweep_sheet(&hex_plane, std::slice::from_ref(&hex_segs), &path).unwrap();
        assert_eq!(hex_torus.face_count(), 6);
        assert_eq!(hex_torus.open_edge_count().unwrap(), 0);
        let hex_vol = |r: f64| 160.0 * 3.0_f64.sqrt() * PI * r * r;
        let h_v_out = hex_vol(r0 + 2.0) - hex_vol(r0);
        let h_v_in = hex_vol(r0) - hex_vol(r0 - 2.0);
        let h_v_sym = hex_vol(r0 + 1.0) - hex_vol(r0 - 1.0);
        let h_pos = thicken(&hex_torus, 2.0, false).unwrap();
        let h_neg = thicken(&hex_torus, -2.0, false).unwrap();
        let h_sym = thicken(&hex_torus, 2.0, true).unwrap();
        let h_pos_v = measure(&h_pos).unwrap().volume;
        let hex_outward = (h_pos_v - h_v_out).abs() < (h_pos_v - h_v_in).abs();
        check_hollow(&h_pos, if hex_outward { h_v_out } else { h_v_in }, 12, "hex torus +2");
        check_hollow(&h_neg, if hex_outward { h_v_in } else { h_v_out }, 12, "hex torus -2");
        check_hollow(&h_sym, h_v_sym, 12, "hex torus sym 2");
        // Inward past hexagon inradius (r0 ≈ 8.660) is refused clearly.
        let hex_too_thick = if hex_outward { -9.0 } else { 9.0 };
        let err = thicken(&hex_torus, hex_too_thick, false).unwrap_err().to_string();
        assert!(!err.contains("invalid argument"), "expected clear refusal, got: {err}");

        // 4. Existing open-sheet behaviour unchanged: 5-sided open hexagon thickens into a single-shell solid.
        let open_hex = sweep_sheet(&hex_plane, &[hex_segs[..5].to_vec()], &path).unwrap();
        assert!(open_hex.is_surface());
        let open_solid = thicken(&open_hex, 2.0, false).unwrap();
        assert!(!open_solid.is_surface());
        assert_eq!(open_solid.shell_count(), 1);
        assert_eq!(open_solid.face_count(), 12);
        assert!(open_solid.validity().is_empty());
    }

    /// The smallest edge of the rounded input a round in `group` was made from.
    fn seam_of(body: &Body, group: &[usize]) -> Option<usize> {
        let h = body.history()?;
        group
            .iter()
            .filter_map(|&f| h.faces.get(f))
            .flat_map(|f| f.origins.iter())
            .filter_map(|o| if let FaceOrigin::Edge { edge, .. } = o { Some(*edge) } else { None })
            .min()
    }

    /// Rounds are grouped by the edges they share (#24347): two rounds of opposite edges of a
    /// box's top are two groups, in the order of the box edges they replace, whichever order
    /// they were picked in; the four top edges' rounds and the corners between them run into
    /// each other and are one. Such a body, more than two faces besides its rounds, is not two
    /// surfaces and their rounds.
    #[test]
    fn rounds_that_share_edges_are_one_group_in_seam_order() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (front, back) = (Vec3::new(5.0, 0.0, 10.0), Vec3::new(5.0, 10.0, 10.0));
        for picks in [[front, back], [back, front]] {
            let (two, _) = crate::fillet_removing(&b, &picks, 1.0, crate::FilletTurn::Mitre).unwrap();
            let groups = round_groups(&two, &rounds_of(&two).unwrap()).unwrap();
            assert_eq!(groups.len(), 2, "{groups:?}");
            let seams: Vec<_> = groups.iter().map(|g| seam_of(&two, g)).collect();
            assert!(seams.iter().all(Option::is_some) && seams.windows(2).all(|w| w[0] < w[1]), "{seams:?}");
            // A solid's faces besides the two rounds are one piece: both points are on it.
            let err = rounded_parts(&two, Vec3::new(5.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 5.0)).unwrap_err().to_string();
            assert!(err.contains("the faces at the two points are joined other than through the rounds"), "{err}");
        }
        let top = [front, back, Vec3::new(0.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 10.0)];
        let (ring, _) = crate::fillet_removing(&b, &top, 1.0, crate::FilletTurn::Mitre).unwrap();
        let rounds = rounds_of(&ring).unwrap();
        assert!(rounds.len() >= 4, "{rounds:?}");
        assert_eq!(round_groups(&ring, &rounds).unwrap().len(), 1);
    }

    /// Two faces sewn along a whole edge are sewn whole; a face narrower than the edge it meets
    /// leaves the rest of that edge free, split where the narrower one ends, and is not (#24347).
    #[test]
    fn sewn_along_whole_edges_tells_a_partial_seam() {
        let wide = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let narrow = box_solid(Vec3::new(2.0, 0.0, 0.0), Vec3::new(8.0, 10.0, 10.0)).unwrap();
        let face = |b: &Body, p: Vec3| face_sheet(b, nearest_face(b, p).unwrap()).unwrap();
        let front = face(&wide, Vec3::new(5.0, 0.0, 5.0));
        let whole = stitch(&[&face(&wide, Vec3::new(5.0, 5.0, 10.0)), &front], 0.0).unwrap();
        assert!(whole.record().edges.iter().any(|e| matches!(e.uses.as_slice(), [u, v] if u.face != v.face)));
        assert!(sewn_along_whole_edges(&whole).unwrap());
        let part = stitch(&[&face(&narrow, Vec3::new(5.0, 5.0, 10.0)), &front], 0.0).unwrap();
        assert!(part.record().edges.iter().any(|e| matches!(e.uses.as_slice(), [u, v] if u.face != v.face)));
        assert!(!sewn_along_whole_edges(&part).unwrap());
    }

    /// The faces a seam runs across (#32434). The box x -10..10, y -5..5, z -10..0. A sheet in
    /// y = 0 (x -15..15, z -15..5) cuts its top, bottom and both ends and misses its front and back:
    /// the four faces it cuts, joined round the ring, are taken from a pick on the top (the
    /// faces' box is the box's). A sheet in x = 0 exactly as wide as the box (y -5..5, z -5..5)
    /// cuts the top alone, its sides lying on the front and back without cutting them: `None`.
    #[test]
    fn faces_crossed_from_takes_the_faces_a_seam_runs_across() {
        let bx = box_solid(Vec3::new(-10.0, -5.0, -10.0), Vec3::new(10.0, 5.0, 0.0)).unwrap();
        let top = Vec3::new(0.0, 3.5, 0.0);
        let slab = box_solid(Vec3::new(-15.0, -1.0, -15.0), Vec3::new(15.0, 0.0, 5.0)).unwrap();
        let ring = face_sheet(&slab, nearest_face(&slab, Vec3::new(0.0, 0.0, -5.0)).unwrap()).unwrap();
        let taken = faces_crossed_from(&bx, &ring, top, Vec3::new(0.0, 0.0, 3.0), false, ShortSides::Every).unwrap().expect("four faces").0;
        assert!(taken.is_surface() && taken.face_count() == 4, "{}", taken.face_count());
        let b = taken.outline_bounds();
        let near = |a: Vec3, w: Vec3| a.dist(w) < 1e-9;
        assert!(near(b.min, Vec3::new(-10.0, -5.0, -10.0)) && near(b.max, Vec3::new(10.0, 5.0, 0.0)), "{b:?}");
        let wall = box_solid(Vec3::new(-1.0, -5.0, -5.0), Vec3::new(0.0, 5.0, 5.0)).unwrap();
        let wall = face_sheet(&wall, nearest_face(&wall, Vec3::new(0.0, 0.0, 0.0)).unwrap()).unwrap();
        assert!(faces_crossed_from(&bx, &wall, top, Vec3::new(0.0, 0.0, 4.0), false, ShortSides::Every).unwrap().is_none());
        // Nor with `extend`, which it does not need.
        assert!(faces_crossed_from(&bx, &wall, top, Vec3::new(0.0, 0.0, 4.0), true, ShortSides::Every).unwrap().is_none());
    }

    /// A sheet that stops 3 above the top of a box split in two at y = 0 crosses neither half as
    /// it stands; extended to the top it ends on both, and both are taken (the top's 20 × 10 =
    /// 200), but not the front and back, which its sides (as wide as the box) end on.
    #[test]
    fn faces_crossed_from_extends_a_sheet_that_stops_short() {
        let bx = box_solid(Vec3::new(-10.0, -5.0, -10.0), Vec3::new(10.0, 5.0, 0.0)).unwrap();
        let across = crate::splitface::SplitTool::Plane(Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap());
        let bx = crate::split_faces(&bx, &[nearest_face(&bx, Vec3::ZERO).unwrap()], &across).unwrap();
        let wall = box_solid(Vec3::new(-1.0, -5.0, 3.0), Vec3::new(0.0, 5.0, 8.0)).unwrap();
        let wall = face_sheet(&wall, nearest_face(&wall, Vec3::new(0.0, 0.0, 5.0)).unwrap()).unwrap();
        let pick = Vec3::new(5.0, -3.0, 0.0);
        assert!(faces_crossed_from(&bx, &wall, pick, Vec3::new(0.0, 0.0, 4.0), false, ShortSides::Every).unwrap().is_none());
        let taken =
            faces_crossed_from(&bx, &wall, pick, Vec3::new(0.0, 0.0, 4.0), true, ShortSides::Every).unwrap().expect("both halves of the top").0;
        assert_eq!(taken.face_count(), 2);
        let area = crate::measure(&taken).unwrap().area;
        assert!((area - 200.0).abs() < 1e-9, "{area}");
    }

    /// An arch (radius 5 about z = 1, y −4…4, from (5, 1) over the top through 185°) that stops
    /// short of the top of a box at both its feet, the one at x < 0 nearer (#36215). The top is
    /// split into a front strip (y −4…0) under both feet and a back split at x = 0, a half under
    /// each. Extended, both feet come down, so all three faces (the top's 16 × 8 = 128) are
    /// crossed, picked on the strip or on the half under either foot. Picked on a top split at
    /// x = 0 alone, only the picked half has a cut in it: `None`.
    #[test]
    fn faces_crossed_from_takes_the_faces_under_both_feet_of_an_arch() {
        let bx = box_solid(Vec3::new(-8.0, -4.0, -10.0), Vec3::new(8.0, 4.0, 0.0)).unwrap();
        let split = |b: &Body, at: Vec3, plane: Plane| {
            crate::split_faces(b, &[nearest_face(b, at).unwrap()], &crate::splitface::SplitTool::Plane(plane)).unwrap()
        };
        let across_y = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
        let across_x = Plane::new(Vec3::ZERO, Vec3::Y, Vec3::Z).unwrap();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 1.0), radius: 5.0, start: 0.0, sweep: 185.0_f64.to_radians() }];
        let arch = extrude_sheet(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), &[arc], -4.0, 4.0).unwrap();
        let top = Vec3::new(0.0, -1.0, 6.0);
        let strip = split(&bx, Vec3::ZERO, across_y);
        let three = split(&strip, Vec3::new(1.0, 2.0, 0.0), across_x);
        for pick in [Vec3::new(0.0, -2.0, 0.0), Vec3::new(-2.0, 2.0, 0.0), Vec3::new(2.0, 2.0, 0.0)] {
            let (taken, further) = faces_crossed_from(&three, &arch, pick, top, true, ShortSides::Every).unwrap().expect("the faces under both feet");
            assert!((further.unwrap().at.unwrap() - Vec3::new(5.0, 0.0, 1.0)).len() < 1e-9, "the foot at x > 0");
            assert_eq!(taken.face_count(), 3, "{pick:?}");
            let area = crate::measure(&taken).unwrap().area;
            assert!((area - 128.0).abs() < 1e-9, "{pick:?}: {area}");
        }
        // The nearest side alone (x < 0): the strip and the half behind it under that foot, 64 + 32.
        let (near, further) =
            faces_crossed_from(&three, &arch, Vec3::new(0.0, -2.0, 0.0), top, true, ShortSides::Nearest).unwrap().expect("two faces");
        assert_eq!(further, None);
        assert_eq!(near.face_count(), 2);
        assert!((crate::measure(&near).unwrap().area - 96.0).abs() < 1e-9);
        let halves = split(&bx, Vec3::ZERO, across_x);
        assert!(faces_crossed_from(&halves, &arch, Vec3::new(-2.0, 1.0, 0.0), top, true, ShortSides::Every).unwrap().is_none());
    }

    /// An arch whose nearer end comes down beside the box, and can't be brought down together with
    /// the farther one (#36215): radius 5 about z = 4, y −4…4, from −50° over the top to 150°, over a
    /// box x −20…2 with its top z = 0 split at y = 0. The −50° end comes down at x = 3, the other at
    /// x = −3, and one extension of both would wrap past a full turn. The farther end alone crosses
    /// both halves of the top (22 × 8 = 176), and it is the side told, at (−5 cos 30°, 0, 6.5).
    #[test]
    fn faces_crossed_from_takes_the_faces_under_the_far_end_where_the_near_one_cant_come_down_too() {
        let bx = box_solid(Vec3::new(-20.0, -4.0, -10.0), Vec3::new(2.0, 4.0, 0.0)).unwrap();
        let across = crate::splitface::SplitTool::Plane(Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap());
        let bx = crate::split_faces(&bx, &[nearest_face(&bx, Vec3::ZERO).unwrap()], &across).unwrap();
        let arc = vec![Seg2::Arc { center: Vec2::new(0.0, 4.0), radius: 5.0, start: -50.0_f64.to_radians(), sweep: 200.0_f64.to_radians() }];
        let arch = extrude_sheet(&Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap(), &[arc], -4.0, 4.0).unwrap();
        for y in [-2.0, 2.0] {
            let (pick, top) = (Vec3::new(0.0, y, 0.0), Vec3::new(0.0, -1.0, 9.0));
            let (taken, further) = faces_crossed_from(&bx, &arch, pick, top, true, ShortSides::Every).unwrap().expect("both halves of the top");
            assert_eq!(taken.face_count(), 2, "{y}");
            assert!((crate::measure(&taken).unwrap().area - 176.0).abs() < 1e-9, "{y}");
            assert!((further.unwrap().at.unwrap() - Vec3::new(-2.5 * 3.0_f64.sqrt(), 0.0, 6.5)).len() < 1e-9, "{y}");
        }
    }

    /// The faces of a 10 mm box at `points`, each alone, sewn into one surface body.
    fn sewn_box_faces(b: &Body, points: &[Vec3]) -> Body {
        let faces: Vec<Body> = points.iter().map(|p| face_sheet(b, nearest_face(b, *p).unwrap()).unwrap()).collect();
        stitch(&faces.iter().collect::<Vec<_>>(), 0.0).unwrap()
    }

    /// The seams of two surfaces sewn together are the edges between a face of one and a face of
    /// the other, however many faces each has (#32028): a sheet of the box's top and front (their
    /// shared edge its own crease) sewn to the box's right face meets it along two edges, the
    /// top's and the front's right edges, which meet at the corner and are one seam; the crease is
    /// no seam's. The top sewn to the front and back faces (one sheet of two faces apart) meets
    /// them along two edges that share no vertex: two seams, in edge order. A body no stitch
    /// made (a box) has no history to tell them by.
    #[test]
    fn sewn_seams_are_the_edges_between_the_two_surfaces_in_chains() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (top, front, right, back) = (Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0));
        let l = sewn_box_faces(&b, &[top, front]);
        assert_eq!(l.face_count(), 2);
        let sewn = stitch(&[&l, &sewn_box_faces(&b, &[right])], 0.0).unwrap();
        let seams = sewn_seams(&sewn).unwrap();
        assert_eq!(seams.len(), 1, "{seams:?}");
        let middles: Vec<Vec3> = seams[0].iter().map(|&e| crate::edge_middle(&sewn, e).unwrap().unwrap()).collect();
        assert_eq!(middles.len(), 2, "{middles:?}");
        for want in [Vec3::new(10.0, 5.0, 10.0), Vec3::new(10.0, 0.0, 5.0)] {
            assert!(middles.iter().any(|m| m.dist(want) < 1e-9), "{want:?} in {middles:?}");
        }
        let apart = stitch(&[&sewn_box_faces(&b, &[top]), &sewn_box_faces(&b, &[front, back])], 0.0).unwrap();
        let seams = sewn_seams(&apart).unwrap();
        assert_eq!(seams.len(), 2, "{seams:?}");
        assert!(seams.iter().all(|s| s.len() == 1) && seams[0][0] < seams[1][0], "{seams:?}");
        let err = sewn_seams(&b).unwrap_err().to_string();
        assert!(err.contains("does not say which surface each face was sewn from"), "{err}");
    }

    /// The rectangle from `(x, y)` = 0 out to `len` along the unit direction at `deg` degrees and
    /// from `z0` to `z1` upright: one of several sheets that meet along the z axis.
    fn sheet_on_the_z_axis(deg: f64, len: f64, z0: f64, z1: f64) -> Body {
        let block = box_solid(Vec3::new(0.0, 0.0, z0), Vec3::new(len, 1.0, z1)).unwrap();
        let sheet = face_sheet(&block, nearest_face(&block, Vec3::new(0.5 * len, 0.0, 0.5 * (z0 + z1))).unwrap()).unwrap();
        crate::transform(&sheet, Vec3::ZERO, Vec3::ZERO, Vec3::Z, deg.to_radians()).unwrap()
    }

    fn moved(body: &Body, by: Vec3) -> Body {
        crate::transform(body, by, Vec3::ZERO, Vec3::Z, 0.0).unwrap()
    }

    /// The edges of a stitch's result that lie along one two other faces share (#24356), sheets
    /// 40 x 20 on the z axis at even angles. An edge joins two faces, so of `n` edges on the axis
    /// the first pair makes one edge, and each further pair or odd one an edge beside it:
    /// `ceil(n / 2) - 1` of them, none for two sheets. Each is found with its middle at (0, 0, 10).
    /// The free edges are the sheets' other three each, and the odd one.
    #[test]
    fn edges_beside_a_shared_edge_are_found_for_any_number_of_sheets() {
        for n in 2..=6 {
            let sheets: Vec<Body> = (0..n).map(|i| sheet_on_the_z_axis(360.0 * f64::from(i) / f64::from(n), 40.0, 0.0, 20.0)).collect();
            let sewn = stitch(&sheets.iter().collect::<Vec<_>>(), 0.0).unwrap();
            let n = sheets.len();
            assert_eq!(sewn.open_edge_count().unwrap(), 3 * n + n % 2, "{n} sheets");
            let on = sewn.edges_on_shared_edges(0.0).unwrap();
            assert_eq!(on.len(), n.div_ceil(2) - 1, "{n} sheets: {on:?}");
            for &e in &on {
                let middle = crate::edge_middle(&sewn, e).unwrap().unwrap();
                assert!(middle.dist(Vec3::new(0.0, 0.0, 10.0)) < 1e-9, "{n} sheets: {middle:?}");
            }
            // Each sheet is a body of its own, so the edge is one between them.
            assert_eq!(sewn_beside_shared_edge(&sewn, 0.0).unwrap(), on.first().copied(), "{n} sheets");
        }
    }

    /// A third sheet half as tall as the two sewn (z 0 to 10 against 0 to 20): the stitch divides
    /// their seam where it ends, and it lies along the lower half, middle (0, 0, 5).
    /// A third sheet that only touches the seam's end (z 20 to 30), or stands clear of it, lies
    /// along none.
    #[test]
    fn a_shorter_sheet_lies_along_its_part_of_the_seam_and_one_past_its_end_along_none() {
        let (a, b) = (sheet_on_the_z_axis(0.0, 40.0, 0.0, 20.0), sheet_on_the_z_axis(120.0, 40.0, 0.0, 20.0));
        let short = stitch(&[&a, &b, &sheet_on_the_z_axis(240.0, 40.0, 0.0, 10.0)], 0.0).unwrap();
        let on = short.edges_on_shared_edges(0.0).unwrap();
        assert_eq!(on.len(), 1, "{on:?}");
        let middle = crate::edge_middle(&short, on[0]).unwrap().unwrap();
        assert!(middle.dist(Vec3::new(0.0, 0.0, 5.0)) < 1e-9, "{middle:?}");
        for (z0, z1) in [(20.0, 30.0), (25.0, 30.0)] {
            let above = stitch(&[&a, &b, &sheet_on_the_z_axis(240.0, 40.0, z0, z1)], 0.0).unwrap();
            assert!(above.edges_on_shared_edges(0.0).unwrap().is_empty(), "z {z0} to {z1}");
        }
    }

    /// How near is along: a third sheet 0.05 off the seam (moved along itself, away from the axis)
    /// is beside it for a stitch at 0.1, which pairs edges that far apart, and not for one at 0.01.
    /// The outer edge of a strip 0.05 wide sewn to the first sheet is as near to that seam, but the
    /// strip is one of the seam's own two faces: not a third.
    #[test]
    fn an_edge_is_beside_a_shared_edge_within_the_stitchs_own_distance() {
        let (a, b) = (sheet_on_the_z_axis(0.0, 40.0, 0.0, 20.0), sheet_on_the_z_axis(120.0, 40.0, 0.0, 20.0));
        let ab = stitch(&[&a, &b], 0.0).unwrap();
        let off = moved(&sheet_on_the_z_axis(270.0, 40.0, 0.0, 20.0), Vec3::new(0.0, -0.05, 0.0));
        let sewn = stitch_at_requested_tolerance(&[&ab, &off], 0.01).unwrap();
        assert_eq!(sewn.edges_on_shared_edges(0.1).unwrap().len(), 1);
        assert!(sewn.edges_on_shared_edges(0.01).unwrap().is_empty());
        let strip = stitch(&[&a, &sheet_on_the_z_axis(180.0, 0.05, 0.0, 20.0)], 0.0).unwrap();
        assert_eq!(strip.face_count(), 2);
        assert!(strip.edges_on_shared_edges(0.1).unwrap().is_empty());
    }

    /// The distance is that of the bodies sewn, not of what they make together. Three sheets of
    /// 40 x 20 stitch at 1e-6 + 1e-6 sqrt(40^2 + 20^2) = 4.6e-5, so the third, 0.05 off the seam of
    /// the first two, is not beside it; nor is it with a fourth sheet 1e5 away, though the working
    /// tolerance of the four together is then over 0.1, which would take it for one.
    #[test]
    fn a_sheet_far_away_does_not_widen_what_counts_as_beside_a_seam() {
        let at = |deg| sheet_on_the_z_axis(deg, 40.0, 0.0, 20.0);
        let off = moved(&at(270.0), Vec3::new(0.0, -0.05, 0.0));
        let far = moved(&at(0.0), Vec3::new(1e5, 0.0, 0.0));
        let sheets = [&at(0.0), &at(120.0), &off, &far];
        let distance = stitch_distance(&sheets, 0.0);
        assert!((distance - (1e-6 + 1e-6 * 2000.0_f64.sqrt())).abs() < 1e-9, "{distance}");
        assert_eq!(stitch_distance(&sheets, 0.25), 0.25);
        let sewn = stitch(&sheets, 0.0).unwrap();
        assert_eq!(sewn.edges_on_shared_edges(0.0).unwrap().len(), 1);
        assert!(sewn.edges_on_shared_edges(distance).unwrap().is_empty());
        assert!(sewn_beside_shared_edge(&sewn, 0.0).unwrap().is_some());
        assert_eq!(sewn_beside_shared_edge(&sewn, distance).unwrap(), None);
    }

    /// Whether the edge beside a shared one is between two of the bodies sewn: a sheet that meets a
    /// body's seam is; a body of three such sheets has one of its own, which a fourth sheet clear
    /// of the axis (7 off it) has no part in.
    #[test]
    fn an_edge_beside_a_seam_is_told_from_one_a_body_came_with() {
        let at = |deg| sheet_on_the_z_axis(deg, 40.0, 0.0, 20.0);
        let ab = stitch(&[&at(0.0), &at(90.0)], 0.0).unwrap();
        let sewn = stitch(&[&ab, &at(225.0)], 0.0).unwrap();
        assert!(sewn_seams(&sewn).unwrap().is_empty());
        assert_eq!(sewn_beside_shared_edge(&sewn, 0.0).unwrap(), Some(sewn.edges_on_shared_edges(0.0).unwrap()[0]));
        let abc = stitch(&[&at(0.0), &at(90.0), &at(225.0)], 0.0).unwrap();
        let clear = moved(&at(315.0), Vec3::new(5.0, -5.0, 0.0));
        let apart = stitch(&[&abc, &clear], 0.0).unwrap();
        assert_eq!(apart.edges_on_shared_edges(0.0).unwrap().len(), 1);
        assert_eq!(sewn_beside_shared_edge(&apart, 0.0).unwrap(), None);
    }

    /// Sheets that meet along a whole circle of radius 50 at z 50: two tube walls, z 0 to 50 and 50
    /// to 100, share it, a disc inside is the third, and a plate around it, 120 square with that
    /// hole, makes a second pair with the disc. One edge is beside the first pair's either way, on
    /// the circle. The free edges are the walls' far circles and the disc's, or the plate's four.
    #[test]
    fn sheets_that_meet_along_a_circle_are_found_beside_it() {
        let tube = |z: f64| crate::cylinder(Vec3::new(0.0, 0.0, z), Vec3::Z, 50.0, 50.0).unwrap();
        let sheet = |body: &Body, at: Vec3| face_sheet(body, nearest_face(body, at).unwrap()).unwrap();
        let (low, high) = (tube(0.0), tube(50.0));
        let slab = box_solid(Vec3::new(-60.0, -60.0, 50.0), Vec3::new(60.0, 60.0, 60.0)).unwrap();
        let holed = crate::boolean(&slab, &high, crate::BoolOp::Cut).unwrap().unwrap();
        let sheets = [
            sheet(&low, Vec3::new(0.0, 50.0, 25.0)),
            sheet(&high, Vec3::new(0.0, 50.0, 75.0)),
            sheet(&low, Vec3::new(0.0, 0.0, 50.0)),
            sheet(&holed, Vec3::new(55.0, 55.0, 50.0)),
        ];
        for (n, open, beside) in [(2, 2, 0), (3, 3, 1), (4, 6, 1)] {
            let sewn = stitch(&sheets.iter().take(n).collect::<Vec<_>>(), 0.0).unwrap();
            assert_eq!(sewn.open_edge_count().unwrap(), open, "{n} sheets");
            let on = sewn.edges_on_shared_edges(0.0).unwrap();
            assert_eq!(on.len(), beside, "{n} sheets: {on:?}");
            for &e in &on {
                let m = crate::edge_middle(&sewn, e).unwrap().unwrap();
                assert!(((m.x * m.x + m.y * m.y).sqrt() - 50.0).abs() < 1e-6 && (m.z - 50.0).abs() < 1e-6, "{n} sheets: {m:?}");
            }
            assert_eq!(sewn_beside_shared_edge(&sewn, 0.0).unwrap(), on.first().copied(), "{n} sheets");
        }
    }

    /// Two faces and no more: a cube's faces sewn closed, and a tube's wall with its own seam and
    /// two caps, have no edge beside a shared one.
    #[test]
    fn a_closed_body_has_no_edge_beside_a_shared_one() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let sewn = stitch(&(0..6).map(|f| face_sheet(&b, f).unwrap()).collect::<Vec<_>>().iter().collect::<Vec<_>>(), 0.0).unwrap();
        assert!(!sewn.is_surface());
        assert!(sewn.edges_on_shared_edges(0.0).unwrap().is_empty());
        let round = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        assert!(round.edges_on_shared_edges(0.0).unwrap().is_empty());
    }

    /// A two-sided chamfer between one face of each surface keeps the result it had before
    /// #32028, whatever the stitch kept: the one-reference check asks nothing of a body of two
    /// faces, so a sewn body without the stitch's history (which the stitch keeps only when it
    /// can) still builds. The box's top and right faces sewn, history dropped, chamfered 2 along
    /// one and 1 along the other: 200 less a 2 and a 1 mm strip of 10, and a bevel sqrt 5 wide,
    /// 170 + 10 sqrt 5 whichever face is first (as 0.64.0's Surface Chamfer of two crossing
    /// sheets gives, 340 + 20 sqrt 5 for 20 mm, with `flip` too). A seam across several faces
    /// without that history is refused: which surface is which can't be told.
    #[test]
    fn a_two_sided_chamfer_between_one_face_each_needs_no_stitch_history() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (top, front, right) = (Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0));
        let bare = stitch(&[&sewn_box_faces(&b, &[top]), &sewn_box_faces(&b, &[right])], 0.0).unwrap().without_history();
        assert!(bare.history().is_none());
        let seam = vec![vec![Vec3::new(10.0, 5.0, 10.0)]];
        let want = 170.0 + 10.0 * 5f64.sqrt();
        for flip in [false, true] {
            assert_eq!(crate::sewn_seam_changing_chamfer_side(&bare, &seam, flip).unwrap(), None, "flip {flip}");
            let bevelled = crate::chamfer_sides(&bare, &seam[0], 2.0, crate::ChamferSide::Distance(1.0), flip).unwrap();
            let got = crate::measure(&bevelled).unwrap().area;
            assert!((got - want).abs() < 1e-6 * want, "flip {flip}: {got} vs {want}");
        }
        let l = stitch(&[&sewn_box_faces(&b, &[top, front]), &sewn_box_faces(&b, &[right])], 0.0).unwrap().without_history();
        let seam = vec![vec![Vec3::new(10.0, 5.0, 10.0), Vec3::new(10.0, 0.0, 5.0)]];
        let err = crate::sewn_seam_changing_chamfer_side(&l, &seam, false).unwrap_err().to_string();
        assert!(err.contains("could not be told along a seam across several faces"), "{err}");
    }

    /// The one-reference check follows the chamfer's own direction (#38421): the box's top and
    /// front, one surface, sewn to its right face along the two edges through (10, 5, 10) and
    /// (10, 0, 5). Along +X the right face leans most at both; along (1, 1, 2) the top does at one
    /// edge (2 to 1) and the right face at the other (1 to the front's -1), so the reference would
    /// change along the seam, and along (1, -2, 2) the first surface leans most at both.
    #[test]
    fn a_seams_one_reference_is_asked_along_the_chamfers_own_direction() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (top, front, right) = (Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0));
        let sewn = stitch(&[&sewn_box_faces(&b, &[top, front]), &sewn_box_faces(&b, &[right])], 0.0).unwrap();
        let seam = vec![vec![Vec3::new(10.0, 5.0, 10.0), Vec3::new(10.0, 0.0, 5.0)]];
        for (along, want) in [(Vec3::new(1.0, 0.0, 0.0), None), (Vec3::new(1.0, 1.0, 2.0), Some(0)), (Vec3::new(1.0, -2.0, 2.0), None)] {
            for flip in [false, true] {
                let first = solidcraft_kernel_api::FirstFace { along: Some(along), flip, sewn_from: None };
                assert_eq!(crate::sewn_seam_changing_chamfer_side(&sewn, &seam, first).unwrap(), want, "{first:?}");
            }
        }
    }

    /// A chamfer's first distance along the surface it names (#32436): the box's top and front, one
    /// surface, sewn to its right face, 2 and 1. Along the first surface the top and the front end 2
    /// short of the right edge, their crease at (8, 0, 10), and the right face, square at the corner,
    /// 1 in from its two edges at (10, 1, 9); along the second (9, 0, 10) and (10, 2, 8). `flip`
    /// gives the other, and a direction beside it changes nothing: along (1, 1, 2) the seam would
    /// change sides. Without the stitch's history it is refused, not chosen by up.
    #[test]
    fn a_chamfers_first_distance_is_along_the_surface_it_names() {
        use solidcraft_kernel_api::FirstFace;
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (top, front, right) = (Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0));
        let sewn = stitch(&[&sewn_box_faces(&b, &[top, front]), &sewn_box_faces(&b, &[right])], 0.0).unwrap();
        let seam = [Vec3::new(10.0, 5.0, 10.0), Vec3::new(10.0, 0.0, 5.0)];
        let two = crate::ChamferSide::Distance(1.0);
        for along in [None, Some(Vec3::new(1.0, 0.0, 0.0)), Some(Vec3::new(1.0, 1.0, 2.0)), Some(Vec3::new(1.0, -2.0, 2.0))] {
            for (surface, flip) in [(0, false), (0, true), (1, false), (1, true)] {
                let first = FirstFace { along, flip, sewn_from: Some(surface) };
                let made = crate::chamfer_sides_carrying_face(&sewn, &seam, 2.0, two, first).unwrap_or_else(|e| panic!("{first:?}: {e}"));
                let want = if (surface == 0) != flip {
                    [Vec3::new(8.0, 0.0, 10.0), Vec3::new(10.0, 1.0, 9.0)]
                } else {
                    [Vec3::new(9.0, 0.0, 10.0), Vec3::new(10.0, 2.0, 8.0)]
                };
                for p in want {
                    let there = made.record().vertices.iter().any(|v| Vec3::new(v.point[0], v.point[1], v.point[2]).dist(p) < 1e-6);
                    assert!(there, "{first:?}: no corner at {p:?}");
                }
            }
        }
        let first = FirstFace { sewn_from: Some(0), ..FirstFace::default() };
        let err = crate::chamfer_sides_carrying_face(&sewn.without_history(), &seam, 2.0, two, first).unwrap_err().to_string();
        assert!(err.contains("which surface the chamfer's first distance is along"), "{err}");
    }

    /// The parts of a body rounded between two surfaces of any number of faces (#32028): the box's
    /// top and front (one surface) and its right face (the other), rounded along both seam edges.
    /// The rounds meet at the corner in a mitre, carrying the unrounded crease between the top
    /// and the front on: one group of two rounds. The surface at a point on the top is the top
    /// and the front together, cut back; the picks must be on the two surfaces.
    #[test]
    fn rounded_parts_take_a_surface_of_several_faces_whole() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let (top, front, right) = (Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0));
        let sewn = stitch(&[&sewn_box_faces(&b, &[top, front]), &sewn_box_faces(&b, &[right])], 0.0).unwrap();
        let picks: Vec<Vec3> = sewn_seams(&sewn).unwrap().concat().into_iter().map(|e| crate::edge_middle(&sewn, e).unwrap().unwrap()).collect();
        let (rounded, _) = crate::fillet_removing(&sewn, &picks, 1.0, crate::FilletTurn::Mitre).unwrap();
        assert_eq!(rounded.shell_count(), 1);
        let (a, rounds) = rounded_parts(&rounded, Vec3::new(3.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 3.0)).unwrap();
        assert_eq!(a.face_count(), 2, "the top and the front, each cut back");
        assert_eq!(rounds.len(), 1, "the two rounds meet in a mitre: one group");
        assert_eq!(rounds[0].face_count(), 2);
        // Top 10 x 9 and front 9 x 10, each less the strip the other's round takes up to the
        // mitre: the top keeps x < 9; the front keeps x < 9 too (the mitre runs from the corner).
        let area = |x: &Body| crate::measure(x).unwrap().area;
        assert!((area(&a) - 2.0 * 9.0 * 10.0).abs() < 1e-6, "{}", area(&a));
        check_round_picks(&rounded, Vec3::new(3.0, 5.0, 10.0), Vec3::new(10.0, 5.0, 3.0)).unwrap();
        // Both points on the one surface (the top and the front): refused, the same piece.
        let err = rounded_parts(&rounded, Vec3::new(3.0, 5.0, 10.0), Vec3::new(3.0, 0.0, 3.0)).unwrap_err().to_string();
        assert!(err.contains("joined other than through the rounds"), "{err}");
        // A point on a round: refused.
        let err = check_round_picks(&rounded, Vec3::new(9.8, 5.0, 9.8), Vec3::new(10.0, 5.0, 3.0)).unwrap_err().to_string();
        assert!(err.contains("farther from the seam"), "{err}");
    }

    /// The top, the front and the right face of a box, and a square apart from them, sewn with a
    /// rank each (#39192): the faces come in the order of the ranks, except that the three faces
    /// that meet stay together. The history says which body each face and edge came from, and
    /// each edge's faces, as the renumbered body has them.
    #[test]
    fn stitch_ranked_numbers_the_faces_by_their_bodies_ranks() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut bodies: Vec<Body> = [Vec3::new(5.0, 5.0, 10.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0)]
            .map(|at| sewn_box_faces(&b, &[at]).without_history())
            .into();
        let far = box_solid(Vec3::new(50.0, 0.0, 0.0), Vec3::new(60.0, 10.0, 10.0)).unwrap();
        bodies.push(sewn_box_faces(&far, &[Vec3::new(55.0, 5.0, 10.0)]).without_history());
        let refs: Vec<&Body> = bodies.iter().collect();
        for (rank, want) in [([0, 1, 2, 3], [0, 1, 2, 3]), ([3, 2, 1, 0], [3, 2, 1, 0]), ([2, 0, 3, 1], [1, 0, 2, 3]), ([1, 3, 2, 0], [3, 0, 2, 1])] {
            let sewn = stitch_ranked(&refs, 0.0, &rank).unwrap();
            crate::history::BodyHistory::check(sewn.history().unwrap(), &sewn, &refs).unwrap();
            for (f, k) in want.into_iter().enumerate() {
                assert_eq!(sewn.history().unwrap().faces[f].origins, [FaceOrigin::Face { operand: k, face: 0 }], "{rank:?}: face {f}");
                let (_, at) = sewn.face_centroid(f).unwrap().unwrap();
                let (_, was) = bodies[k].face_centroid(0).unwrap().unwrap();
                assert!(at.dist(was) < 1e-9, "{rank:?}: face {f} at {at:?}, body {k} at {was:?}");
            }
            assert_eq!((sewn.face_count(), sewn.edge_count()), (4, 9 + 4), "three seams, six edges round them, the square's four");
        }
    }

    #[test]
    fn stitch_six_faces_into_a_box_and_patch_a_hole() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pts = [
            Vec3::new(5.0, 10.0, 0.0),
            Vec3::new(5.0, 10.0, 30.0),
            Vec3::new(0.0, 10.0, 15.0),
            Vec3::new(10.0, 10.0, 15.0),
            Vec3::new(5.0, 0.0, 15.0),
            Vec3::new(5.0, 20.0, 15.0),
        ];
        let parts: Vec<Body> = pts.iter().map(|p| copy_faces(&b, &[*p]).unwrap()).collect();
        let refs: Vec<&Body> = parts.iter().collect();
        let s = stitch(&refs, 0.0).unwrap();
        assert!(!s.is_surface());
        assert!(rel(measure(&s).unwrap().volume, 6000.0) < 1e-9);
        // Five faces leave an open box; patching the top's edges closes it again.
        let open = stitch(&[refs[0], refs[2], refs[3], refs[4], refs[5]], 0.0).unwrap();
        assert!(open.is_surface());
        let lid =
            patch_edges(&open, &[Vec3::new(5.0, 0.0, 30.0), Vec3::new(10.0, 10.0, 30.0), Vec3::new(5.0, 20.0, 30.0), Vec3::new(0.0, 10.0, 30.0)])
                .unwrap();
        let closed = stitch(&[&open, &lid], 0.0).unwrap();
        assert!(!closed.is_surface());
        assert!(rel(measure(&closed).unwrap().volume, 6000.0) < 1e-9);
    }

    #[test]
    fn extend_a_planar_surface() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        let e = extend(&s, &[Vec3::new(10.0, 5.0, 0.0)], 5.0).unwrap();
        assert!(rel(measure(&e).unwrap().area, 150.0) < 1e-9);
        let e = extend(&s, &[Vec3::new(10.0, 5.0, 0.0), Vec3::new(5.0, 10.0, 0.0)], 5.0).unwrap();
        assert!(rel(measure(&e).unwrap().area, 225.0) < 1e-9);
        assert!(extend(&s, &[Vec3::new(10.0, 5.0, 0.0)], -1.0).is_err());
    }

    #[test]
    fn trim_keeps_one_side() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        let pl = Plane::new(Vec3::new(3.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap();
        let t = trim(&s, &crate::SplitTool::Plane(pl), Vec3::new(1.0, 5.0, 0.0)).unwrap();
        assert!(rel(measure(&t).unwrap().area, 30.0) < 1e-9);
        let t = trim(&s, &crate::SplitTool::Plane(pl), Vec3::new(8.0, 5.0, 0.0)).unwrap();
        assert!(rel(measure(&t).unwrap().area, 70.0) < 1e-9);
    }

    /// A tool that misses the whole surface is `None` from the trim that asks, for callers that
    /// go on with the surface as it is (Surface Extend's up-to cuts read the refusal's words
    /// before, #32938), and the same refusal in the same words from the trim that does not; a
    /// tool that cuts is the same trim from both.
    #[test]
    fn a_trim_tells_a_tool_that_misses_without_its_words() {
        let r = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![],
        };
        let s = patch_region(&Plane::XY, &r).unwrap();
        let keep = [Vec3::new(1.0, 5.0, 0.0)];
        let beside = crate::SplitTool::Plane(Plane::new(Vec3::new(30.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        assert!(crate::surface_trim::trim_keep_if_crossed(&s, &beside, crate::TrimKeep::Regions(&keep)).unwrap().is_none());
        assert_eq!(
            crate::trim_keep(&s, &beside, crate::TrimKeep::Regions(&keep)).unwrap_err(),
            KernelError::Invalid("the tool does not cross the selected faces".into())
        );
        let across = crate::SplitTool::Plane(Plane::new(Vec3::new(3.0, 0.0, 0.0), Vec3::Y, Vec3::Z).unwrap());
        let asked = crate::surface_trim::trim_keep_if_crossed(&s, &across, crate::TrimKeep::Regions(&keep)).unwrap().unwrap();
        let plain = crate::trim_keep(&s, &across, crate::TrimKeep::Regions(&keep)).unwrap();
        assert!(rel(measure(&asked).unwrap().area, 30.0) < 1e-9);
        assert!(rel(measure(&plain).unwrap().area, 30.0) < 1e-9);
    }

    #[test]
    fn remap_history_for_gap_repair_preserves_stitched_face_and_edge_history() {
        let b = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let pts = [
            Vec3::new(5.0, 10.0, 0.0),
            Vec3::new(5.0, 10.0, 30.0),
            Vec3::new(0.0, 10.0, 15.0),
            Vec3::new(10.0, 10.0, 15.0),
            Vec3::new(5.0, 0.0, 15.0),
            Vec3::new(5.0, 20.0, 15.0),
        ];
        let parts: Vec<Body> = pts.iter().map(|p| copy_faces(&b, &[*p]).unwrap()).collect();
        let open = stitch(&[&parts[0], &parts[2], &parts[3], &parts[4], &parts[5]], 0.0).unwrap();
        let lid = crate::transform(&parts[1], Vec3::new(0.0, 0.0, 0.03), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let (sewn, _) = stitch_no_worse(&[&open, &lid], 0.04, 0.2, &[5, 6, 59, 82]).unwrap();
        let sewn_h = sewn.history().expect("stitch history").clone();
        let mut r = sewn.record().clone();
        let mut moved = false;
        for e in &mut r.edges {
            if let b::Curve::Line { start, end } = &mut e.curve
                && start[2].abs() < 1e-6
                && end[2].abs() < 1e-6
            {
                start[2] += 3.0e-4;
                end[2] += 3.0e-4;
                moved = true;
                break;
            }
        }
        assert!(moved);
        let bad = Body::from_record(r).unwrap();
        match crate::tolerance_heal::repair_bad_gaps_exempt(&bad, 0.2, None, &[5, 6, 59, 82]).unwrap() {
            crate::tolerance_heal::GapRepairOutcome::Healed(repaired, _, face_source) => {
                let remapped = imp::remap_history_for_gap_repair(sewn_h, bad.record(), repaired.record(), &face_source);
                let checked = repaired.with_checked_history(remapped, &record::counts(&[&open, &lid]));
                let h = checked.history().expect("remapped history passes check");
                assert_eq!(h.faces.len(), checked.face_count());
                assert_eq!(h.edges.len(), checked.edge_count());
                assert!(h.faces.iter().all(|f| !f.origins.is_empty()));
            }
            crate::tolerance_heal::GapRepairOutcome::Unchanged { refused } => panic!("expected Healed, got Unchanged({refused:?})"),
        }

        // Two of its faces built fast: the repair keeps the mark on the same two (#38550).
        let marked = bad.with_unchecked_faces(vec![0, 3]);
        match crate::tolerance_heal::repair_bad_gaps_exempt(&marked, 0.2, None, &[5, 6, 59, 82]).unwrap() {
            crate::tolerance_heal::GapRepairOutcome::Healed(repaired, _, face_source) => {
                let sources: Vec<usize> = repaired.unchecked_faces().iter().map(|&f| face_source[f]).collect();
                assert_eq!(sources.len(), 2, "{sources:?}");
                assert!(sources.contains(&0) && sources.contains(&3), "{sources:?}");
            }
            crate::tolerance_heal::GapRepairOutcome::Unchanged { refused } => panic!("expected Healed, got Unchanged({refused:?})"),
        }
    }

    /// #38869, review: where a tube's seam meets its rim, (5, 0, 10), the tube's own rim is taken, not an
    /// open edge of another sheet that ends there too, whichever comes first.
    #[test]
    fn a_seams_end_takes_the_rim_of_its_own_face() {
        let circle = vec![Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 5.0, start: 0.0, sweep: std::f64::consts::TAU }];
        let tube = extrude_sheet(&Plane::XY, &[circle], 0.0, 10.0).unwrap();
        let (at, on) = (Vec3::new(5.0, 0.0, 10.0), 1e-8);
        let mut record = tube.record().clone();
        let seam = record.edges.iter().position(|e| e.uses.len() == 2).unwrap();
        let rim = rim_at_seam_end(&record, on, at, seam).unwrap();
        let mut other = record.edges[rim].clone();
        other.uses[0].face += 1;
        record.edges.insert(0, other);
        assert_eq!(rim_at_seam_end(&record, on, at, seam + 1), Some(rim + 1));
        // without a rim of its own there, the pick stays on the seam
        record.edges.remove(rim + 1);
        let seam = record.edges.iter().position(|e| e.uses.len() == 2).unwrap();
        assert_eq!(rim_at_seam_end(&record, on, at, seam), None);
    }

    /// Without the stitch's history no seam can be traced to the moved faces it joins, so none is
    /// told sound (#33587). A line (−20, 0)–(0, 0) and an arc tangent to it at (0, 0) (centre
    /// (0, −10), radius 10), 10 high, moved by 2: the shared edge turns by 0, under the
    /// 2·asin(0.01 / 4) the stitch's tolerance allows at that distance, and the history traces the
    /// one seam to moved faces 0 and 1, so the stitch is faithful with that seam. The same stitch
    /// read without its history is not, and its groups are the single faces.
    #[test]
    fn a_stitch_without_its_history_keeps_no_seam() {
        let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y };
        let segs = vec![
            Seg2::Line { a: Vec2::new(-20.0, 0.0), b: Vec2::new(0.0, 0.0) },
            Seg2::Arc { center: Vec2::new(0.0, -10.0), radius: 10.0, start: std::f64::consts::FRAC_PI_2, sweep: -std::f64::consts::FRAC_PI_2 },
        ];
        let body = extrude_sheet(&plane, &[segs], 0.0, 10.0).unwrap();
        let (picked, d) = ([0, 1], 2.0);
        let moved = picked.iter().map(|f| imp::offset_face(&body, *f, d)).collect::<Result<Vec<_>>>().unwrap();
        let (parts, offsets) = Parts::joined(&moved.iter().map(|(record, _)| record).collect::<Vec<_>>()).unwrap();
        let c = parts.canonical().unwrap();
        let tol = 0.01f64.max(c.brep.tolerance);
        let (sewn, h) = imp::stitched_offsets(&c, tol).unwrap();
        assert!(h.is_some());
        let with = Sewing::of(&body, &picked, d, tol, &c, &offsets, sewn.record(), h.as_ref());
        assert!(with.faithful);
        assert_eq!(with.joined, vec![[0, 1]]);
        let without = Sewing::of(&body, &picked, d, tol, &c, &offsets, sewn.record(), None);
        assert!(!without.faithful);
        assert_eq!(without.groups(2), vec![vec![0], vec![1]]);
    }
}

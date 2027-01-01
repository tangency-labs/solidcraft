//! CADIR, cadmpeg's neutral CAD model, read into B-rep records ([`solidcore_record::brep`]),
//! schema 4. Each region of a body is one record: its shells' faces on their surfaces, bounded
//! by loops of edges on their curves between vertices, added to an [`Assembly`] and finished as
//! the STEP reader finishes its solids (pcurves, seams, tolerances, the canonical order), so a
//! file read through cadmpeg and the same file written as STEP become the same record.
//!
//! Conventions: CADIR's topology is STEP's. A face's sense compares its normal with its
//! surface's, a coedge's sense compares its traversal with its edge's curve, an edge runs from
//! its start vertex to its end along its curve, and a loop's coedges are in traversal order, an
//! outer loop counter-clockwise about the face's normal. The geometry is in millimetres and
//! radians ([`geometry`] maps each carrier).
//!
//! An edge whose curve is degenerate, or that has none, collapses to its vertex (a cone's apex,
//! a sphere's pole): its uses are left out of their loops, and a loop of nothing else is that
//! vertex; two vertices such an edge joins at one point are one. A face with no loops is all of
//! its closed surface, which is read for a sphere. What cannot be read refuses its body's region, with the reason, and the others are
//! still read ([`Bodies::failures`]).
//!
//! Input is hostile: every id is looked up (a missing one refuses its region), and the faces of
//! one model and the edges of one loop are capped. Before a region is read, its shells, each
//! shell's faces and each face's loops are counted against their caps (the STEP reader's), and
//! a face or loop used twice in it is refused, so the work of reading a region grows with the
//! model's size, never with how often it names one face or loop.
//!
//! The other way, [`write_body`] writes a record into a CADIR model as one body, by the same
//! conventions, so that reading it back gives the record written, as much of it as the reader
//! takes: one record per region (a record of a solid and a sheet comes back as two, and one of
//! sheets apart from each other as one each), without its shells' wire edges, and with the
//! pcurves that have no closed form only when a [`Trims`] is given (but on a face that winds
//! round its axis more than a turn, whose pcurves the reader follows along each edge itself, with
//! or without one); an edge or face written as its NURBS form comes back as that form. Two
//! things written do not come back as they were:
//! - A procedural surface (a blend, a ball patch, a placed revolution) is written as its NURBS
//!   net, with no definition, and comes back as a spline face: not as its definition, nor with
//!   its certificate as such (the bound contributes to the face tolerance, floored at the
//!   body's tolerance; the reader uses the largest face tolerance of its region).
//!   Writing and reading a record does not keep procedural geometry.
//! - The pcurves written are not read: the reader makes each use's pcurve again, in closed form
//!   where it has one, else by the [`Trims`] given (on a face that winds round its axis more than
//!   a turn, from the edge itself). A pcurve made so is the kernel's, on its own parameter and
//!   knots, not the one written, so `Trims` does not keep a record's own (u, v) curves.

mod geometry;
mod poles;
mod write;

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{FaceId, ShellId};
use cadmpeg_ir::topology::{
    BodyKind, Coedge, Edge, Face, FaceBoundary, Loop, LoopBoundary, Sense, Shell,
};
use solidcore_ops::pcurve::Trims;
pub use solidcore_step::assembly::Solid;
use solidcore_step::assembly::{
    Assembly, Bound, Kind, hyperbola_curve, parabola_curve, periodic_edge,
};
use solidcore_step::topology::{
    MAX_BOUNDS, MAX_FACES, MAX_FILE_FACES, MAX_FIT_TOLERANCE, MAX_LOOP, MIN_TOLERANCE, named_face,
};

/// Most reads of a refused region without the faces its refusals name, as the STEP reader
/// makes of a refused solid.
const MAX_LEFT_OUT_ROUNDS: usize = 8;

/// Most faces one refusal names. Any others are named by the next read.
const MAX_NAMED_FACES: usize = 64;

use geometry::R;
pub use geometry::restate_stretched_ellipses;
pub use poles::seat_vertices_on_poles;
pub use write::WriteError;
pub use write::Written;
pub use write::write_body;

/// One body region read into a record.
#[derive(Clone, Debug)]
pub struct Read {
    /// The body's id in the model.
    pub body: String,
    /// Which of the body's regions this is, in its order.
    pub region: usize,
    /// The record; each of its faces' origin is that face's index in the model's faces.
    pub solid: Solid,
    /// Where the body's placement puts the record (column-major 4 × 4, millimetres), when it
    /// moves it. Only a rigid placement is taken: a body placed otherwise is refused.
    pub placement: Option<[[f64; 4]; 4]>,
    /// Why the region was refused whole, where it came in as an open surface of the faces that
    /// read, without the faces the refusal names; `None` where it read as given. A reader with
    /// another form of the body (a file's own mesh of it) may take that instead.
    pub opened: Option<String>,
}

/// A body region that could not be read, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    /// The body's id in the model.
    pub body: String,
    /// Which of the body's regions this is, in its order (from 0).
    pub region: usize,
    /// Why the region was not read.
    pub message: String,
}

/// Every body region of a model: those read and those refused.
#[derive(Clone, Debug, Default)]
pub struct Bodies {
    /// The regions read into records, in the model's order.
    pub read: Vec<Read>,
    /// The regions that could not be read, with why.
    pub failures: Vec<Failure>,
}

/// The model's tolerance for its records: CADIR's linear tolerance, within the range the STEP
/// reader takes a file's.
pub fn tolerance(ir: &CadIr) -> f64 {
    ir.tolerances
        .linear
        .get()
        .clamp(MIN_TOLERANCE, MAX_FIT_TOLERANCE)
}

/// Every region of every solid or sheet body of `ir`, read into a record. `trims` makes the
/// pcurves that have no closed form; without it a face with such a use refuses its region. A
/// wire body has no faces and is not read.
pub fn read_bodies(ir: &CadIr, trims: Option<&dyn Trims>) -> Bodies {
    let model = Model::of(ir);
    let mut out = Bodies::default();
    let mut budget = MAX_FILE_FACES;
    for body in &ir.geometry.bodies {
        let id = body.id.as_str().to_string();
        let kind = match body.kind {
            BodyKind::Solid => Some(Kind::Solid),
            BodyKind::Sheet => Some(Kind::Model),
            // A region of closed shells alone is a solid's, its outer shell first and then its
            // voids'; one with an open shell is a sheet's.
            BodyKind::General => Some(Kind::General),
            BodyKind::Wire => None,
        };
        let Some(kind) = kind else { continue };
        // A body placed by anything but a rotation and a move is left out with the reason: its
        // geometry would come in at the wrong place or size otherwise.
        let placement = match body
            .transform
            .map(|t| geometry::Similarity::of(geometry::Rows3::rows3(&t)))
        {
            None => None,
            Some(Ok(s)) if s.is_rigid() => s.column_major(),
            refused => {
                let why = match refused {
                    Some(Err(m)) => m,
                    _ => "not supported yet: a placement that scales".to_string(),
                };
                for k in 0..model.regions_of(body.id.as_str()).len() {
                    out.failures.push(Failure {
                        body: id.clone(),
                        region: k,
                        message: format!("its placement: {why}"),
                    });
                }
                continue;
            }
        };
        for (k, region) in model.regions_of(body.id.as_str()).iter().enumerate() {
            // A region its counts refuse (too many shells, faces or loops, or a face or loop used
            // twice) is refused whole, before anything walks it: the open-surface fallback walks
            // it face by face, which is the work the counts bound.
            if let Err(message) = model.shells_of(region).and_then(|s| model.preflight(s)) {
                out.failures.push(Failure {
                    body: id.clone(),
                    region: k,
                    message,
                });
                continue;
            }
            let name = body.name.clone().unwrap_or_default();
            let none = HashSet::new();
            let read = model
                .region(
                    region,
                    kind,
                    name.clone(),
                    model.region_tolerance(region, tolerance(ir)),
                    trims,
                    &none,
                    &mut budget,
                )
                .map(|solid| (solid, None))
                .or_else(|message| {
                    model
                        .without_named_faces(
                            region,
                            kind,
                            name,
                            model.region_tolerance(region, tolerance(ir)),
                            trims,
                            message.clone(),
                            &mut budget,
                        )
                        .map(|solid| (solid, Some(message)))
                });
            match read {
                Ok((solid, opened)) => {
                    out.read.push(Read {
                        body: id.clone(),
                        region: k,
                        solid,
                        placement,
                        opened,
                    });
                }
                Err(message) => out.failures.push(Failure {
                    body: id.clone(),
                    region: k,
                    message,
                }),
            }
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    /// How many times a shell's loops were walked to collect its edges ([`Model::edges_of`]), so
    /// a test can see that a region is not walked.
    static LOOP_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The model's arenas by id.
struct Model<'a> {
    regions: HashMap<&'a str, &'a cadmpeg_ir::topology::Region>,
    /// Each body's regions, in the model's order (CADIR states a region's body, not a body's
    /// regions).
    body_regions: HashMap<&'a str, Vec<&'a str>>,
    /// Each region's shells, its outer one first, where the model states every shell, face and
    /// loop of it; `None` where it does not (such a region is refused).
    region_shells: HashMap<&'a str, Option<Vec<ShellId>>>,
    shells: HashMap<&'a str, &'a Shell>,
    /// Each shell's faces, in the model's order (CADIR states a face's shell, not a shell's
    /// faces).
    shell_faces: HashMap<&'a str, Vec<&'a FaceId>>,
    faces: HashMap<&'a str, (usize, &'a Face)>,
    loops: HashMap<&'a str, &'a Loop>,
    coedges: HashMap<&'a str, &'a Coedge>,
    edges: HashMap<&'a str, &'a Edge>,
    vertices: HashMap<&'a str, &'a cadmpeg_ir::topology::Vertex>,
    points: HashMap<&'a str, &'a cadmpeg_ir::topology::Point>,
    surfaces: HashMap<&'a str, &'a cadmpeg_ir::geometry::Surface>,
    procedural_surfaces: HashMap<&'a str, &'a cadmpeg_ir::geometry::ProceduralSurface>,
    procedural_curves: HashMap<&'a str, &'a cadmpeg_ir::geometry::ProceduralCurve>,
    curves: HashMap<&'a str, &'a cadmpeg_ir::geometry::Curve>,
    /// What a placed carrier is held to: the tolerance, and how far from the origin the model's
    /// points reach.
    fit: geometry::Fit,
}

impl<'a> Model<'a> {
    fn of(ir: &'a CadIr) -> Model<'a> {
        let m = &ir.geometry;
        // Whether each shell states all of itself: not marked, and no face of it partial. Found
        // once a shell, so a region naming one shell many times costs one look each.
        let mut whole_shells: HashMap<&'a str, bool> = m
            .shells
            .iter()
            .map(|s| (s.id.as_str(), s.unstated.is_none()))
            .collect();
        for face in m.faces.iter().filter(|f| f.loops.is_partial()) {
            whole_shells.insert(face.shell.as_str(), false);
        }
        let marked_bodies: HashSet<&'a str> = m
            .bodies
            .iter()
            .filter(|b| b.unstated.is_some())
            .map(|b| b.id.as_str())
            .collect();
        // A region states every shell when it is not marked: its stated shells are then its
        // positional list, the outer one first. A shell the model does not have is the reader's
        // to refuse ("missing shell"), after the counts.
        let complete = |r: &'a cadmpeg_ir::topology::Region| -> Option<Vec<ShellId>> {
            let whole = r.unstated.is_none()
                && !marked_bodies.contains(r.body.as_str())
                && r.stated_shells()
                    .all(|s| whole_shells.get(s.as_str()).copied().unwrap_or(true));
            whole.then(|| r.stated_shells().cloned().collect())
        };
        let mut shell_faces: HashMap<&'a str, Vec<&'a FaceId>> = HashMap::new();
        for face in &m.faces {
            shell_faces
                .entry(face.shell.as_str())
                .or_default()
                .push(&face.id);
        }
        let mut body_regions: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        for region in &m.regions {
            body_regions
                .entry(region.body.as_str())
                .or_default()
                .push(region.id.as_str());
        }
        Model {
            regions: m.regions.iter().map(|x| (x.id.as_str(), x)).collect(),
            body_regions,
            region_shells: m
                .regions
                .iter()
                .map(|x| (x.id.as_str(), complete(x)))
                .collect(),
            shells: m.shells.iter().map(|x| (x.id.as_str(), x)).collect(),
            shell_faces,
            faces: m
                .faces
                .iter()
                .enumerate()
                .map(|(i, x)| (x.id.as_str(), (i, x)))
                .collect(),
            loops: m.loops.iter().map(|x| (x.id.as_str(), x)).collect(),
            coedges: m.coedges.iter().map(|x| (x.id.as_str(), x)).collect(),
            edges: m.edges.iter().map(|x| (x.id.as_str(), x)).collect(),
            vertices: m.vertices.iter().map(|x| (x.id.as_str(), x)).collect(),
            points: m.points.iter().map(|x| (x.id.as_str(), x)).collect(),
            surfaces: m.surfaces.iter().map(|x| (x.id.as_str(), x)).collect(),
            procedural_surfaces: m
                .procedural_surfaces
                .iter()
                .map(|x| (x.id.as_str(), x))
                .collect(),
            procedural_curves: m
                .procedural_curves
                .iter()
                .map(|x| (x.id.as_str(), x))
                .collect(),
            curves: m.curves.iter().map(|x| (x.id.as_str(), x)).collect(),
            fit: geometry::Fit {
                tolerance: tolerance(ir),
                extent: m
                    .points
                    .iter()
                    .map(|p| {
                        let p = p.position().get();
                        solidcore::Vec3::new(p.x, p.y, p.z).length()
                    })
                    .fold(0.0, f64::max),
            },
        }
    }

    /// The regions of body `id`, in the model's order.
    fn regions_of(&self, id: &str) -> &[&'a str] {
        self.body_regions.get(id).map_or(&[], Vec::as_slice)
    }

    /// The shells of region `id`, its outer one first; none where the model does not have the
    /// region or does not state all of it ([`Model::shells_of`] says which).
    fn shells_in(&self, id: &str) -> &[ShellId] {
        self.region_shells
            .get(id)
            .and_then(Option::as_deref)
            .unwrap_or(&[])
    }

    /// The shells of region `id`, its outer one first, or why it cannot be read.
    fn shells_of(&self, id: &str) -> R<&[ShellId]> {
        match self.region_shells.get(id) {
            None => Err(format!("missing region {id}")),
            Some(None) => Err(format!(
                "region {id}: not every shell, face or loop of it is stated"
            )),
            Some(Some(shells)) => Ok(shells.as_slice()),
        }
    }

    /// The shells of region `id` the model has, each once, in the region's order. The walks
    /// that run before a region's counts are checked ([`Model::preflight`]) take these, so a
    /// region naming one shell many times costs one walk of it, not one a reference.
    fn distinct_shells(&self, id: &str) -> Vec<&'a Shell> {
        let mut seen = HashSet::new();
        self.shells_in(id)
            .iter()
            .filter(|s| seen.insert(s.as_str()))
            .filter_map(|s| self.shells.get(s.as_str()).copied())
            .collect()
    }

    /// The faces of `shell`, in the model's order.
    fn faces_of(&self, shell: &Shell) -> &[&'a FaceId] {
        self.shell_faces
            .get(shell.id.as_str())
            .map_or(&[], Vec::as_slice)
    }

    /// The fit tolerance a procedural surface's construction states for its solved cache (mm), or
    /// 0 for a surface that is not procedural, or whose cache is exact.
    fn surface_fit(&self, g: &cadmpeg_ir::geometry::SurfaceGeometry) -> f64 {
        g.procedural_construction()
            .and_then(|c| self.procedural_surfaces.get(c.as_str()))
            .and_then(|p| p.definition().cache_fit_tolerance())
            .map_or(0.0, |t| t.get())
    }

    /// The fit tolerance a procedural curve's construction states for its solved cache (mm), or
    /// 0 for a curve that is not procedural, or whose cache is exact.
    fn curve_fit(&self, g: &cadmpeg_ir::geometry::CurveGeometry) -> f64 {
        g.procedural_construction()
            .and_then(|c| self.procedural_curves.get(c.as_str()))
            .and_then(|p| p.definition().cache_fit_tolerance())
            .map_or(0.0, |t| t.get())
    }

    /// Whether vertices `a` and `b` are at one point, to within `tol`.
    fn same_point(&self, a: &str, b: &str, tol: f64) -> bool {
        let at = |v: &str| {
            let point = self.points.get(self.vertices.get(v)?.point.as_str())?;
            let p = point.position().get();
            Some(solidcore::Vec3::new(p.x, p.y, p.z))
        };
        matches!((at(a), at(b)), (Some(p), Some(q)) if (p - q).length() <= tol)
    }

    /// A region refused with `refusal`, read again without the faces the refusal names (every
    /// face that cannot be read, or whose pcurves failed), as an open surface of the faces
    /// that remain (the faces that do read, sharing the edges they do): what the STEP reader makes
    /// of a solid it cannot close. A refusal of that naming other faces of the region leaves them
    /// out too, up to [`MAX_LEFT_OUT_ROUNDS`] reads; a face is only ever left out where a refusal
    /// names it. The record's notes say why it is open and each face left
    /// out. The refusal stands where it names no face of the region, or no read succeeds.
    #[allow(clippy::too_many_arguments)]
    fn without_named_faces(
        &self,
        id: &str,
        kind: Kind,
        name: String,
        tol: f64,
        trims: Option<&dyn Trims>,
        refusal: String,
        budget: &mut usize,
    ) -> R<Solid> {
        let of_region = self.face_indices(id);
        let shells = self.shells_in(id).len();
        // A solid's region, and a general body's of closed shells alone (a solid's with voids:
        // its outer shell, then its cavities), comes in as a solid with faces left out: a shell
        // still closed bounds its own region, a cavity's a void. Any other region of a general
        // body (one with an open shell, or of one closed shell) is a surface model's, as a
        // sheet's is: a closed shell left whole still bounds material.
        let solid = match kind {
            Kind::Solid => true,
            Kind::General => shells > 1 && self.closed_shells(id),
            _ => false,
        };
        let open = if solid {
            Kind::Open {
                voids: shells > 1,
                outer: true,
            }
        } else {
            Kind::Model
        };
        let mut skip = HashSet::new();
        let mut left_out = Vec::new();
        let mut why = refusal.clone();
        // Each read is charged to the file's face budget, as the first one was: a region read
        // again costs what it reads again, so refused regions cannot read past the budget.
        for _ in 0..MAX_LEFT_OUT_ROUNDS {
            // Every face of the region still in that the refusal names (the assembly names each
            // face whose pcurves failed), left out together.
            let named: Vec<u64> = self
                .all_named(&why)
                .into_iter()
                .filter(|f| of_region.contains(f) && !skip.contains(f))
                .collect();
            if named.is_empty() {
                break;
            }
            skip.extend(named);
            left_out.push(why.clone());
            if skip.len() >= of_region.len() {
                break;
            }
            match self.region(id, open, name.clone(), tol, trims, &skip, budget) {
                Ok(mut solid) => {
                    solid.notes.insert(
                        0,
                        format!("not closed, so its faces came in as an open surface: {refusal}"),
                    );
                    solid
                        .notes
                        .extend(left_out.iter().map(|m| format!("left out: {m}")));
                    return Ok(solid);
                }
                Err(m) => why = m,
            }
        }
        Err(refusal)
    }

    /// Every face a refusal names by its model index (`face #12`), in order; else the one it
    /// names by its id ([`Self::named`]).
    fn all_named(&self, message: &str) -> Vec<u64> {
        let indices: Vec<u64> = message
            .match_indices("face #")
            .filter_map(|(at, _)| named_face(message.get(at..)?))
            .collect();
        if indices.is_empty() {
            self.named(message).into_iter().collect()
        } else {
            indices
        }
    }

    /// Whether every shell of region `id` is closed, as the model writes it: each edge of its
    /// faces' loops used at least twice among them, but for an edge that collapses to a point
    /// (no curve, or a degenerate one: [`Builder::join_collapsed`]), which no loop keeps. A face
    /// on a sphere whose loops hold no edges (none, or its poles alone) is the whole sphere,
    /// closed on itself: the reader gives it a meridian seam used twice
    /// (`Assembly::add_face`), so it closes its shell as it does on a first read, though the
    /// model writes no edge for it. A shell with neither edges nor such a face is not closed,
    /// nor is a region the model does not have, or a shell it does not. Two edges the reader
    /// makes one ([`Model::twin_edges`]) count as one.
    fn closed_shells(&self, id: &str) -> bool {
        if !self.regions.contains_key(id) {
            return false;
        }
        let twins = self.twin_edges(id);
        // A shell the model does not have is not closed.
        if self
            .shells_in(id)
            .iter()
            .any(|s| !self.shells.contains_key(s.as_str()))
        {
            return false;
        }
        self.distinct_shells(id).into_iter().all(|shell| {
            let mut uses: HashMap<&str, usize> = HashMap::new();
            let whole_sphere = self
                .faces_of(shell)
                .iter()
                .take(MAX_FACES)
                .filter_map(|f| self.faces.get(f.as_str()))
                .any(|&(_, face)| self.whole_sphere(face));
            let Some(edges) = self.edges_of(shell) else {
                return false;
            };
            for e in edges {
                *uses.entry(twins.get(e).copied().unwrap_or(e)).or_default() += 1;
            }
            (whole_sphere || !uses.is_empty())
                && uses.iter().all(|(e, n)| {
                    *n >= 2 || self.edges.get(e).is_some_and(|edge| self.collapses(edge))
                })
        })
    }

    /// The edge of each use in `shell`'s faces' loops, as the reader reads them: at most the
    /// faces a model may have and the loops a face may have (a face listing a loop over and over
    /// is not walked over and over). `None` when a use is missing.
    fn edges_of(&self, shell: &'a Shell) -> Option<Vec<&'a str>> {
        #[cfg(test)]
        LOOP_WALKS.with(|n| n.set(n.get() + 1));
        self.faces_of(shell)
            .iter()
            .take(MAX_FACES)
            .filter_map(|f| self.faces.get(f.as_str()))
            .flat_map(|&(_, face)| face.loops.stated().take(MAX_BOUNDS))
            .filter_map(|l| match &self.loops.get(l.as_str())?.boundary {
                LoopBoundary::Ring(ring) => Some(ring.coedges().iter().take(MAX_LOOP)),
                LoopBoundary::Vertex { .. } => None,
            })
            .flatten()
            .map(|c| self.coedges.get(c.as_str()).map(|c| c.edge.as_str()))
            .collect()
    }

    /// Whether `edge` collapses to its vertex: it has no curve, or a degenerate one.
    fn collapses(&self, edge: &Edge) -> bool {
        match edge.carrier.curve() {
            None => true,
            Some(c) => self
                .curves
                .get(c.as_str())
                .is_some_and(|c| geometry::degenerate(&c.geometry)),
        }
    }

    /// The edges of region `id` that `Assembly::finish` makes one with another
    /// (`merge_twin_edges`), each to the one it is made: of the edges used once among the
    /// region's faces, the two alone between one pair of vertices apart, on the same curve over
    /// the same stated interval. The reader's vertices are the model's but where an edge
    /// collapses ([`Builder::join_collapsed`]), so only edges between vertices no collapsing edge
    /// of the region ends at are compared: their pairs are the reader's. Any other pair the
    /// reader may make one is left two, as before.
    fn twin_edges(&self, id: &str) -> HashMap<&'a str, &'a str> {
        let mut twins = HashMap::new();
        let mut uses: HashMap<&'a str, usize> = HashMap::new();
        for shell in self.distinct_shells(id) {
            for e in self.edges_of(shell).into_iter().flatten() {
                *uses.entry(e).or_default() += 1;
            }
        }
        let edges: Vec<&'a Edge> = uses
            .keys()
            .filter_map(|e| self.edges.get(e).copied())
            .collect();
        let joined: HashSet<&str> = edges
            .iter()
            .filter(|edge| self.collapses(edge))
            .filter_map(|edge| edge.ends.as_ref())
            .flat_map(|ends| [ends.start.as_str(), ends.end.as_str()])
            .collect();
        let mut by_vertices: HashMap<(&str, &str), Vec<&'a Edge>> = HashMap::new();
        for edge in edges {
            // A closed edge with no vertex has no pair of vertices to be a twin over.
            let Some(ends) = &edge.ends else { continue };
            let (a, b) = (ends.start.as_str(), ends.end.as_str());
            if uses.get(edge.id.as_str()) == Some(&1)
                && a != b
                && !joined.contains(a)
                && !joined.contains(b)
                && !self.collapses(edge)
            {
                by_vertices
                    .entry((a.min(b), a.max(b)))
                    .or_default()
                    .push(edge);
            }
        }
        for pair in by_vertices.values() {
            let [x, y] = pair.as_slice() else {
                continue;
            };
            let (Some(cx), Some(cy)) = (x.carrier.curve(), y.carrier.curve()) else {
                continue;
            };
            let (Some(rx), Some(ry)) = (x.param_range(), y.param_range()) else {
                continue;
            };
            if cx == cy && rx.get() == ry.get() {
                twins.insert(y.id.as_str(), x.id.as_str());
            }
        }
        twins
    }

    /// Whether `face` is a whole sphere as the reader makes one: on a sphere, with no loop that
    /// holds an edge (`Builder::face`, `Assembly::add_face`).
    fn whole_sphere(&self, face: &Face) -> bool {
        let edged = face.loops.stated().any(|l| {
            self.loops
                .get(l.as_str())
                .is_none_or(|l| matches!(l.boundary, LoopBoundary::Ring(_)))
        });
        !edged
            && self.surfaces.get(face.surface.as_str()).is_some_and(|s| {
                matches!(
                    geometry::surface(&s.geometry, self.fit),
                    Ok(Some((
                        geometry::FaceSurface::Record(
                            solidcore_record::brep::Surface::Sphere { .. }
                        ),
                        _
                    )))
                )
            })
    }

    /// The face a refusal names: by its model index (`face #12`, as the assembly stage names a
    /// face) or by its id in the model (`face step:data:face#81405-…`, as this reader names one).
    fn named(&self, message: &str) -> Option<u64> {
        if let Some(f) = named_face(message) {
            return Some(f);
        }
        message.match_indices("face ").find_map(|(at, m)| {
            let rest = message.get(at + m.len()..)?;
            // A model id has colons in it: the id is the word, less the colon after it.
            let id = rest.split_whitespace().next()?.trim_end_matches(':');
            self.faces.get(id).map(|(i, _)| *i as u64)
        })
    }

    /// The tolerance region `id` is built at: the largest its faces carry (a STEP file states
    /// each part's uncertainty, which CADIR gives every face of the part, overriding the
    /// document's), else `document`, within the range the STEP reader takes a file's. An edge's
    /// or vertex's own tolerance (one off its curve) is that entity's alone, never the region's:
    /// one loose edge does not loosen every face.
    fn region_tolerance(&self, id: &str, document: f64) -> f64 {
        let most = self
            .distinct_shells(id)
            .into_iter()
            .flat_map(|shell| self.faces_of(shell))
            .filter_map(|f| self.faces.get(f.as_str()))
            .filter_map(|(_, face)| face.tolerance.map(|t| t.get()))
            .filter(|t| t.is_finite())
            .fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.max(t))));
        most.map_or(document, |t| t.clamp(MIN_TOLERANCE, MAX_FIT_TOLERANCE))
    }

    /// The model indices of region `id`'s faces (what a refusal names a face by).
    fn face_indices(&self, id: &str) -> HashSet<u64> {
        self.distinct_shells(id)
            .into_iter()
            .flat_map(|shell| self.faces_of(shell))
            .filter_map(|f| self.faces.get(f.as_str()).map(|(i, _)| *i as u64))
            .collect()
    }

    /// Region `id` read into a record of `kind` (a solid's first shell its outer one, the rest
    /// its voids), without the faces in `skip` (model indices).
    #[allow(clippy::too_many_arguments)]
    fn region(
        &self,
        id: &str,
        kind: Kind,
        name: String,
        tol: f64,
        trims: Option<&dyn Trims>,
        skip: &HashSet<u64>,
        budget: &mut usize,
    ) -> R<Solid> {
        let region_shells = self.shells_of(id)?;
        let kind = match kind {
            Kind::Solid if region_shells.len() > 1 => Kind::Voids,
            k => k,
        };
        let mut b = Builder {
            model: self,
            asm: Assembly::new(tol, trims)
                .anchoring_lines()
                .cones_as_stored(),
            vertices: HashMap::new(),
            joined: HashMap::new(),
            edges: HashMap::new(),
        };
        self.preflight(region_shells)?;
        b.join_collapsed(region_shells);
        let mut shells = Vec::new();
        // The faces that cannot be read, by index and id, with why: named together, so that a read
        // without them leaves them all out.
        let mut unread: Vec<(usize, &str, String)> = Vec::new();
        let mut left_out = 0usize;
        let mut outer_left_out = false;
        for (k, s) in region_shells.iter().enumerate() {
            if shells.len() >= solidcore_record::brep::MAX_SHELLS {
                return Err(format!(
                    "more than {} shells",
                    solidcore_record::brep::MAX_SHELLS
                ));
            }
            let shell = self
                .shells
                .get(s.as_str())
                .ok_or_else(|| format!("missing shell {s}"))?;
            // A shell's wire edges and free vertices have no place in a record of faces yet.
            left_out += shell.wire_edges().count() + shell.free_vertices().count();
            let mut faces = Vec::new();
            for f in self.faces_of(shell) {
                if self
                    .faces
                    .get(f.as_str())
                    .is_some_and(|(i, _)| skip.contains(&(*i as u64)))
                {
                    continue;
                }
                if faces.len() >= MAX_FACES {
                    return Err(format!("more than {MAX_FACES} faces"));
                }
                *budget = budget
                    .checked_sub(1)
                    .ok_or_else(|| format!("more than {MAX_FILE_FACES} faces in one model"))?;
                match b.face(f.as_str()) {
                    Ok(face) => faces.push(face),
                    Err(why) => match self.faces.get(f.as_str()) {
                        Some((i, _)) => unread.push((*i, f.as_str(), why)),
                        None => return Err(why),
                    },
                }
            }
            // A shell all of whose faces a refusal left out is no shell of the open surface. Where
            // that is the outer shell, the shells left are all cavities, and stay voids.
            if faces.is_empty() && !skip.is_empty() {
                outer_left_out |= k == 0;
            } else {
                shells.push(faces);
            }
        }
        if let Some((_, _, first)) = unread.first() {
            if unread.len() == 1 {
                return Err(first.clone());
            }
            // Each named by its index, with its own reason.
            let named: Vec<String> = unread
                .iter()
                .take(MAX_NAMED_FACES)
                .map(|(i, id, why)| {
                    let why = why
                        .strip_prefix("face ")
                        .and_then(|w| w.strip_prefix(*id))
                        .and_then(|w| w.strip_prefix(": "))
                        .unwrap_or(why);
                    format!("face #{i}: {why}")
                })
                .collect();
            return Err(format!(
                "{} faces that cannot be read: {}",
                unread.len(),
                named.join("; ")
            ));
        }
        let kind = match kind {
            Kind::Open { voids, .. } if outer_left_out => Kind::Open {
                voids,
                outer: false,
            },
            k => k,
        };
        let mut solid = b.asm.finish(0, name, shells, kind)?;
        if left_out > 0 {
            solid.notes.push(format!(
                "{left_out} wire edges and free vertices of its shells left out"
            ));
        }
        Ok(solid)
    }
}

impl<'a> Model<'a> {
    /// The counts of a region of `shells`, checked before anything of it is read: at most
    /// `MAX_SHELLS` shells, each of at most `MAX_FACES` faces, each of at most `MAX_BOUNDS`
    /// loops, and no face or loop used twice (a face is in one shell once, and a loop bounds one
    /// face once). Every face and loop it walks is then one of the model's, once, so the walk is
    /// no longer than the model's own lists.
    fn preflight(&self, shells: &[cadmpeg_ir::ids::ShellId]) -> R<()> {
        if shells.len() > solidcore_record::brep::MAX_SHELLS {
            return Err(format!(
                "more than {} shells",
                solidcore_record::brep::MAX_SHELLS
            ));
        }
        let (mut faces, mut loops) = (
            std::collections::HashSet::new(),
            std::collections::HashSet::new(),
        );
        for s in shells {
            let shell = self
                .shells
                .get(s.as_str())
                .ok_or_else(|| format!("missing shell {s}"))?;
            if self.faces_of(shell).len() > MAX_FACES {
                return Err(format!("more than {MAX_FACES} faces"));
            }
            for f in self.faces_of(shell) {
                let &(_, face) = self
                    .faces
                    .get(f.as_str())
                    .ok_or_else(|| format!("missing face {f}"))?;
                if !faces.insert(f.as_str()) {
                    return Err(format!("face {f} used more than once"));
                }
                let count = face.loops.stated().count();
                if count > MAX_BOUNDS {
                    return Err(format!("face {f} with {count} loops"));
                }
                for l in face.loops.stated() {
                    if !loops.insert(l.as_str()) {
                        return Err(format!("face {f}: loop {l} used more than once"));
                    }
                }
            }
        }
        Ok(())
    }
}

/// One region being read: the model, and what of it the assembly holds.
struct Builder<'m, 'a, 't> {
    model: &'m Model<'a>,
    asm: Assembly<'t>,
    /// CADIR vertex → the assembly's.
    vertices: HashMap<&'a str, u32>,
    /// CADIR vertex → the vertex it is one with: the other end of a curve-less edge between the
    /// two, at one point ([`Builder::join_collapsed`]).
    joined: HashMap<&'a str, &'a str>,
    /// CADIR edge → the assembly's edge, or the vertex an edge collapsed to a point is.
    edges: HashMap<&'a str, Result<u32, u32>>,
}

impl<'a> Builder<'_, 'a, '_> {
    /// Vertices a curve-less edge of the region's loops (one with no curve, or on a degenerate
    /// one) joins at one point (within the tolerance) are one vertex: the edge collapses to it, and the loop runs on from it, as it
    /// does when the edge's two ends are one vertex already. Vertices apart stay apart, and such
    /// an edge between them is refused when it is read.
    fn join_collapsed(&mut self, shells: &[cadmpeg_ir::ids::ShellId]) {
        let model = self.model;
        let coedges = shells
            .iter()
            .filter_map(|s| model.shells.get(s.as_str()))
            .flat_map(|shell| model.faces_of(shell).iter().take(MAX_FACES))
            .filter_map(|f| model.faces.get(f.as_str()))
            .flat_map(|&(_, face)| face.loops.stated())
            .filter_map(|l| match &model.loops.get(l.as_str())?.boundary {
                LoopBoundary::Ring(ring) => Some(ring.coedges().iter().take(MAX_LOOP)),
                LoopBoundary::Vertex { .. } => None,
            })
            .flatten();
        for c in coedges {
            let Some(edge) = model
                .coedges
                .get(c.as_str())
                .and_then(|c| model.edges.get(c.edge.as_str()))
            else {
                continue;
            };
            // An edge collapses with no curve, or on a degenerate one ([`Builder::edge`]).
            let collapses = match edge.carrier.curve() {
                None => true,
                Some(c) => model
                    .curves
                    .get(c.as_str())
                    .is_some_and(|c| geometry::degenerate(&c.geometry)),
            };
            // A closed edge with no vertex joins none.
            let Some(ends) = &edge.ends else { continue };
            if !collapses {
                continue;
            }
            let (a, b) = (
                self.joined_to(ends.start.as_str()),
                self.joined_to(ends.end.as_str()),
            );
            if a != b && model.same_point(a, b, self.asm.tolerance()) {
                self.joined.insert(b, a);
            }
        }
    }

    /// The vertex `id` is one with ([`Builder::join_collapsed`]): itself, when none. Each vertex
    /// on the way is pointed straight at it, so a later walk from any of them is one step: the
    /// chain the joins build (an edge's end under its start, so many collapsed edges into one
    /// vertex from different ones make a chain as long as their number) is walked once, not
    /// once a join. The vertex found stays the one they all join.
    fn joined_to(&mut self, id: &'a str) -> &'a str {
        let mut root = id;
        for _ in 0..=self.joined.len() {
            match self.joined.get(root) {
                Some(&to) => root = to,
                None => break,
            }
        }
        let mut at = id;
        for _ in 0..=self.joined.len() {
            if at == root {
                break;
            }
            match self.joined.insert(at, root) {
                Some(next) => at = next,
                None => break,
            }
        }
        root
    }

    fn vertex(&mut self, id: &'a str) -> R<u32> {
        let id = self.joined_to(id);
        if let Some(v) = self.vertices.get(id) {
            return Ok(*v);
        }
        let vertex = self
            .model
            .vertices
            .get(id)
            .ok_or_else(|| format!("missing vertex {id}"))?;
        let point = self
            .model
            .points
            .get(vertex.point.as_str())
            .ok_or_else(|| format!("missing point {}", vertex.point))?;
        let p = point.position().get();
        let v = self.asm.add_vertex([p.x, p.y, p.z])?;
        // Its own tolerance says which points it may stand for (a ball's pole beside it), and
        // never loosens the part (`region_tolerance`).
        if let Some(t) = vertex.tolerance {
            self.asm.state_vertex_tolerance(v, t.get());
        }
        self.vertices.insert(id, v);
        Ok(v)
    }

    /// Edge `id` in the assembly, or the vertex it collapses to. The record edge runs along its
    /// curve; its vertices are the CADIR edge's, at the interval's ends their points are nearer.
    fn edge(&mut self, id: &'a str, origin: u64) -> R<Result<u32, u32>> {
        if let Some(e) = self.edges.get(id) {
            return Ok(*e);
        }
        let edge = self
            .model
            .edges
            .get(id)
            .ok_or_else(|| format!("missing edge {id}"))?;
        let ends = edge
            .ends
            .as_ref()
            .ok_or_else(|| format!("edge {id}: not supported yet: a closed edge with no vertex"))?;
        let (start, end) = (
            self.vertex(ends.start.as_str())?,
            self.vertex(ends.end.as_str())?,
        );
        // How far the carrier may lie from the curve it stands for, as its producer states it:
        // a polyline's chordal deflection, or the fit of a procedural curve's cache.
        let mut deviation = 0.0;
        let curve = match edge.carrier.curve() {
            Some(c) => {
                let carrier = self
                    .model
                    .curves
                    .get(c.as_str())
                    .ok_or_else(|| format!("missing curve {c}"))?;
                deviation = geometry::curve_deviation(&carrier.geometry)
                    .max(self.model.curve_fit(&carrier.geometry));
                geometry::curve(&carrier.geometry, self.model.fit)
                    .map_err(|m| format!("edge {id}: {m}"))?
            }
            None => None,
        };
        let made = match curve {
            Some(carrier) => {
                let ends = [start, end];
                let made = match (carrier, edge.param_range().map(|r| r.get())) {
                    (
                        geometry::Carrier::Curve {
                            curve,
                            periodic: false,
                        },
                        Some(interval),
                    ) => self.asm.add_edge(origin, curve, interval, ends),
                    (
                        geometry::Carrier::Curve {
                            curve,
                            periodic: true,
                        },
                        Some(interval),
                    ) => periodic_edge(curve, interval).and_then(|(curve, interval)| {
                        self.asm.add_edge(origin, curve, interval, ends)
                    }),
                    (
                        geometry::Carrier::Stretched {
                            frame,
                            radii,
                            ahead,
                        },
                        Some(interval),
                    ) => self.asm.add_edge(
                        origin,
                        solidcore_record::brep::Curve::Ellipse { frame, radii },
                        interval.map(|t| t - ahead),
                        ends,
                    ),
                    (
                        geometry::Carrier::Parabola {
                            vertex,
                            axis,
                            reference,
                            focal,
                        },
                        Some(interval),
                    ) => self.asm.add_edge(
                        origin,
                        parabola_curve(vertex, axis, reference, focal, interval),
                        interval,
                        ends,
                    ),
                    (
                        geometry::Carrier::Hyperbola {
                            center,
                            axis,
                            reference,
                            radii,
                        },
                        Some(interval),
                    ) => self.asm.add_edge(
                        origin,
                        hyperbola_curve(center, axis, reference, radii, interval),
                        interval,
                        ends,
                    ),
                    // An edge with no interval (a STEP file's, bounded by its vertices alone) is
                    // where its vertices lie on its curve.
                    (geometry::Carrier::Curve { curve, .. }, None) => {
                        self.asm.add_edge_on(origin, curve, ends)
                    }
                    (geometry::Carrier::Stretched { frame, radii, .. }, None) => {
                        self.asm.add_edge_on(
                            origin,
                            solidcore_record::brep::Curve::Ellipse { frame, radii },
                            ends,
                        )
                    }
                    (_, None) => Err(
                        "not supported yet: a parabola or hyperbola edge without a parameter range"
                            .into(),
                    ),
                };
                let e = made.map_err(|m| format!("edge {id}: {m}"))?.0;
                // The edge holds that allowance: its chords or cache are not the curve itself.
                if deviation > 0.0 {
                    self.asm
                        .hold_deviation(&Bound::Edges(vec![(e, true)]), deviation)
                        .map_err(|m| format!("edge {id}: {m}"))?;
                }
                Ok(e)
            }
            // Collapsed to a point: its vertices are one ([`Builder::join_collapsed`]).
            None if start == end => Err(start),
            None => return Err(format!("edge {id}: no curve between two vertices apart")),
        };
        self.edges.insert(id, made);
        Ok(made)
    }

    /// Face `id` as its shell uses it: its index in the assembly and its side (always the face's
    /// own normal: CADIR's shells hold faces as they are).
    fn face(&mut self, id: &'a str) -> R<(u32, bool)> {
        let &(index, face) = self
            .model
            .faces
            .get(id)
            .ok_or_else(|| format!("missing face {id}"))?;
        let origin = index as u64;
        let surface = self
            .model
            .surfaces
            .get(face.surface.as_str())
            .ok_or_else(|| format!("face {id}: missing surface {}", face.surface))?;
        // A procedural surface's solved cache, read as the surface, is a fit within the tolerance
        // its construction states: the face's edges hold it. Its definition, read instead when
        // there is no cache, is exact.
        let mut fit = 0.0;
        let read = match geometry::surface(&surface.geometry, self.model.fit) {
            Ok(Some(read)) => {
                fit = self.model.surface_fit(&surface.geometry);
                Ok(read)
            }
            Ok(None) => self.procedural(&surface.geometry),
            Err(m) => Err(m),
        };
        let (surface, reversed) = read.map_err(|m| format!("face {id}: {m}"))?;
        // A face whose boundary is not stated in full has no extent to read.
        let boundary = face
            .loops
            .boundary()
            .ok_or_else(|| format!("face {id}: its boundary is not stated in full"))?;
        let ids: Vec<&'a cadmpeg_ir::ids::LoopId> = boundary.iter().collect();
        // A face with no boundary is all of its closed surface: a sphere is made whole on its
        // poles (`Assembly::add_face`); any other is refused.
        let whole_sphere = matches!(
            surface,
            geometry::FaceSurface::Record(solidcore_record::brep::Surface::Sphere { .. })
        );
        if ids.is_empty() && !whole_sphere {
            return Err(format!(
                "face {id}: not supported yet: a face with no boundary"
            ));
        }
        let outer = match boundary {
            FaceBoundary::Classified { outer, .. } => ids.iter().position(|l| *l == outer),
            FaceBoundary::Unspecified(_) => None,
        };
        let mut bounds = Vec::new();
        for l in ids {
            bounds.push(
                self.bound(l.as_str(), origin)
                    .map_err(|m| format!("face {id}: {m}"))?,
            );
        }
        if fit > 0.0 {
            for bound in &bounds {
                self.asm
                    .hold_deviation(bound, fit)
                    .map_err(|m| format!("face {id}: its solved cache: {m}"))?;
            }
        }
        // A surface whose record form depends on the face is made from its bounds as they run
        // (about the face's normal), as the STEP reader makes it from its loops.
        let (surface, reversed) = match surface {
            geometry::FaceSurface::Record(s) => (s, reversed),
            geometry::FaceSurface::Swept(definition) => {
                let (s, turned) = self
                    .asm
                    .swept_surface(&definition, &bounds)
                    .map_err(|m| format!("face {id}: {m}"))?;
                (s, reversed != turned)
            }
        };
        // Bounds relative to the record surface's natural normal.
        let side = (face.sense == Sense::Forward) != reversed;
        if !side {
            for bound in &mut bounds {
                if let Bound::Edges(uses) = bound {
                    uses.reverse();
                    for u in uses.iter_mut() {
                        u.1 = !u.1;
                    }
                }
            }
        }
        Ok((
            self.asm.add_face(origin, surface, bounds, outer, side)?,
            side,
        ))
    }

    /// A procedural surface read by its definition: a linear sweep, extrusion or revolution of
    /// its directrix ([`geometry::swept`]). Any other is refused, as one without a solved form.
    fn procedural(
        &mut self,
        g: &cadmpeg_ir::geometry::SurfaceGeometry,
    ) -> R<(geometry::FaceSurface, bool)> {
        let unread = || {
            geometry::unsupported(if g.solved().is_some() {
                "a surface of a kind the producer did not state"
            } else {
                "a procedural surface without its solved form"
            })
        };
        let Some(c) = g.procedural_construction() else {
            return Err(unread());
        };
        let procedural = self
            .model
            .procedural_surfaces
            .get(c.as_str())
            .ok_or_else(|| format!("missing procedural surface {c}"))?;
        let Some(directrix) = geometry::directrix(procedural.definition()) else {
            return Err(unread());
        };
        let curve = self
            .model
            .curves
            .get(directrix.as_str())
            .ok_or_else(|| format!("missing curve {directrix}"))?;
        let profile = geometry::curve(&curve.geometry, self.model.fit)?
            .ok_or_else(|| geometry::unsupported("a degenerate curve swept or revolved"))?;
        let (definition, reversed) = geometry::swept(procedural.definition(), profile)?;
        Ok((geometry::FaceSurface::Swept(definition), reversed))
    }

    /// Loop `id`: its coedges as edge uses in traversal order, those of collapsed edges left
    /// out; a loop of nothing else (or a vertex loop) is its vertex.
    fn bound(&mut self, id: &'a str, origin: u64) -> R<Bound> {
        let lp = self
            .model
            .loops
            .get(id)
            .ok_or_else(|| format!("missing loop {id}"))?;
        let ring = match &lp.boundary {
            LoopBoundary::Vertex { vertex, .. } => {
                return Ok(Bound::Vertex(self.vertex(vertex.as_str())?));
            }
            LoopBoundary::Ring(ring) => ring.coedges(),
        };
        if ring.len() > MAX_LOOP {
            return Err(format!("a loop of {} edges", ring.len()));
        }
        let mut uses = Vec::new();
        let mut pole = None;
        for c in ring {
            let coedge = self
                .model
                .coedges
                .get(c.as_str())
                .ok_or_else(|| format!("missing coedge {c}"))?;
            // A coedge whose own 3D curve stands in for its edge's: a record edge has one curve
            // for both its faces, so the region is refused rather than built on the edge's.
            if coedge.use_curve.is_some() {
                return Err(geometry::unsupported(format!(
                    "coedge {c} on a 3D curve of its own"
                )));
            }
            match self.edge(coedge.edge.as_str(), origin)? {
                // A coedge's sense is against its edge's curve, which the record edge runs along
                // whichever of its vertices the producer called its start.
                Ok(e) => uses.push((e, coedge.sense == Sense::Forward)),
                Err(v) => pole = Some(v),
            }
        }
        match (uses.is_empty(), pole) {
            (false, _) => Ok(Bound::Edges(uses)),
            (true, Some(v)) => Ok(Bound::Vertex(v)),
            (true, None) => Err(format!("loop {id} has no edges")),
        }
    }
}

#[cfg(test)]
mod tests;

//! A B-rep assembled from loose faces, edges and vertices into the kernel-neutral record, schema
//! 4 ([`solidcore_record::brep`]), whatever file they were read from. A reader adds each vertex
//! ([`Assembly::add_vertex`]), each edge on its curve between two of them
//! ([`Assembly::add_edge`]) and each face on its surface with its bounds
//! ([`Assembly::add_face`]), then [`Assembly::finish`] makes the record: seams for faces that
//! wind around a periodic surface, frames turned so a round face's form covers it once, each
//! edge's label and NURBS form, every use's pcurve (closed forms where the geometry has them, the
//! kernel's [`Trims`] for the rest), outer loops and face sides checked against the pcurves,
//! loops of a face that touch at one vertex made one loop, tolerances raised to the gaps the
//! geometry has, regions, and the canonical order.
//!
//! A face on a surface whose record form depends on the face (a linear sweep or a revolution of
//! a record curve, a cone that may be the plane it nearly is) gets that surface from
//! [`Assembly::swept_surface`], by the code the STEP reader reads its own such surfaces with.
//!
//! `docs/import-assembly.md` (solidcore's docs) describes the stage as a whole.
//!
//! The STEP reader ([`crate::topology`]) is one such reader; it was where this was written, and
//! its notes and refusals still name a face by its file entity (`face #id`). Any other reader
//! gives each face an `origin` of its own to be named by.
//!
//! What a reader gives: curves and surfaces as record curves and surfaces, in millimetres and
//! radians; each edge's interval on its curve from min to max, its vertices at the interval's
//! start and end; each bound relative to the surface's natural normal (seen from that normal an
//! outer loop runs counter-clockwise), and whether the face's side is that normal.

use crate::vec::Vec3Geom as _;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, TAU};

use crate::kernel::{CurveEval, SurfaceEval};
use solidcore_ops::curve_gap::GapFace;
use solidcore_ops::pcurve::{self, EdgeUse, LoopArea, TrimEdge, TrimFace, TrimUse, Trims};
use solidcore_record::Vec3;
use solidcore_record::brep::{
    self, Brep, Curve as BCurve, Curve2, Edge, EdgeUseRef, Face, Frame, Loop, Natural, OrientedEdge, OrientedFace, Region, Shell,
    Surface as BSurface, Vertex,
};

use crate::geom::P3;
use crate::read::R;
use crate::topology::swept::Extent;
use solidcore::math::det;

mod ahead;
mod extend;
mod exterior_voids;
mod frames;
mod hollows;
mod reseam;
pub(crate) mod seams;
mod slivers;
mod touching;
mod tracked;
mod walls;
mod wound;

/// Most control points in one direction of a schema spline.
pub(crate) const MAX_SPLINE_POINTS: usize = solidcore_record::brep::MAX_SPLINE_CONTROLS;
/// Control points one part of a wound edge's pcurve is held to. Half of the `4_096` cap this
/// split was written against. The record cap is higher now; the split stays, so a coarse file
/// still cuts a long helix where the tighter pcurve fit needs it.
const WOUND_PCURVE_PART: usize = 2_048;
/// Highest schema spline degree.
pub(crate) const MAX_SPLINE_DEGREE: usize = 16;
/// The largest tolerance (mm) an edge or vertex is given: SMLib takes none larger (smlib.h's
/// EDGE_TOLERANCE and VERTEX_TOLERANCE). Geometry that
/// would need more is refused, with how far off it lies.
pub(crate) const MAX_TOLERANCE: f64 = 1.0;
/// A vertex's tolerance over its largest gap from its curves and surfaces, up to [`MAX_TOLERANCE`]
/// ([`vertex_cover`]).
pub(crate) const VERTEX_GAP_MARGIN: f64 = 1.5;
/// A record tolerance over the largest vertex gap SMLib's check passes: the kernel takes half a
/// record tolerance as its zone (`convert.rs`) and holds a vertex's gaps to half its zone
/// (`SmBrep::UpdateAndValidateTolerances`).
pub(crate) const CHECKED_GAP_FACTOR: f64 = 4.0;

/// The tolerance a vertex `gap` mm off its curve or surface needs, read at a tolerance finer than
/// the `stated` one ([`Assembly::stated`]): [`VERTEX_GAP_MARGIN`] of the gap, and as much as
/// SMLib's check asks of it ([`CHECKED_GAP_FACTOR`]) up to what the file states. A gap the stated
/// tolerance covers stays covered when the solid is read finer; one it does not stays a gap.
/// The margin stops at [`MAX_TOLERANCE`]: a gap below that is covered by a tolerance a vertex may
/// have, with less room over it.
pub(crate) fn vertex_cover(gap: f64, stated: f64) -> f64 {
    (VERTEX_GAP_MARGIN * gap).min(MAX_TOLERANCE.max(gap)).max((CHECKED_GAP_FACTOR * VERTEX_GAP_MARGIN * gap).min(stated))
}

/// The most a vertex's tolerance is given over the body's: the kernel grows a vertex to cover a
/// gap only below this ratio (`GROWTH_PAST_RATIO` times `LARGE_SMALL_SIZE_RATIO` in
/// `validate_and_update`), and its pointer check refuses one past it whatever its clearance
/// (`SmBrep` Test #82), where the gap it would cover is a refusal of its own that names it.
pub(crate) const VERTEX_GROWTH_RATIO: f64 = 2.0 * solidcore::geom::tol::LARGE_SMALL_SIZE_RATIO;

/// Refuses to go on with a read whose cancel token has fired. The passes over a body's faces that
/// take most of a read ask before each face, so a cancelled read finishes the face it is on and
/// starts no other.
fn go_on() -> R<()> {
    if solidcore_ops::cancel::is_cancelled() {
        return Err("STEP import cancelled".into());
    }
    Ok(())
}

/// What a vertex's gaps at the ends of the edge uses it bounds ask of its tolerance.
#[derive(Clone, Copy, Default)]
struct UseEndNeed {
    /// The tolerance the reader gives it ([`cover_use_ends`]).
    cover: f64,
    /// The least tolerance the record check takes for its widest gap.
    least: f64,
}

/// The least record tolerance the record check takes for a vertex at `at` with a gap of `gap`: the
/// kernel's zone is half of it.
fn least_vertex_tolerance(gap: f64, at: Vec3) -> f64 {
    2.0 * solidcore::geom::tol::vertex_tol_covering_gap(gap, solidcore::geom::vector3d::Vec3::new(at.x, at.y, at.z))
}

/// [`UseEndNeed`] of each vertex of `brep`, read from a file that states `stated` mm. Where a gap
/// asks for more than that, `on_face` gives the point of the face's surface a use ends at, from
/// the end of its edge's curve and where its stored pcurve ends; `None` is that pcurve's point.
fn use_end_needs(brep: &Brep, stated: f64, on_face: impl Fn(&SurfaceEval, Vec3, [f64; 2]) -> Option<Vec3>) -> Vec<UseEndNeed> {
    let curves: Vec<Option<CurveEval>> = brep.edges.iter().map(|e| CurveEval::new(e.parameters()).ok()).collect();
    let mut needs = vec![UseEndNeed::default(); brep.vertices.len()];
    for face in &brep.faces {
        let Ok(surface) = SurfaceEval::new(face.parameters()) else { continue };
        for l in &face.loops {
            let Loop::Edges { edges } = l else { continue };
            for u in edges {
                let (Some(edge), Some(Some(curve))) = (brep.edges.get(u.edge as usize), curves.get(u.edge as usize)) else { continue };
                for (t, v) in edge.interval.into_iter().zip(edge.vertices) {
                    let (Some(x), Some(end)) = (brep.vertices.get(v as usize), curve.point(t)) else { continue };
                    let p = v3(x.point);
                    let gap = end.dist(p);
                    let mut least = least_vertex_tolerance(gap, p);
                    let mut cover = vertex_cover(gap, stated);
                    let stored = solidcore_ops::pcurve::eval(&u.pcurve, t).and_then(|q| surface.point(q).map(|s| (q, s)));
                    if let Some((q, stored)) = stored {
                        let asks = least.max(least_vertex_tolerance(stored.dist(p), p)) > stated;
                        let s = if asks { on_face(&surface, end, q).unwrap_or(stored) } else { stored };
                        let edge_gap = CHECKED_GAP_FACTOR * VERTEX_GAP_MARGIN * s.dist(end);
                        cover = cover.max(vertex_cover(s.dist(p), stated.max(edge_gap)));
                        if least <= edge_gap {
                            cover = cover.max(least);
                        }
                        least = least.max(least_vertex_tolerance(s.dist(p), p));
                    }
                    if let Some(n) = needs.get_mut(v as usize) {
                        *n = UseEndNeed { cover: n.cover.max(cover), least: n.least.max(least) };
                    }
                }
            }
        }
    }
    needs
}

/// How much more than its widest uncovered vertex gap needs a file states
/// ([`accuracy_for_vertices`]): a pcurve fitted again on reading may end a little elsewhere.
const STATED_GAP_MARGIN: f64 = 1.02;

/// The accuracy a file must state for the reader to cover every vertex of `brep` as the record
/// check asks: `own`, or more where a vertex lies off its edges' ends, or a lone vertex loop's off
/// its face, by a gap the reader covers only up to the stated accuracy ([`cover_use_ends`]). A
/// use ends at the nearest point of its face's surface here: the reader makes the pcurves again.
/// A ball's seam may be left out of the file, a whole ball's or that of one with holes across it, so
/// its ends count by their own distance from the poles or the sphere ([`seam_ends`]), not by what
/// the seam's own gap would cover.
pub(crate) fn accuracy_for_vertices(brep: &Brep, own: f64) -> f64 {
    let nearest = |surface: &SurfaceEval, p: Vec3, near: Option<[f64; 2]>| surface.project(p, near, f64::INFINITY).and_then(|q| surface.point(q));
    let at_ends =
        use_end_needs(brep, own, |surface, end, near| nearest(surface, end, Some(near))).into_iter().filter(|n| n.cover < n.least).map(|n| n.least);
    let alone = brep.faces.iter().flat_map(|face| face.loops.iter().map(move |l| (face, l))).filter_map(|(face, l)| {
        let Loop::Vertex { vertex } = l else { return None };
        let p = v3(brep.vertices.get(*vertex as usize)?.point);
        let surface = SurfaceEval::new(face.parameters()).ok()?;
        Some(least_vertex_tolerance(nearest(&surface, p, None)?.dist(p), p))
    });
    let seams = brep.faces.iter().flat_map(|face| seam_ends(brep, face)).map(|(off, p)| least_vertex_tolerance(off, p));
    at_ends.chain(alone).chain(seams).filter(|least| *least > own).map(|least| STATED_GAP_MARGIN * least).fold(own, f64::max)
}

/// The accuracy a file must state, from `own` to `loosest`, for the reader to close every edge of
/// `brep` that has one vertex: it does where the edge's two ends on its curve lie within that of
/// each other (`topology::open_or_closed`).
pub(crate) fn accuracy_for_closed_edges(brep: &Brep, own: f64, loosest: f64) -> f64 {
    let gaps = brep.edges.iter().filter(|e| e.vertices[0] == e.vertices[1]).filter_map(|e| {
        let curve = CurveEval::new(e.parameters()).ok()?;
        let [a, b] = e.interval.map(|t| curve.point(t));
        Some(a?.dist(b?))
    });
    gaps.filter(|gap| *gap <= loosest).map(|gap| (STATED_GAP_MARGIN * gap).min(loosest)).fold(own, f64::max)
}

/// The ends of the edges a loop of a face on a sphere runs there and back, which the writer may leave
/// out as the seam: how far each one's vertex is from where it belongs, and its place. That is a pole
/// which the vertex or the edge reaches by its tolerance, or else the sphere, at the rim of a hole.
fn seam_ends(brep: &Brep, face: &Face) -> Vec<(f64, Vec3)> {
    let BSurface::Sphere { frame, radius } = &face.surface else {
        return Vec::new();
    };
    let (o, z) = (v3(frame.origin), v3(frame.x_axis).cross(v3(frame.y_axis)));
    let poles = [o + z * *radius, o - z * *radius];
    let mut out = Vec::new();
    for l in &face.loops {
        let Loop::Edges { edges } = l else { continue };
        let back: HashSet<u32> = edges.iter().filter(|u| !u.forward).map(|u| u.edge).collect();
        for u in edges.iter().filter(|u| u.forward && back.contains(&u.edge)) {
            let Some(edge) = brep.edges.get(u.edge as usize) else {
                continue;
            };
            for vertex in edge.vertices.iter().filter_map(|v| brep.vertices.get(*v as usize)) {
                let p = v3(vertex.point);
                let off = poles.iter().map(|q| q.dist(p)).fold(f64::INFINITY, f64::min);
                let at_pole = off <= vertex.tolerance.max(edge.tolerance).max(brep.tolerance);
                out.push((if at_pole { off } else { (p.dist(o) - radius).abs() }, p));
            }
        }
    }
    out
}

/// Each vertex of a finished record covers its gaps at the ends of the edge uses it bounds, as the
/// record check measures them (`SmBrep` tests #0 to #3): from the end of its edge's curve, and from
/// the face's surface where the use's pcurve ends. That is where the check's solve for the
/// vertex's point on the face starts, and the point it measures to on the NIST CTC files (its
/// offsets there are these distances, where the surface's nearest point is nearer). A vertex's
/// gap from its curve is covered as [`vertex_cover`] covers it, up to what the file states. Its
/// gap from the face is covered up to that, or up to as much as the edge's own gap from the
/// surface at that end asks of a vertex, where that is more: a vertex on the edge's end lies off
/// the face by that gap, which the edge's tolerance holds for the edge's own check (a raised
/// edge's, [`Assembly::cover_edge`], [`Assembly::raise_edges`]) whatever the file states, but the
/// check holds a vertex's gap to a quarter of its record tolerance, an edge's to a half
/// ([`CHECKED_GAP_FACTOR`]). A vertex on the face lies off the edge's end by that gap instead, so
/// its gap from the curve is covered too where the same bound reaches it, by the least record
/// tolerance the check takes for it: twice `geom::tol::vertex_tol_covering_gap`, whose pad covers
/// the check measuring the gap again. That vertex grows no more than it must, so its ball stays
/// clear of the edges near it. A vertex is raised only where its zone (half the cover) stays
/// short of every vertex it shares an edge with, so its ball reaches none of them, and the cover
/// is under [`MAX_TOLERANCE`] and [`VERTEX_GROWTH_RATIO`] times the body's tolerance; otherwise it
/// keeps its tolerance and the check names the gap, as before. Run on the finished, validated
/// record, so the reader's own decisions (vertices joined, poles, seams) keep the reach they were
/// made with; a curve, pcurve or surface that does not evaluate is the record check's to name.
/// The edges whose gaps these are are named in the body's note already (`raised_edges`).
fn cover_use_ends(brep: &mut Brep, stated: f64) {
    let need: Vec<f64> = use_end_needs(brep, stated, |_, _, _| None).into_iter().map(|n| n.cover).collect();
    // Each vertex's distance to the nearest vertex it shares an edge with.
    let mut apart = vec![f64::INFINITY; brep.vertices.len()];
    for e in &brep.edges {
        let [a, b] = e.vertices;
        if a == b {
            continue;
        }
        let (Some(p), Some(q)) = (brep.vertices.get(a as usize), brep.vertices.get(b as usize)) else { continue };
        let d = v3(p.point).dist(v3(q.point));
        for v in [a, b] {
            if let Some(x) = apart.get_mut(v as usize) {
                *x = x.min(d);
            }
        }
    }
    let limit = MAX_TOLERANCE.min(VERTEX_GROWTH_RATIO * brep.tolerance);
    for ((x, cover), apart) in brep.vertices.iter_mut().zip(need).zip(apart) {
        if cover > x.tolerance && cover < limit && 0.5 * cover < apart {
            x.tolerance = cover;
        }
    }
}

/// Intervals an edge's curve is measured over against each face's surface it bounds.
pub(crate) const EDGE_GAP_SAMPLES: usize = 16;
/// The least span of a face's parameter box along a direction of its surface that is not
/// closed on itself, where its natural range has room ([`face_domain`]): 50 times the 2e-5 mm
/// within which SMLib takes two of a surface's sides for one (#12757: a planar sliver face
/// 1e-5 mm wide).
pub(crate) const OPEN_DOMAIN_SPAN: f64 = 1e-3;
/// Doublings of the tolerance a swept wall's straight and round edges are tried at for a closed
/// form ([`Assembly::loose_forms`]): up to 64 times what the file states.
const LOOSE_FORM_STEPS: u32 = 6;
/// Most faces a refusal of failed pcurves names (`face #origin` each), so a reader can leave
/// them out of one read again together; the rest are named by the next read's refusal.
pub(crate) const MAX_NAMED_FAILURES: usize = 64;
/// An edge's pcurve allowance over the largest gap measured between its pcurves and its curve,
/// as the record check measures it, where the edge's tolerance already holds that gap: with
/// margin, as a vertex's.
pub(crate) const EDGE_GAP_MARGIN: f64 = 1.5;
/// An edge's tolerance over its pcurve gap where the kernel proves the gap at every parameter
/// (`Assembly::raise_edges`): the kernel holds a trim's distance from its edge within the zone,
/// half the tolerance (a pcurve is accepted within half its edge's tolerance,
/// [`pcurve::SURFACE_GAP_MARGIN`]; a trim the kernel attaches raises its edge to at least twice
/// its proved distance, `trim_raise_distance`), and a proved bound needs no margin over it but
/// [`PROVED_GAP_ROOM`].
pub(crate) const PROVED_GAP_FACTOR: f64 = 2.0;
/// The scale, as a fraction of what an edge already holds, below which a tighter proof of its
/// pcurve gap changes nothing ([`GapFace::same_parameter_gap`]'s `floor`: a hundredth of the
/// gap the caller expects, here the allowance the proof is asked against). The bisection may
/// stop that far above the gap, so a raised tolerance may be up to 2 % of that allowance above
/// twice the gap and its room ([`PROVED_GAP_ROOM`]).
pub(crate) const GAP_PROOF_FLOOR: f64 = 1e-2;
/// The room an edge's zone is given over its proved pcurve gap, in mm, for the rounding of a moved
/// copy (tangency-labs/solidcraft#42762). A copy's coordinates are rounded anew and the check
/// measures its gap again from them: a zone of just the gap as read then failed by the last digits.
///
/// That rounding grows with the coordinates, not with the gap, so the room is a length. The
/// kernel's rule for it (`geom::tol::rounding_of_copies`) is 32 unit roundoffs of the largest
/// coordinate: 7.1e-11 mm at 20 m, and this room at 280 m. The reader can't know where a copy
/// will be placed, so the room isn't taken from the part's own place. A copy farther out can still
/// fail by the last digits.
pub(crate) const PROVED_GAP_ROOM: f64 = 1e-9;
/// The most an edge's tolerance is given over the body's where the kernel proves its pcurve
/// gap: the record check refuses an edge whose tolerance passes `LARGE_SMALL_SIZE_RATIO` times
/// the body's (`SmBrep` Test #59; #29195's `knot_line_slab.step`, a body of 1e-7 mm whose
/// dropped trim lies 8.7e-5 mm off its edge between the samples). A proved gap that needs more
/// is measured at the samples, as before, as a vertex past [`VERTEX_GROWTH_RATIO`] keeps its
/// tolerance.
pub(crate) const EDGE_GROWTH_RATIO: f64 = solidcore::geom::tol::LARGE_SMALL_SIZE_RATIO;
/// The gap, in body tolerances, from which an edge's tolerance passes what the record check allows
/// where the reader gives it [`pcurve::SURFACE_GAP_MARGIN`] times its gap: the check takes no edge
/// tolerance of `LARGE_SMALL_SIZE_RATIO` times the body's or more (`SmBrep` Test #59).
const REFUSED_GAP_RATIO: f64 = solidcore::geom::tol::LARGE_SMALL_SIZE_RATIO / pcurve::SURFACE_GAP_MARGIN;

/// An edge's record tolerance over its gap once the kernel attaches a trim to it: twice the
/// trim's distance as the kernel holds it (`trim_raise_distance`), which is half the record's.
const TRIMMED_GAP_FACTOR: f64 = 4.0;
/// How much more than its loosest edge needs a body's tolerance is given
/// ([`Assembly::tolerance_for_loose_edges`]): the kernel's bound on a trim's distance may lie a
/// hundredth above the gap.
const LOOSE_EDGE_MARGIN: f64 = 1.02;

/// Whether a surface's nearest point is in closed form: a plane, cylinder, cone, sphere or torus.
fn nearest_in_closed_form(surface: &BSurface) -> bool {
    matches!(
        surface,
        BSurface::Plane { .. }
            | BSurface::PlaneThrough { .. }
            | BSurface::Cylinder { .. }
            | BSurface::Cone { .. }
            | BSurface::Sphere { .. }
            | BSurface::Torus { .. }
    )
}

/// A body (a solid or a sheet) assembled into a record ([`Assembly::finish`]).
#[derive(Clone, Debug)]
pub struct Solid {
    /// The reader's name for the body item the record was assembled from, as given to
    /// [`Assembly::finish`] (the STEP reader gives the solid item's entity id).
    pub item: u64,
    /// The body's name, as given to [`Assembly::finish`]; a reader may fill it in afterwards
    /// (the STEP reader puts its product's name there when the item has none).
    pub name: String,
    /// The name of the product that holds the body, when the reader knows it.
    pub product: Option<String>,
    /// The record, in the coordinates its reader gave (no placement applied).
    pub brep: Brep,
    /// Each record face's `origin` as given to [`Assembly::add_face`], in the record's face
    /// order: how the reader names the face it came from.
    pub face_origin: Vec<u64>,
    /// Each record edge's `origin` as given to [`Assembly::add_edge`] (or
    /// [`Assembly::add_edge_on`]), in the record's edge order: how the reader names the edge it
    /// is (a part of, where the assembly split one). `None` for an edge the assembly made itself
    /// (a seam on a closed surface, a sphere's meridian), which lies within one face. Empty where
    /// the seams of faces on closed surfaces were completed after the record was ordered: that
    /// rebuilds the edges, and which edge each one is is not kept.
    pub edge_origin: Vec<Option<u64>>,
    /// No shell bounds a region: a body of open shells only.
    pub sheet: bool,
    /// What was repaired or noted on the way: seams added, edges turned or merged, faces turned
    /// over, tolerances raised, and what the reader noted itself.
    pub notes: Vec<String>,
    /// The record faces turned over because their outer loop runs clockwise about the side the
    /// reader gave them, in increasing order.
    pub turned: Vec<u32>,
    /// A solid with voids whose outer shell faces out and every void into its cavity, each side
    /// certified or met by the volume estimate on the side its place gives it: its region lists
    /// the enclosing shell first, as the file declares it. A kernel importing it may keep that
    /// order rather than prove it again; whether each void lies inside the outer shell is still
    /// the modelling check's to say.
    pub enclosing_shell_first: bool,
    /// Where each record face's shell stands among the body's shells as the file lists them, where
    /// the record has them in another order: a hollow of a surface model comes after every solid's
    /// outer shell. Within a shell the faces are in the file's order. Empty where the record has
    /// the shells as the file does.
    pub shell_as_listed: Vec<u32>,
}

/// What a body's shells make ([`Assembly::finish`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A solid: its one shell, closed, bounds its material.
    Solid,
    /// A solid with voids: its first shell is the outer one, the others bound its cavities; all
    /// closed.
    Voids,
    /// A surface model: open shells in the infinite region, and closed ones each bounding a
    /// region of its own.
    Model,
    /// A declared surface model (`SHELL_BASED_SURFACE_MODEL`): open shells in the infinite
    /// region, and closed shells each bounding a void region so they remain surface bodies
    /// rather than solids (#35269).
    Surface,
    /// A region of a general body (CADIR's, a solid's regions beside a sheet's): a solid with
    /// voids ([`Kind::Voids`]) when it has several shells and every one is closed, else a
    /// surface model ([`Kind::Model`]).
    General,
    /// A solid with faces left out (`crate::topology::read_solid_without`): its shells are
    /// sheets, but for a shell still closed, which bounds a region of its own (a void's cavity,
    /// where `voids`: the solid's shells after the first are its voids).
    Open {
        /// The solid's shells after the first are its voids.
        voids: bool,
        /// The first shell is the solid's outer one. False where every face of the outer shell
        /// was left out: then each shell is one of its voids, a cavity still.
        outer: bool,
    },
}

/// A curve the edge can be read on, and how its parameter relates to its vertices.
#[derive(Clone)]
pub(crate) struct EdgeB {
    pub(crate) curve: BCurve,
    pub(crate) interval: [f64; 2],
    pub(crate) vertices: [u32; 2],
    pub(crate) tolerance: f64,
    /// Allowance for constructing pcurves: the importer's precision plus measured gaps,
    /// independent of the sending system's possibly coarse distance uncertainty.
    pub(crate) pcurve_tolerance: f64,
    /// The curve's NURBS form and its interval there (`form::edge`), set before the pcurves.
    pub(crate) form: Option<(BCurve, [f64; 2])>,
    /// What the reader names the edge by ([`Solid::edge_origin`]); `None` for one the assembly
    /// made. A piece of a split edge keeps its edge's.
    pub(crate) origin: Option<u64>,
}

impl EdgeB {
    /// The interval of a circle's or an ellipse's edge with each end that lies a hair off its
    /// frame's quarter lines put on the line, before the pcurves are made. The conic, its winding
    /// and its vertices stay the same.
    ///
    /// The edge's form is the quarters of the frame's grid its interval needs, so an end a hair
    /// past a quarter line adds a quarter of which the edge has only that hair: a pcurve cut to
    /// the interval ends in a span whose control points are one point to the kernel's check, or
    /// whose two knots are one knot to it. An offset of a quarter arc (a drafted extrusion's
    /// corner) and a vertex written to a file's digits both end there. An end a hair before the
    /// line starts or ends the interval inside a knot span, where the kernel's structured bound on
    /// the gap of the pcurves, which takes the curve's spans as they are, does not apply: each
    /// use's proof bisects (#17740: 0.3 to 0.5 s for each use instead of under 1 ms).
    ///
    /// An end is moved where the move is shorter than the check's pole tolerance (a longer piece
    /// is a span of its own), within what the edge's tolerances leave for a fit, and the vertex
    /// still holds the end. A whole turn's two ends move together or not at all.
    fn conic_ends_on_grid(&self, vertices: &[Vertex]) -> Option<[f64; 2]> {
        let radius = match &self.curve {
            BCurve::Circle { radius, .. } => *radius,
            BCurve::Ellipse { radii: [a, b], .. } => a.max(*b),
            _ => return None,
        };
        let Some((BCurve::RationalSpline { knots, .. }, _)) = &self.form else { return None };
        let [first, last] = self.vertices;
        let [lo, hi] = self.interval;
        let curve = CurveEval::new(&self.curve).ok()?;
        let pole_tolerance = solidcore::geom::tol::ZONE_TOL_3D / 10.0;
        let fit_budget = self.pcurve_tolerance.min(self.tolerance) / CHECKED_GAP_FACTOR;
        let quarter = |x: f64| (x / FRAC_PI_2).round() * FRAC_PI_2;
        let holds = |from: f64, to: f64, v: u32| {
            // The arc between the two, no longer than the largest radius times the angle, bounds
            // the end's displacement and the piece's control distances. The angle and the product
            // are rounded outward.
            let moved = (radius * (to - from).abs().next_up()).next_up();
            moved < pole_tolerance
                && moved <= fit_budget
                && curve
                    .point(to)
                    .zip(vertices.get(v as usize))
                    .is_some_and(|(p, vertex)| p.dist(Vec3::from(vertex.point)) <= vertex.tolerance / CHECKED_GAP_FACTOR)
        };
        // Five quadratic spans have two knots per interior join and three at each end.
        let (start, end) = if first == last && knots.len() == 14 {
            let rounding = 4.0 * f64::EPSILON * lo.abs().max(hi.abs()).max(TAU);
            let start = quarter(lo);
            if (hi - lo - TAU).abs() > rounding || !holds(lo, start, first) || !holds(hi, start + TAU, last) {
                return None;
            }
            (start, start + TAU)
        } else {
            let on = |x: f64, v: u32| Some(quarter(x)).filter(|q| holds(x, *q, v)).unwrap_or(x);
            (on(lo, first), on(hi, last))
        };
        // An arc shorter than the move, both its ends beside one line, stays as it is.
        ((start != lo || end != hi) && start < end).then_some([start, end])
    }
}

/// A face's bound: a closed chain of edge uses (each an edge and whether the loop runs along
/// it, from its start vertex to its end), or one vertex (a pole, or an apex).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bound {
    /// A closed chain of edge uses, in order.
    Edges(Vec<(u32, bool)>),
    /// One vertex.
    Vertex(u32),
}

#[derive(Clone)]
pub(crate) struct FaceB {
    /// What the reader names the face by in notes and refusals (`face #origin`), and what
    /// [`Solid::face_origin`] gives back.
    pub(crate) origin: u64,
    pub(crate) surface: BSurface,
    /// Relative to the surface's natural normal.
    pub(crate) loops: Vec<Bound>,
    /// The index in `loops` of the outer bound, if the reader marks one.
    pub(crate) outer: Option<usize>,
    /// The face's normal is the surface's natural normal.
    pub(crate) forward: bool,
    /// A round face's box on its label (`crate::kernel::form::extent`), once measured.
    pub(crate) extent: Option<[[f64; 2]; 2]>,
    /// The faces beside it settle which side of its loops the face is on
    /// ([`Assembly::settle_lunes`]): its box is that side's, not the nearest way round.
    pub(crate) sided: bool,
    /// The producer's own pcurves ([`Assembly::add_face_with_pcurves`]): the face's surface and
    /// edge loops as they were given, and each use's pcurve. Taken only while the surface and
    /// the loops are still those (a seam moved round a closed patch moves its parameters).
    pub(crate) given: Option<Given>,
    /// Its spline surface was closed on itself within the tolerance as the face was added
    /// (`crate::topology::closed_within`): the file's seam edges lie on the ends it had.
    pub(crate) closed: bool,
    /// Its surface where `closed`, closed one way at most (`crate::topology::closed_one_way`), and
    /// whether it was: what [`Assembly::finish`] reads the body with where it is refused with the
    /// ends made one.
    pub(crate) one_way: Option<Box<(BSurface, bool)>>,
}

/// A face's surface and edge loops as its producer gave them, and the producer's pcurve of each
/// use, where it holds one ([`Assembly::add_face_with_pcurves`]).
#[derive(Clone)]
pub(crate) struct Given {
    surface: BSurface,
    loops: Vec<Vec<(u32, bool)>>,
    pcurves: Vec<Vec<Option<Curve2>>>,
}

/// A surface whose record form depends on the face on it, given by its definition
/// ([`Assembly::swept_surface`]): in millimetres and radians.
#[derive(Clone, Debug, PartialEq)]
pub enum SweptSurface {
    /// `profile` moved along `direction` (a vector of any length but zero): the surface
    /// `profile(s) + t direction`. Its own normal is ∂profile × `direction`.
    LinearSweep {
        /// The profile, a record curve.
        profile: BCurve,
        /// The sweep's direction.
        direction: P3,
    },
    /// `profile` turned about the axis through `origin` along `axis` (any length but zero), the
    /// angle counter-clockwise about `axis`. Its own normal is ∂angle × ∂profile.
    Revolution {
        /// The profile, a record curve.
        profile: BCurve,
        /// A point on the axis.
        origin: P3,
        /// The axis's direction.
        axis: P3,
    },
    /// The record's circular cone (`Surface::Cone`): `radius` at the frame's origin, opening at
    /// `half_angle` along the frame's z. Its own normal is the record cone's.
    Cone {
        /// The cone's frame.
        frame: Frame,
        /// The radius at the frame's origin.
        radius: f64,
        /// The half angle.
        half_angle: f64,
    },
}

/// What one reading of the faces says of itself ([`Assembly::finish`]).
#[derive(Default)]
struct Reading {
    /// The file faces a refusal names (each whose pcurves failed, up to
    /// [`MAX_NAMED_FAILURES`], or the one the record check disagrees on).
    named: Vec<u64>,
    /// The file face a loop of no (u, v) area refuses.
    empty: Vec<u64>,
    /// Faces completed as the rest of a spindle torus's inner sheet that could be patches.
    completed: Vec<u64>,
    /// Those faces, and the ones read as patches, in shells whose volume has the wrong sign.
    inside_out: Vec<u64>,
}

/// Faces, edges and vertices being assembled into a record ([`Assembly::finish`]).
#[derive(Clone)]
pub struct Assembly<'t> {
    pub(crate) tol: f64,
    /// The tolerance the file states, when the solid is read at a finer one (`tol`) for edges
    /// shorter than it: a vertex's gap is covered up to it ([`vertex_cover`]). Else `tol`.
    pub(crate) stated: f64,
    /// Whether swept walls take closed forms looser than the tolerance ([`Self::loose_forms`]).
    pub(crate) loose_walls: bool,
    /// Makes the pcurves of uses that have no closed form; without it such a face is refused.
    pub(crate) trims: Option<&'t dyn Trims>,
    /// Bytes of the STEP text this assembly was read from, or zero when it was not.
    /// [`Self::finish`] sizes the item budget from it, so a hand-built assembly keeps the floor.
    pub(crate) source_bytes: u64,
    pub(crate) vertices: Vec<Vertex>,
    pub(crate) edges: Vec<EdgeB>,
    pub(crate) faces: Vec<FaceB>,
    /// Edges the reader found running against the direction its file gave them (noted).
    pub(crate) sense_mismatches: usize,
    /// Line edges whose vertices lie off their line, read as the segment between the vertices.
    pub(crate) lines_between_vertices: usize,
    /// Straight B-spline edges (control points on one line) whose vertices lie off their curve,
    /// read as the segment between the vertices, as a line edge is.
    pub(crate) straight_splines_between_vertices: usize,
    /// Straight B-spline edges that turn back on their line, read as the segment between their
    /// vertices.
    pub(crate) straight_splines_turned_back: usize,
    /// Splines that stop short of a vertex, carried on straight to it: each one's EDGE_CURVE and
    /// the gap closed (mm).
    pub(crate) carried: Vec<(u64, f64)>,
    /// Edges the file gives no curve, their curve traced where their two faces' surfaces meet.
    pub(crate) curves_rebuilt: usize,
    /// Edges (each its EDGE_CURVE) the file writes as the chord of the arc their two faces meet in,
    /// read as that arc.
    pub(crate) chords_rounded: Vec<u64>,
    /// Inner loops written running the way the outer loop runs, run the other way.
    pub(crate) inner_loops_turned: usize,
    /// Loops that touched another loop of their face at one vertex, made one loop with it
    /// (`touching::join`).
    pub(crate) loops_joined: usize,
    /// The faces whose loops touch and are left as written: each one's origin and the first
    /// vertex they touch at.
    pub(crate) loops_left_touching: Vec<(u64, P3)>,
    /// Spline patches continued past their knot range to their face's trims ([`extend`]).
    pub(crate) patches_extended: usize,
    /// Loops run along a side of a spline face the file wrote as one vertex, its tolerance raised.
    pub(crate) sides_in_vertices: usize,
    /// Faces on a closed spline patch whose seam was moved off them ([`reseam`]).
    pub(crate) reseamed: HashSet<usize>,
    /// Faces on a spindle torus's inner sheet, by origin, that are not to be read as the rest of
    /// the sheet: the second reading of [`Self::finish`].
    read_as_patch: Vec<u64>,
    /// Faces read as the rest of such a sheet whose loops would as well bound a patch turned
    /// over, by origin.
    completed_either_way: Vec<u64>,
    /// Edges added with their vertices at the other ends of their intervals, turned round
    /// ([`Assembly::add_edge`]).
    pub(crate) edges_turned: usize,
    /// Spline surfaces whose first and last control lines met within the tolerance, closed.
    pub(crate) splines_closed: usize,
    /// Sphere faces bounded by a vertex on them and the rims of their holes: completed as the
    /// outside of those ([`Assembly::complete_outsides`]), and given a seam ([`Assembly::add_seams`]).
    stated_outsides: usize,
    stated_seams: usize,
    seam_repair_beyond_tolerance: f64,
    /// Control points of spline curves and surfaces whose polygon turned back on itself within
    /// the tolerance, moved to take the turn out ([`crate::topology::unfolded_curve`],
    /// [`crate::topology::unfolded_surface`]).
    pub(crate) points_unfolded: usize,
    /// Sides of spline surfaces that collapsed to within the tolerance of a point, made exact
    /// poles ([`crate::topology::poles_within`]).
    pub(crate) poles_made_exact: usize,
    /// Edges whose tolerance was raised to cover the gap their curve has to a face's surface,
    /// each with its largest gap (mm).
    pub(crate) raised_edges: BTreeMap<u32, f64>,
    /// The farthest any edge lies from one of its faces' surfaces (mm): to the nearest point where
    /// that is in closed form ([`Assembly::measure_edges`]), and else as its pcurve has it, where that
    /// is more than the fit's slack.
    off_a_face: f64,
    /// Line edges whose LINE is held by points so far from the edge that a move would round the
    /// line into the edge's tolerance, held from the edge's own start instead ([`anchored_line`]).
    pub(crate) anchored_edges: HashSet<u32>,
    /// Whether [`Assembly::add_edge`] holds a far-held line from its edge's start
    /// ([`Assembly::anchoring_lines`]): the CADIR reader, which makes every pcurve after the edges
    /// are added. Off for a caller that gives pcurves on the edges' own parameters
    /// ([`Assembly::add_face_with_pcurves`]), which a line held anew would no longer match.
    anchor_lines: bool,
    /// Makes the faces' pcurves together ([`ahead`]); `None` makes them one by one.
    pub(crate) beside: Option<&'t dyn crate::topology::Beside>,
    /// The faces' pcurves made ahead ([`ahead`]).
    ahead: ahead::Ahead,
    /// Whether a cone face within a rounding of its cylinder is simplified to that
    /// cylinder (#33823): a file read from STEP is, a record read back keeps its stored surface
    /// ([`Assembly::cones_as_stored`]).
    pub(crate) cone_simplification: bool,
    /// Whether an edge's pcurve gap is proved over the whole edge where the kernel can
    /// ([`Assembly::raise_edges`]); off, it is measured at the samples only
    /// ([`Assembly::edge_gaps_at_samples`]).
    edge_gap_proof: bool,
    /// Most control points the pcurve of an edge that winds round its face's axis takes before
    /// the edge is split ([`Assembly::split_long_wound_edges`]).
    whole_wound_points: usize,
}

impl<'t> Assembly<'t> {
    /// An empty assembly at tolerance `tolerance` (mm): the record's, and every vertex's and
    /// edge's to start with. `trims` makes the pcurves that have no closed form; without it a
    /// face with such a use is refused.
    pub fn new(tolerance: f64, trims: Option<&'t dyn Trims>) -> Self {
        Assembly {
            tol: tolerance,
            stated: tolerance,
            loose_walls: false,
            trims,
            source_bytes: 0,
            vertices: Vec::new(),
            edges: Vec::new(),
            faces: Vec::new(),
            sense_mismatches: 0,
            lines_between_vertices: 0,
            straight_splines_between_vertices: 0,
            straight_splines_turned_back: 0,
            carried: Vec::new(),
            curves_rebuilt: 0,
            chords_rounded: Vec::new(),
            inner_loops_turned: 0,
            loops_joined: 0,
            loops_left_touching: Vec::new(),
            patches_extended: 0,
            sides_in_vertices: 0,
            reseamed: HashSet::new(),
            read_as_patch: Vec::new(),
            completed_either_way: Vec::new(),
            edges_turned: 0,
            splines_closed: 0,
            stated_outsides: 0,
            stated_seams: 0,
            seam_repair_beyond_tolerance: 0.0,
            points_unfolded: 0,
            poles_made_exact: 0,
            raised_edges: BTreeMap::new(),
            off_a_face: 0.0,
            anchored_edges: HashSet::new(),
            anchor_lines: false,
            beside: None,
            ahead: ahead::Ahead::default(),
            cone_simplification: true,
            edge_gap_proof: true,
            whole_wound_points: WOUND_PCURVE_PART,
        }
    }

    /// This assembly, holding each line edge whose LINE is held by points far from it from the
    /// edge's own start ([`anchored_line`], noted): for a file reader, whose pcurves are all made
    /// after its edges are added, on the parameters the edges have then.
    pub fn anchoring_lines(mut self) -> Self {
        self.anchor_lines = true;
        self
    }

    /// This assembly, keeping a cone face that is within a rounding of its cylinder as the
    /// cone it is stored as, instead of simplifying it to that cylinder: for a reader of
    /// records, whose stored surfaces read back as stored (#33823). A cone that is nearly a
    /// plane is still read as that plane.
    pub fn cones_as_stored(mut self) -> Self {
        self.cone_simplification = false;
        self
    }

    /// This assembly, with each edge's pcurve gap measured at the samples
    /// [`Self::raise_edges`] takes and not proved over all of it: for a reader of bodies a modeller wrote and
    /// checked already, as a drawing's are, which are read back each time it opens. The proof can
    /// take most of such a read where many edges lie on spline faces (#40448). The gap found is
    /// covered with the margin of any edge the kernel does not prove, so a pcurve that strays
    /// from its edge only between two samples keeps a tolerance that does not hold it (#17740).
    /// Only that proof is left out: a spline face of one loop of three or four edges along its
    /// patch's sides still has those edges' distance from the sides proved, before its pcurves
    /// are made.
    pub fn edge_gaps_at_samples(mut self) -> Self {
        self.edge_gap_proof = false;
        self
    }

    /// This assembly, splitting an edge that winds round its face's axis (a thread's helix) only
    /// when its pcurve there takes more than `points` control points, or more than a spline holds:
    /// for a reader whose edges have to come out one to one. A file reader splits past
    /// [`WOUND_PCURVE_PART`].
    pub fn wound_edges_whole_to(mut self, points: usize) -> Self {
        self.whole_wound_points = points.min(MAX_SPLINE_POINTS);
        self
    }

    /// The assembly's tolerance (mm).
    pub fn tolerance(&self) -> f64 {
        self.tol
    }

    /// Where vertex `v` is, if there is one.
    pub fn vertex_point(&self, v: u32) -> Option<P3> {
        self.vertices.get(v as usize).map(|x| x.point)
    }

    /// A vertex at `point`, its index.
    pub fn add_vertex(&mut self, point: P3) -> R<u32> {
        let i = index(self.vertices.len())?;
        self.vertices.push(Vertex { point, tolerance: self.tol });
        Ok(i)
    }

    /// An edge between vertices `ends` on `curve` over `interval` (min to max), its index and
    /// whether it runs from `ends[0]` (at the interval's start) to `ends[1]`. The way round
    /// whose vertices lie nearer the curve's points at the interval's ends is taken, so an edge
    /// whose producer wrote it the other way round is turned (noted); each vertex then gets its
    /// gap (with margin) as its tolerance, and one too far off refuses the edge, named
    /// `edge #origin`.
    ///
    /// Refused where it runs more than once round a closed conic, as in a record
    /// ([`brep::check_interval`]).
    pub fn add_edge(&mut self, origin: u64, curve: BCurve, interval: [f64; 2], ends: [u32; 2]) -> R<(u32, bool)> {
        // An end beside a spline's knots and an edge of no length are left to the record's own check.
        if matches!(curve.natural(), brep::Natural::Periodic) && interval[0] < interval[1] {
            brep::check_interval(&interval, brep::Natural::Periodic).map_err(|e| format!("edge #{origin}: {e}"))?;
        }
        // A control polygon that turns back on itself within the tolerance is a wiggle of the
        // file's, taken out before anything is measured on the curve.
        let curve = match crate::topology::unfolded_curve(&curve, self.tol) {
            Some((unfolded, moved)) => {
                self.points_unfolded += moved;
                unfolded
            }
            None => curve,
        };
        // A line held by points far from the edge is held from the edge's start, before anything
        // is measured on it: the record's own rounding of the far points would otherwise grow
        // into the edge each time the body is moved.
        let anchored = if self.anchor_lines { anchored_line(&curve, interval, self.tol) } else { None };
        let held_anew = anchored.is_some();
        let (curve, interval) = anchored.unwrap_or((curve, interval));
        let eval = CurveEval::new(&curve).map_err(|m| format!("edge #{origin}: {m}"))?;
        let mut at = [Vec3::new(0.0, 0.0, 0.0); 2];
        for (slot, t) in at.iter_mut().zip(interval) {
            *slot = eval.point(t).ok_or_else(|| format!("edge #{origin}: no point at {t}"))?;
        }
        let [a, z] = [v3(self.point(ends[0])?), v3(self.point(ends[1])?)];
        let with = at[0].dist(a).max(at[1].dist(z));
        let against = at[0].dist(z).max(at[1].dist(a));
        // Not a number is no nearer either way round: the edge is taken as written.
        let along = !(against < with);
        let vertices = if along { ends } else { [ends[1], ends[0]] };
        if !along {
            self.edges_turned += 1;
        }
        for (t, v) in at.into_iter().zip(vertices) {
            let p = v3(self.point(v)?);
            self.raise_vertex(v, t.dist(p), origin)?;
        }
        let i = index(self.edges.len())?;
        if held_anew {
            self.anchored_edges.insert(i);
        }
        self.edges.push(EdgeB {
            curve,
            interval,
            vertices,
            tolerance: self.tol,
            pcurve_tolerance: self.pcurve_tolerance(),
            form: None,
            origin: Some(origin),
        });
        Ok((i, along))
    }

    /// A sphere face bounded by vertex loops alone, each at one of its poles (a face of a closed
    /// surface bounded by vertices is all of the surface): the whole sphere, its loop a meridian
    /// from the south pole to the north and back, which [`Assembly::complete_slits`] keeps as its
    /// seam. The sphere is about `origin`, `axis` its north, `reference` its meridian's plane. A
    /// vertex bound away from either pole is refused.
    pub(crate) fn whole_sphere(&mut self, origin: P3, axis: P3, reference: P3, radius: f64, loops: &[Bound]) -> R<Vec<Bound>> {
        let (o, z, x) = (v3(origin), v3(axis), v3(reference));
        let frame = Frame { origin, x_axis: [x.x, x.y, x.z], y_axis: [z.x, z.y, z.z] };
        let half = FRAC_PI_2;
        self.seam_between([o - z * radius, o + z * radius], BCurve::Circle { frame, radius }, [-half, half], loops)
    }

    /// A spline face bounded by vertex loops alone (#8269), or with no explicit bounds
    /// (#35356), may represent the whole surface. Open CASCADE writes an ellipsoid with
    /// the surface closed on itself in u, each of its v sides drawn to a pole, and each
    /// vertex at one of the poles. The same construction applies with u and v exchanged.
    ///
    /// For a surface closed in one direction, the loop follows the first control line
    /// from one pole to the other and back, as a sphere's meridian ([`Assembly::whole_sphere`]).
    ///
    /// The surface is clamped ([`spline_surface`]), so its boundary control lines define
    /// exact isocurves. Closure requires corresponding control points to coincide within
    /// tolerance and their weights to differ by one common factor. A pole requires all
    /// control points along its side to lie within tolerance of one point. The two poles
    /// must be distinct, and any supplied vertex loops must lie at those poles.
    ///
    /// Construct the seam in the original parameter frame to preserve the face's normal.
    pub(crate) fn whole_spline(&mut self, surface: &BSurface, loops: &[Bound]) -> R<(Vec<Bound>, Option<BSurface>)> {
        let unsupported_here = || unsupported("a face without an edge loop");
        let (u_knots, v_knots, rows) = match surface {
            BSurface::Spline { u_knots, v_knots, points } => {
                (u_knots, v_knots, points.iter().map(|row| row.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()).collect())
            }
            BSurface::RationalSpline { u_knots, v_knots, homogeneous } => (u_knots, v_knots, homogeneous.clone()),
            _ => return Err(unsupported_here()),
        };
        let point = |h: &[f64; 4]| (h[3] > 0.0).then(|| v3([h[0] / h[3], h[1] / h[3], h[2] / h[3]]));
        let (Some(first), Some(last)) = (rows.first(), rows.last()) else { return Err(unsupported_here()) };
        if rows.len() < 2 || first.len() < 2 || rows.iter().any(|row| row.len() != first.len()) {
            return Err(unsupported_here());
        }
        let column = |j| rows.iter().map(|row| row.get(j).copied()).collect::<Option<Vec<_>>>().ok_or_else(unsupported_here);
        let left = column(0)?;
        let right = column(first.len().checked_sub(1).ok_or_else(unsupported_here)?)?;
        let tol = self.tol;
        // Equal rational boundary curves can have weights differing by a common factor.
        let compatible = |a: &[[f64; 4]], b: &[[f64; 4]]| {
            let (Some(p), Some(q)) = (a.first(), b.first()) else { return false };
            let ratio = q[3] / p[3];
            ratio.is_finite()
                && ratio > 0.0
                && a.iter().zip(b).all(|(x, y)| {
                    let r = y[3] / x[3];
                    r > 0.0 && (r - ratio).abs() <= 1e-9 * ratio && point(x).zip(point(y)).is_some_and(|(p, q)| p.dist(q) <= tol)
                })
        };
        let pole = |line: &[[f64; 4]]| {
            let p = point(line.first()?)?;
            line.iter().all(|h| point(h).is_some_and(|q| q.dist(p) <= tol)).then_some(p)
        };
        let seam = |d, a: &[[f64; 4]], b: &[[f64; 4]], count| {
            if count < 3 {
                return None;
            }
            if solidcore_nurbs::plan::uv::same_rational_boundary(a.iter(), b.iter(), tol) {
                return Some(None);
            }
            crate::topology::close_spline_within(surface, tol, (d, compatible(a, b))).map(Some)
        };
        let (direction, sides, line, knots, repaired) = match (seam(0, first, last, rows.len()), seam(1, &left, &right, first.len())) {
            (Some(repaired), None) => (0, [left.as_slice(), right.as_slice()], first.as_slice(), v_knots, repaired),
            (None, Some(repaired)) => (1, [first.as_slice(), last.as_slice()], left.as_slice(), u_knots, repaired),
            _ => return Err(unsupported_here()),
        };
        let [a, b] = sides;
        pole(a).ok_or_else(unsupported_here)?;
        pole(b).ok_or_else(unsupported_here)?;
        let seam_line = |rows: &[Vec<[f64; 4]>]| -> Option<Vec<[f64; 4]>> {
            if direction == 0 { rows.first().cloned() } else { rows.iter().map(|row| row.first().copied()).collect() }
        };
        let line = match repaired.as_ref().map(|(surface, _)| surface) {
            Some(BSurface::RationalSpline { homogeneous, .. }) => seam_line(homogeneous).ok_or_else(unsupported_here)?,
            Some(BSurface::Spline { points, .. }) => {
                let rows = points.iter().map(|row| row.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()).collect::<Vec<_>>();
                seam_line(&rows).ok_or_else(unsupported_here)?
            }
            _ => line.to_vec(),
        };
        let ends = || Some([point(line.first()?)?, point(line.last()?)?]);
        let poles = ends().ok_or_else(unsupported_here)?;
        if !(poles[0].dist(poles[1]) > tol) {
            return Err(unsupported_here());
        }
        // spline_surface clamps both directions, so the boundary is an exact isocurve.
        let degree = knots.len().checked_sub(line.len() + 1).ok_or_else(unsupported_here)?;
        let interval = match (knots.get(degree), knots.get(line.len())) {
            (Some(&lo), Some(&hi)) if lo < hi => [lo, hi],
            _ => return Err(unsupported_here()),
        };
        let curve = match surface {
            BSurface::Spline { .. } => BCurve::Spline { knots: knots.clone(), points: line.iter().map(|h| [h[0], h[1], h[2]]).collect() },
            _ => BCurve::RationalSpline { knots: knots.clone(), homogeneous: line },
        };
        let bounds = self.seam_between(poles, curve, interval, loops)?;
        if let Some((surface, movement)) = repaired {
            if movement > tol {
                self.seam_repair_beyond_tolerance = self.seam_repair_beyond_tolerance.max(movement);
            } else {
                self.splines_closed += 1;
            }
            Ok((bounds, Some(surface)))
        } else {
            Ok((bounds, None))
        }
    }

    /// The loop of a whole closed surface bounded by vertices at its `poles`: one edge on `curve`
    /// over `interval` from the first pole to the second, used both ways (its seam). Each vertex
    /// bound must lie at a pole; a pole no bound names gets a vertex of its own.
    fn seam_between(&mut self, poles: [Vec3; 2], curve: BCurve, interval: [f64; 2], loops: &[Bound]) -> R<Vec<Bound>> {
        let unsupported_here = || unsupported("a face without an edge loop");
        let mut at = [None, None];
        for l in loops {
            let Bound::Vertex(v) = l else { return Err(unsupported_here()) };
            let p = v3(self.point(*v)?);
            let tol = self.vertices.get(*v as usize).map_or(self.tol, |x| x.tolerance.max(self.tol));
            let k = poles.iter().position(|q| q.dist(p) <= tol).ok_or_else(unsupported_here)?;
            if let Some(slot) = at.get_mut(k) {
                *slot = Some(*v);
            }
        }
        let mut ends = [0u32; 2];
        for ((end, found), pole) in ends.iter_mut().zip(at).zip(poles) {
            *end = match found {
                Some(v) => v,
                None => self.add_vertex([pole.x, pole.y, pole.z])?,
            };
        }
        let e = index(self.edges.len())?;
        self.edges.push(EdgeB {
            curve,
            interval,
            vertices: ends,
            tolerance: self.tol,
            pcurve_tolerance: self.pcurve_tolerance(),
            form: None,
            origin: None,
        });
        Ok(vec![Bound::Edges(vec![(e, true), (e, false)])])
    }

    /// An edge between vertices `ends` on `curve` where the producer gives no interval: the
    /// interval is where the vertices lie on the curve (the whole of a closed curve when both
    /// ends are one vertex or one point), the edge running from `ends[0]` along the curve, as a
    /// STEP edge is read. Then as [`Assembly::add_edge`].
    pub fn add_edge_on(&mut self, origin: u64, curve: BCurve, ends: [u32; 2]) -> R<(u32, bool)> {
        let (ps, pe) = (self.point(ends[0])?, self.point(ends[1])?);
        let closed = ends[0] == ends[1];
        let full = closed || ps == pe;
        let (curve, interval, with) =
            crate::topology::record_edge(curve, ps, pe, closed, full, self.tol).map_err(|m| format!("edge #{origin}: {m}"))?;
        let (e, along) = self.add_edge(origin, curve, interval, if with { ends } else { [ends[1], ends[0]] })?;
        Ok((e, along == with))
    }

    /// A face on `surface` bounded by `bounds`, its index. Each bound is relative to the
    /// surface's natural normal; `outer` is the outer bound's index in `bounds` when the reader
    /// knows it (the pcurves decide otherwise, [`Assembly::finish`]); `forward` says the face's
    /// side is the natural normal. A spline surface whose first and last control lines meet
    /// within the tolerance is closed on itself (noted), a side that closes to a point within it is
    /// made an exact pole (noted), and a control net that turns back on itself within it is
    /// unfolded (noted). `origin` names the face.
    pub fn add_face(&mut self, origin: u64, surface: BSurface, bounds: Vec<Bound>, outer: Option<usize>, forward: bool) -> R<u32> {
        // A sphere bounded by its poles alone is the whole sphere, with a meridian for its seam.
        let bounds = match &surface {
            BSurface::Sphere { frame, radius } if !bounds.iter().any(|b| matches!(b, Bound::Edges(_))) => {
                let (x, y) = (v3(frame.x_axis), v3(frame.y_axis));
                let z = x.cross(y);
                self.whole_sphere(frame.origin, [z.x, z.y, z.z], frame.x_axis, *radius, &bounds)?
            }
            _ => bounds,
        };
        let mut one_way = None;
        let mut surface = match crate::topology::closed_within(&surface, self.tol) {
            Some(closed) => {
                // Ends the evaluator took as one already are no change to tell of.
                let periods = |s: &BSurface| SurfaceEval::new(s).ok().map(|e| e.domain().period);
                if periods(&surface) != periods(&closed) {
                    self.splines_closed += 1;
                }
                let once = crate::topology::closed_one_way(&surface, self.tol);
                let was = once.is_some();
                one_way = Some(Box::new((once.unwrap_or(surface), was)));
                closed
            }
            None => surface,
        };
        // A side only close to a point is an exact pole before anything is measured on it.
        let corners: Vec<Vec3> = bounds
            .iter()
            .flat_map(|b| match b {
                Bound::Edges(es) => es.iter().filter_map(|(e, _)| self.edges.get(*e as usize)).flat_map(|e| e.vertices).collect::<Vec<u32>>(),
                Bound::Vertex(v) => vec![*v],
            })
            .filter_map(|v| self.vertices.get(v as usize).map(|p| v3(p.point)))
            .collect();
        if let Some((poled, sides)) = crate::topology::poles_within(&surface, self.tol, &corners) {
            self.poles_made_exact += sides;
            surface = poled;
        }
        if let Some(before) = &mut one_way
            && let Some((poled, _)) = crate::topology::poles_within(&before.0, self.tol, &corners)
        {
            before.0 = poled;
        }
        // A control net that turns back on itself within the tolerance is unfolded.
        if let Some((unfolded, moved)) = crate::topology::unfolded_surface(&surface, self.tol) {
            self.points_unfolded += moved;
            surface = unfolded;
        }
        if let Some(before) = &mut one_way
            && let Some((unfolded, _)) = crate::topology::unfolded_surface(&before.0, self.tol)
        {
            before.0 = unfolded;
        }
        // A face that has the sphere's own seam, beside a hole's rim or a point it touches something
        // at, keeps the axis that seam is a meridian of (#31933).
        if bounds.len() == 2
            && !bounds.iter().any(|b| matches!(b, Bound::Edges(es) if seam_only(es)))
            && let BSurface::Sphere { frame, .. } = &mut surface
        {
            let edges: Vec<&EdgeB> = bounds
                .iter()
                .filter_map(|b| match b {
                    Bound::Edges(es) => Some(es),
                    Bound::Vertex(_) => None,
                })
                .flatten()
                .filter_map(|(e, _)| self.edges.get(*e as usize))
                .collect();
            if let Some(EdgeB { curve: BCurve::Circle { frame: rim, .. }, .. }) = edges.first() {
                // Coaxial circular bounds are latitudes of the same sphere. Put its poles
                // on their axis so an arbitrary placement cannot put a pole on a rim.
                let aligned = Frame { origin: frame.origin, ..rim.clone() };
                if edges.iter().all(|e| crate::kernel::form::on_frame(&e.curve, e.interval, &aligned, self.tol).is_some()) {
                    *frame = aligned;
                }
            }
        }
        let i = index(self.faces.len())?;
        let closed = one_way.is_some();
        self.faces.push(FaceB { origin, surface, loops: bounds, outer, forward, extent: None, sided: false, given: None, closed, one_way });
        Ok(i)
    }

    /// [`Assembly::add_face`], with the producer's pcurves of its uses: `pcurves` has one list
    /// for each edge bound, in the order of `bounds`, and in it one entry for each use, in the
    /// bound's order: the use's pcurve as a record use's is (on the edge's interval, running
    /// min → max) in `surface`'s own (u, v), or `None` where the producer has none. A use with a
    /// closed form keeps it; one without takes the given pcurve, in place of one fitted to its
    /// edge. A face on a surface that has its own NURBS form in the record (a cylinder, cone,
    /// sphere, torus or revolution) has every pcurve on that form, so none given is used; nor is
    /// one of an edge on a conic, whose pcurves run in its NURBS form's parameter, one on a bound
    /// the assembly joins, splits or turns, or one on a surface the assembly re-parametrises (a
    /// closed patch whose seam it moves). The record's check of the finished
    /// body holds them to their edges, as it holds every pcurve.
    pub fn add_face_with_pcurves(
        &mut self,
        origin: u64,
        surface: BSurface,
        bounds: Vec<Bound>,
        outer: Option<usize>,
        forward: bool,
        pcurves: Vec<Vec<Option<Curve2>>>,
    ) -> R<u32> {
        let loops: Vec<Vec<(u32, bool)>> = bounds
            .iter()
            .filter_map(|b| match b {
                Bound::Edges(es) => Some(es.clone()),
                Bound::Vertex(_) => None,
            })
            .collect();
        if loops.len() != pcurves.len() || loops.iter().zip(&pcurves).any(|(l, p)| l.len() != p.len()) {
            return Err(format!("face #{origin}: its pcurves are not one for each use of its bounds"));
        }
        // A pcurve given on an edge whose line was held anew is on the parameter the edge had.
        if loops.iter().zip(&pcurves).any(|(l, p)| l.iter().zip(p).any(|((e, _), c)| c.is_some() && self.anchored_edges.contains(e))) {
            return Err(format!("face #{origin}: a pcurve given on an edge whose line was held from its own start"));
        }
        let f = self.add_face(origin, surface, bounds, outer, forward)?;
        if let Some(face) = self.faces.get_mut(f as usize) {
            face.given = Some(Given { surface: face.surface.clone(), loops, pcurves });
        }
        Ok(f)
    }
    /// Points along a face's bounds (each edge at nine points, and its vertex bounds), along the
    /// edges its bounds use twice (its seams), each edge bound walked as it runs, and each
    /// boundary edge's curve with its parameter range: where the face lies on a surface whose
    /// record form depends on it ([`Assembly::swept_surface`]), whose heights a sample cannot
    /// bound between samples.
    pub(crate) fn extent(&self, loops: &[Bound]) -> R<Extent> {
        let mut ext = Extent::default();
        let mut count: HashMap<u32, usize> = HashMap::new();
        for l in loops {
            match l {
                Bound::Edges(es) => {
                    let mut walk = Vec::new();
                    for &(e, forward) in es {
                        *count.entry(e).or_default() += 1;
                        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                        let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                        let [lo, hi] = edge.interval;
                        let steps: u32 = if matches!(edge.curve, BCurve::Line { .. }) { 8 } else { 32 };
                        for k in 0..steps {
                            let s = f64::from(k) / f64::from(steps);
                            walk.push(c.point(if forward { lo + (hi - lo) * s } else { hi - (hi - lo) * s }).ok_or("edge point")?);
                        }
                    }
                    if let Some(&p) = walk.first() {
                        walk.push(p);
                    }
                    ext.walks.push(walk);
                }
                Bound::Vertex(v) => ext.points.push(v3(self.point(*v)?)),
            }
        }
        let mut edges: Vec<u32> = count.keys().copied().collect();
        edges.sort_unstable();
        for e in edges {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let [lo, hi] = edge.interval;
            ext.curves.push((edge.curve.clone(), edge.interval));
            for k in 0..=8 {
                let p = c.point(lo + (hi - lo) * f64::from(k) / 8.0).ok_or("edge point")?;
                ext.points.push(p);
                if count.get(&e).is_some_and(|n| *n > 1) {
                    ext.seam.push(p);
                }
            }
        }
        Ok(ext)
    }

    /// The record surface of a surface whose record form depends on the face it bounds
    /// ([`SweptSurface`]), for a face with `bounds` (the edges and vertices already added, the
    /// bounds as the reader has them, either way round), and whether its natural normal is
    /// opposite the definition's own (stated on each kind). The reader then adds the face on it
    /// ([`Assembly::add_face`]) with its bounds and side relative to that natural normal. A
    /// sweep or revolution's profile is bounded where the face's boundary needs it, and a cone
    /// that stays within the tolerance of the plane across its axis over the boundary is that
    /// plane. The STEP reader reads its swept surfaces and cones by the same code.
    pub fn swept_surface(&self, surface: &SweptSurface, bounds: &[Bound]) -> R<(BSurface, bool)> {
        crate::topology::swept::map_neutral(surface, &self.extent(bounds)?, self.tol, self.cone_simplification)
    }

    pub(crate) fn point(&self, v: u32) -> R<P3> {
        self.vertices.get(v as usize).map(|v| v.point).ok_or_else(|| "vertex reference".to_string())
    }

    /// A vertex `gap` mm from where its edge's curve puts it: refused if no tolerance a vertex may
    /// have ([`MAX_TOLERANCE`]) covers the gap, else its tolerance does.
    pub(crate) fn raise_vertex(&mut self, v: u32, gap: f64, edge: u64) -> R<()> {
        if !(gap <= MAX_TOLERANCE) {
            return Err(format!("edge #{edge}: a vertex lies {gap} mm off its curve"));
        }
        if let Some(x) = self.vertices.get_mut(v as usize) {
            x.tolerance = x.tolerance.max(vertex_cover(gap, self.stated));
        }
        Ok(())
    }

    /// An edge's curve as the file has it may lie off a face's surface by more than the file's
    /// uncertainty states (a B-spline edge whose control points stand 9 µm off its plane, in a
    /// file that states 10 µm, gets no closed-form pcurve, which is checked within half that).
    /// On a surface whose nearest point is in closed form (a plane, cylinder, cone, sphere or
    /// torus) the edge's distance from it is measured along the edge before its pcurve is made,
    /// and the edge's tolerance covers it. A spline face's gaps are measured on the pcurves its
    /// kernel makes (`raise_edges`): an iterative nearest point may settle elsewhere on it.
    ///
    /// `form_box` is the face's box on its NURBS form where it has one (`form::surface_within`).
    /// The form ends on a quarter line its boundary runs past by up to the file's tolerance, so
    /// an edge that runs past lies off the face as the record keeps it (the label over the
    /// form's box) by more than off the label: that gap is measured too, to the label's point at
    /// the nearest parameters in the box, and the edge's pcurve tolerance covers it, as it covers
    /// a gap to the label ([`Self::cover_edge`]), up to the file's tolerance: the form ends short
    /// of the boundary by no more than that, and pcurves are never made looser than the file
    /// states. Its closed-form pcurve then has its ends put in the box, which the pcurves'
    /// construction asks for; the record's tolerances cover the move as before (`onto_form`,
    /// `raise_edges`).
    fn measure_edges(&mut self, surface: &BSurface, edge_loops: &[Vec<(u32, bool)>], form_box: Option<[[f64; 2]; 2]>, loop_count: usize) -> R<()> {
        // Only where the nearest point is in closed form: on a spline the search may settle on
        // another part of the surface, or on its boundary for a point a hair past it, and report a
        // gap the edge does not have (2.9 mm on Poppy Humanoid's leg shells, whose edges lie within
        // 0.003 mm), widening tolerances past what SMLib takes. A spline face's gaps are measured
        // on the pcurves its kernel makes (`raise_edges`).
        if matches!(surface, BSurface::Spline { .. } | BSurface::RationalSpline { .. }) {
            return self.measure_boundary_edges(surface, edge_loops, form_box, loop_count);
        }
        if !nearest_in_closed_form(surface) {
            return Ok(());
        }
        let on = SurfaceEval::new(surface).map_err(|m| m.to_string())?;
        let starts = crate::kernel::Starts::default();
        let period = on.domain().period;
        // The form's box in the label's angles, along the directions that are angles (a cylinder's
        // or cone's height is the form's own parameter, and its form does not end short of it,
        // but on a cone's apex where the domain ends within the tolerance of it).
        let angular = match surface {
            BSurface::Cylinder { .. } | BSurface::Cone { .. } => [true, false],
            BSurface::Sphere { .. } | BSurface::Torus { .. } => [true, true],
            _ => [false, false],
        };
        let bounds = form_box.map(|d| {
            [0, 1].map(|k| match (angular.get(k), d.get(k)) {
                (Some(true), Some(&[a, b])) => Some([crate::kernel::form::angle(a), crate::kernel::form::angle(b)]),
                _ => None,
            })
        });
        // `q` moved to the nearest parameters in the box, where it lies past it.
        let in_box = |q: [f64; 2]| -> Option<[f64; 2]> {
            let bounds = bounds.as_ref()?;
            let mut c = q;
            let mut moved = false;
            for ((x, range), p) in c.iter_mut().zip(bounds).zip(period) {
                let Some([lo, hi]) = *range else { continue };
                let y = crate::kernel::unwrap(*x, 0.5 * (lo + hi), p);
                let z = if y < lo {
                    lo
                } else if y > hi {
                    hi
                } else {
                    y
                };
                if z != y {
                    (*x, moved) = (z, true);
                }
            }
            moved.then_some(c)
        };
        for l in edge_loops {
            for &(e, _) in l {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let (curve, [t0, t1]) = match &edge.form {
                    Some((c, i)) => (c, *i),
                    None => (&edge.curve, edge.interval),
                };
                let eval = CurveEval::new(curve).map_err(|m| m.to_string())?;
                let (mut gap, mut off_form) = (0.0f64, 0.0f64);
                for t in gap_samples(curve, [t0, t1], matches!(surface, BSurface::Plane { .. } | BSurface::PlaneThrough { .. })) {
                    let Some(p) = eval.point(t) else { continue };
                    // A point with no nearest point is the pcurves' to refuse, with why.
                    let Some(q) = on.project_with(&starts, p, None, f64::INFINITY) else { continue };
                    let Some(s) = on.point(q) else { continue };
                    gap = gap.max(s.dist(p));
                    if let Some(s) = in_box(q).and_then(|c| on.point(c)) {
                        off_form = off_form.max(s.dist(p));
                    }
                }
                self.cover_edge(e, gap, pcurve::SURFACE_GAP_MARGIN * gap)?;
                self.off_a_face = self.off_a_face.max(gap);
                let allowance = (pcurve::SURFACE_GAP_MARGIN * off_form).min(self.tol);
                if let Some(x) = self.edges.get_mut(e as usize) {
                    x.pcurve_tolerance = x.pcurve_tolerance.max(allowance);
                }
            }
        }
        Ok(())
    }

    /// A face that is a whole polynomial spline patch holds, on each of its four edges, the bound a
    /// proof puts on that edge's distance from the patch's boundary curve it runs along
    /// ([`pcurve::boundary_covers`]), before the pcurves are asked for: the pcurve is then the
    /// straight line along the boundary, whatever the few micrometres the file's edge stands off
    /// it, with no kernel in between. The face is asked as a whole, once: only a face of exactly
    /// one loop of four uses (`loop_count` counts every loop of the face, vertex loops too),
    /// whose edges are four, on the patch's four sides, each taken as the line at the tolerance
    /// the raise gives, and (where `domain` is known) whose box is the patch's, is raised, so no
    /// edge is held wider for a pcurve the kernel makes, nor for a trimmed face's. Nothing else is
    /// measured on a spline (see [`Self::measure_edges`]); a face the proof does not cover is left
    /// as it is, and its pcurves are made as they were.
    ///
    /// The honest limit: with no `domain` supplied, a face of four uses on the four natural sides
    /// is read as the whole patch, and a sliver face whose trim lies within the proof's cap of a
    /// natural side cannot be told apart from an exporter's rounding.
    fn measure_boundary_edges(
        &mut self,
        surface: &BSurface,
        edge_loops: &[Vec<(u32, bool)>],
        domain: Option<[[f64; 2]; 2]>,
        loop_count: usize,
    ) -> R<()> {
        if loop_count != 1 || edge_loops.len() != 1 || !matches!(edge_loops.first().map(Vec::len), Some(3 | 4)) {
            return Ok(());
        }
        // A face whose edges the closed forms already take at the tolerance in force is read as it
        // always was, nothing raised: the proof is for the faces they decline.
        let fit = self.pcurve_tolerance();
        let already = pcurve::exact_pcurves(surface, &uses_of(&self.edges, edge_loops, None)?, fit, domain);
        if matches!(&already, Ok(l) if l.iter().flatten().all(Option::is_some)) {
            return Ok(());
        }
        // As `exact_pcurves` takes it: within the larger of the face's and the edge's.
        let mut uses = uses_of(&self.edges, edge_loops, None)?;
        for u in uses.iter_mut().flatten() {
            u.tolerance = self.tol.max(u.tolerance);
        }
        let Some(uses) = uses.first() else { return Ok(()) };
        let gaps = match pcurve::boundary_covers(surface, uses, domain, pcurve::SURFACE_GAP_MARGIN, MAX_TOLERANCE) {
            Ok(Some(gaps)) => gaps,
            _ => return Ok(()),
        };
        let edges: Vec<u32> = uses.iter().map(|u| u.edge).collect();
        for (e, gap) in edges.into_iter().zip(gaps) {
            self.cover_edge(e, gap, pcurve::SURFACE_GAP_MARGIN * gap)?;
        }
        Ok(())
    }

    /// The closed forms of the lines, circles and ellipses among the uses `exact` has none for, on
    /// the swept wall `surface` ([`is_swept_wall`]), each taken at the first of a few tolerances
    /// that finds it; whether there was one.
    ///
    /// On a cylinder an edge's distance from the surface is measured first and its tolerance
    /// covers it ([`Self::measure_edges`]); a swept wall is a spline, where nothing was. A file
    /// that rounds its coordinates coarser than the uncertainty it states then left the wall's
    /// seam without a closed form, and the kernel's trim of it met the seam's other side or ended
    /// farther off its edge than the edge's tolerance: the wall was left out (#8721). Only the seam
    /// and an edge that lies off the wall are taken so: one on it has an exact trim, which may lie
    /// beside a closed form.
    fn loose_forms(&self, surface: &BSurface, edge_loops: &[Vec<(u32, bool)>], exact: &mut [Vec<Option<Curve2>>]) -> R<bool> {
        let on = SurfaceEval::new(surface).map_err(|m| m.to_string())?;
        let mut uses_by_edge: BTreeMap<u32, usize> = BTreeMap::new();
        for &(e, _) in edge_loops.iter().flatten() {
            *uses_by_edge.entry(e).or_default() += 1;
        }
        let mut loose: BTreeMap<u32, bool> = BTreeMap::new();
        for (pcs, es) in exact.iter().zip(edge_loops) {
            for (_, &(e, _)) in pcs.iter().zip(es).filter(|(pc, _)| pc.is_none()) {
                if let std::collections::btree_map::Entry::Vacant(slot) = loose.entry(e) {
                    let seam = uses_by_edge.get(&e).is_some_and(|n| *n > 1);
                    slot.insert(self.is_loose(e, seam, &on)?);
                }
            }
        }
        let simple = |e: u32| loose.get(&e).is_some_and(|x| *x);
        let mut found = false;
        for step in 1..=LOOSE_FORM_STEPS {
            let wanted = exact.iter().zip(edge_loops).any(|(pcs, es)| pcs.iter().zip(es).any(|(pc, &(e, _))| pc.is_none() && simple(e)));
            if !wanted {
                break;
            }
            let at = (self.pcurve_tolerance() * f64::from(1u32 << step)).min(MAX_TOLERANCE);
            let mut uses = uses_of(&self.edges, edge_loops, None)?;
            for u in uses.iter_mut().flatten() {
                u.tolerance = u.tolerance.max(at);
            }
            let made = pcurve::exact_pcurves(surface, &uses, self.pcurve_tolerance(), None).map_err(|e| e.to_string())?;
            for ((pcs, made), es) in exact.iter_mut().zip(made).zip(edge_loops) {
                for ((pc, made), &(e, _)) in pcs.iter_mut().zip(made).zip(es) {
                    if pc.is_none() && made.is_some() && simple(e) {
                        *pc = made;
                        found = true;
                    }
                }
            }
        }
        Ok(found)
    }

    /// Whether edge `e` is a line, circle or ellipse that is its face's `seam` or lies off the face's
    /// surface `on` by over half the tolerance.
    fn is_loose(&self, e: u32, seam: bool, on: &SurfaceEval) -> R<bool> {
        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
        if !matches!(edge.curve, BCurve::Line { .. } | BCurve::Circle { .. } | BCurve::Ellipse { .. }) {
            return Ok(false);
        }
        if seam {
            return Ok(true);
        }
        let curve = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
        let near = |p: Vec3| on.project(p, None, f64::INFINITY).and_then(|q| on.point(q)).map_or(0.0, |q| q.dist(p));
        let off = gap_samples(&edge.curve, edge.interval, false).into_iter().filter_map(|t| curve.point(t)).map(near).fold(0.0, f64::max);
        Ok(off > 0.5 * self.pcurve_tolerance())
    }

    /// Edge `e`'s tolerance is at least `cover`, what its `gap` needs: refused if far off.
    fn cover_edge(&mut self, e: u32, gap: f64, cover: f64) -> R<()> {
        let Some(x) = self.edges.get_mut(e as usize) else { return Err("edge reference".into()) };
        // A real gap must be covered even when it is smaller than the file's uncertainty.
        x.pcurve_tolerance = x.pcurve_tolerance.max(cover);
        if let Some(largest) = self.raised_edges.get_mut(&e) {
            *largest = largest.max(gap);
        }
        if cover <= x.tolerance {
            return Ok(());
        }
        if !(cover <= MAX_TOLERANCE) {
            return Err(format!("an edge lies {gap} mm off the face's surface"));
        }
        x.tolerance = cover;
        let (tolerance, ends) = (x.tolerance, x.vertices);
        self.raised_edges.entry(e).or_insert(gap);
        // A vertex's tolerance covers every edge that meets it, as in any tolerant record.
        for v in ends {
            if let Some(vx) = self.vertices.get_mut(v as usize) {
                vx.tolerance = vx.tolerance.max(tolerance);
            }
        }
        Ok(())
    }

    /// The body's tolerance: the file's, or a little more where an edge lies so far off its face
    /// that the check takes it as read and refuses it once the kernel attaches a trim, which
    /// raises it ([`TRIMMED_GAP_FACTOR`]; tangency-labs/solidcraft#38418). That is from a quarter to
    /// a third of `LARGE_SMALL_SIZE_RATIO` times the file's tolerance, so the body's grows by about a
    /// third at most. From [`REFUSED_GAP_RATIO`] on a body that much coarser would not help, and it
    /// keeps the file's tolerance. So it does where the raised edge would pass [`MAX_TOLERANCE`], the most a
    /// record may hold: a coarser body can't help there, and steps that work at the file's tolerance
    /// were refused. In a file that states 0.001 mm the range starts at that very gap, 0.25 mm.
    ///
    /// The kernel's trim is raised to the edge's distance from the face ([`Self::off_a_face`]), not to
    /// its gap from the pcurve at the same parameter, which on a cylinder's rim is about half as much
    /// again. A cylinder whose rim that gap alone puts in the range is taken at the file's tolerance,
    /// and refused in some cuts at a coarser one.
    fn tolerance_for_loose_edges(&self) -> f64 {
        let widest = self.raised_edges.values().fold(0.0, |a: f64, &gap| a.max(gap));
        if widest >= REFUSED_GAP_RATIO * self.tol || TRIMMED_GAP_FACTOR * self.off_a_face > MAX_TOLERANCE {
            return self.tol;
        }
        self.tol.max(LOOSE_EDGE_MARGIN * TRIMMED_GAP_FACTOR * self.off_a_face / solidcore::geom::tol::LARGE_SMALL_SIZE_RATIO)
    }

    /// What the body's notes say of the edges off their faces' surfaces: how many, the largest gap
    /// and where that edge runs. It does not say whether the part can be modelled on: the largest
    /// gap may be a proved upper bound, and only the check of the finished body decides (#37379).
    fn raised_edges_note(&self) -> Option<String> {
        // The first edge of the largest gap.
        let (&worst, &most) = self.raised_edges.iter().reduce(|a, b| if b.1 > a.1 { b } else { a })?;
        let at = |v: u32| self.vertices.get(v as usize).map(|v| v.point.map(|x| format!("{x:.3}")).join(", "));
        let place = self.edges.get(worst as usize).and_then(|e| {
            let [a, b] = e.vertices;
            Some(format!(", the edge from ({}) to ({})", at(a)?, at(b)?))
        });
        Some(format!(
            "{} edges lie off their faces' surfaces (up to {most:.3e} mm{}): their tolerances cover the gaps",
            self.raised_edges.len(),
            place.unwrap_or_default()
        ))
    }

    /// The edges and vertices of `bound` hold `deviation` (mm): how far, as their producer states
    /// it, the curves or the surface they stand on may lie from what they stand for (a sampled
    /// curve's chordal deflection, a fitted cache's fit tolerance), so the record keeps that
    /// allowance instead of taking the fit for the exact geometry. More than [`MAX_TOLERANCE`]
    /// is refused, as a gap that large is.
    pub fn hold_deviation(&mut self, bound: &Bound, deviation: f64) -> R<()> {
        if !(deviation <= MAX_TOLERANCE) {
            return Err(format!("a fit stated within {deviation} mm, more than an edge's tolerance holds"));
        }
        let mut vertices = Vec::new();
        match bound {
            Bound::Edges(uses) => {
                for &(e, _) in uses {
                    let Some(x) = self.edges.get_mut(e as usize) else { return Err("edge reference".into()) };
                    x.tolerance = x.tolerance.max(deviation);
                    x.pcurve_tolerance = x.pcurve_tolerance.max(deviation);
                    vertices.extend(x.vertices);
                }
            }
            Bound::Vertex(v) => vertices.push(*v),
        }
        // A vertex's tolerance covers every edge that meets it, as in any tolerant record.
        for v in vertices {
            let Some(x) = self.vertices.get_mut(v as usize) else { return Err("vertex reference".into()) };
            x.tolerance = x.tolerance.max(deviation);
        }
        Ok(())
    }

    /// An edge's curve as the file has it may lie off a face's surface by more than the file's
    /// uncertainty states (an intersection curve written looser than its context). Each use's
    /// gap, between its pcurve on the surface and its edge's curve at each parameter of the edge,
    /// is covered by the edge's tolerance, as a vertex's covers its gap: the pcurves are as made
    /// and the record says how far its geometry agrees. The kernel holds that gap to half the
    /// tolerance (the zone, [`PROVED_GAP_FACTOR`]), so an edge whose zone holds its gap keeps its
    /// tolerance (a proved gap within [`GAP_PROOF_FLOOR`] or [`PROVED_GAP_ROOM`] of the zone may raise
    /// it by about twice that).
    /// Where the kernel proves the gap over the whole edge
    /// ([`GapFace::same_parameter_gap`], #17740) the tolerance covers the bound
    /// [`PROVED_GAP_FACTOR`] times, with no margin but [`PROVED_GAP_ROOM`]: the bound holds between
    /// any two parameters.
    /// Elsewhere (a face whose trims the kernel builds itself, a pair it has no exact data for, a
    /// gap it does not enclose or one whose cover would pass [`MAX_TOLERANCE`] or
    /// [`EDGE_GROWTH_RATIO`] times the body's tolerance) the gap is measured at
    /// [`EDGE_GAP_SAMPLES`] intervals and the middle of each of a spline's knot spans
    /// ([`gap_samples`]), and one past the zone is raised with
    /// [`pcurve::SURFACE_GAP_MARGIN`], as an edge off its face's surface is (solidcore#3388: a
    /// margin of 1.5 left the zone at 0.75 of the gap), or with [`EDGE_GAP_MARGIN`] where that
    /// margin would pass [`MAX_TOLERANCE`]. Only an edge whose gap its tolerance did not cover is
    /// named in the body's note.
    ///
    /// A pcurve this reader made (not a producer's) whose gap would raise its edge's tolerance is
    /// replaced by the boundary's line at the edge's own pace where the edge runs along a whole
    /// side of the spline patch and that line is proved closer than the pcurve is at one of its
    /// samples ([`pcurve::boundary_paced`]); the line's proved gap is then covered
    /// [`PROVED_GAP_FACTOR`] times. A pcurve whose gap the tolerance holds stays as made, whatever
    /// line runs along the side.
    ///
    /// `measured`: [`Self::measure_edges`] has the edges' distances from this face, the nearest.
    fn raise_edges(
        &mut self,
        surface: &BSurface,
        edge_loops: &[Vec<(u32, bool)>],
        pcs: &mut [Vec<Curve2>],
        producers: bool,
        measured: bool,
    ) -> R<()> {
        let on = SurfaceEval::new(surface).map_err(|m| m.to_string())?;
        // The surface the record's face evaluates as (its spline, its NURBS form or its plane),
        // made once for all the face's pcurves, over its natural box or, on a plane, the box the
        // record gives the face ([`face_domain`]: the pcurves' box with room round it). A box
        // that only just holds the pcurves would leave a circle's corner points on its edge,
        // where the kernel's structured bound on a plane does not take them as inside and the
        // proof bisects the circle instead (#17740). A surface the kernel does not take (or
        // whose trims it builds itself) leaves every gap to the samples, as a proof the reader
        // asks for elsewhere does (`measure_boundary_edges`); a cancelled read stops.
        let domain = if self.edge_gap_proof { natural_box(surface).or_else(|| face_domain(surface, pcs).ok()) } else { None };
        let proving = match domain.map(|domain| GapFace::new(surface, domain)) {
            Some(Ok(face)) => face,
            Some(Err(solidcore_ops::Error::Cancelled)) => return Err(solidcore_ops::Error::Cancelled.to_string()),
            Some(Err(_)) | None => None,
        };
        let most = MAX_TOLERANCE.min(EDGE_GROWTH_RATIO * self.tol);
        for (l, pc) in edge_loops.iter().zip(pcs.iter_mut()) {
            for (&(e, _), c) in l.iter().zip(pc.iter_mut()) {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let (curve, [t0, t1]) = match &edge.form {
                    Some((c, i)) => (c, *i),
                    None => (&edge.curve, edge.interval),
                };
                let tolerance = edge.tolerance;
                // A bound within half of what the edge already holds (its tolerance and its
                // pcurve allowance) raises neither, whatever its value; one that would take the
                // tolerance past the most an edge is given is not one the edge can cover. A pair
                // the kernel does not take (an error other than a cancel is its refusal of the
                // records) is measured as one it does not enclose. The cutoff is checked again on
                // the bound: a line's adds its segment's slack after the kernel's cutoff, so it
                // may come back just past it, and is measured then, as a gap past it is.
                let held = tolerance.min(edge.pcurve_tolerance);
                let asked = proving.as_ref().map(|f| {
                    f.same_parameter_gap(
                        curve,
                        [t0, t1],
                        c,
                        GAP_PROOF_FLOOR * held,
                        [0.5 * held - PROVED_GAP_ROOM, most / PROVED_GAP_FACTOR - PROVED_GAP_ROOM],
                    )
                });
                let proved = match asked {
                    Some(Ok(Some(bound))) if PROVED_GAP_FACTOR * (bound + PROVED_GAP_ROOM) <= most => Some(bound),
                    Some(Err(solidcore_ops::Error::Cancelled)) => return Err(solidcore_ops::Error::Cancelled.to_string()),
                    _ => None,
                };
                // The largest distance between the edge and the pcurve's lift at the samples: a gap
                // the pcurve does reach.
                let sampled = |c: &Curve2| -> R<f64> {
                    let eval = CurveEval::new(curve).map_err(|m| m.to_string())?;
                    let (mut gap, mut even) = (0.0f64, 0.0f64);
                    for (k, t) in gap_samples(curve, [t0, t1], true).into_iter().enumerate() {
                        // A point a pcurve or surface lacks is the record check's to name.
                        let (Some(q), Some(p)) = (solidcore_ops::pcurve::eval(c, t), eval.point(t)) else { continue };
                        if let Some(s) = on.point(q) {
                            let mut off = s.dist(p);
                            // The knot spans' middles count how far the edge lies off the
                            // surface, not how far its parameters run ahead of the pcurve's:
                            // an edge that stays on its face there keeps its tolerance.
                            if k > EDGE_GAP_SAMPLES
                                && let Some(n) = on.project(p, Some(q), f64::INFINITY).and_then(|n| on.point(n))
                            {
                                off = off.min(n.dist(p));
                            }
                            gap = gap.max(off);
                            if k <= EDGE_GAP_SAMPLES {
                                even = even.max(off);
                            }
                        }
                    }
                    // A rise only the knot spans' middles show, past what an edge may hold: the
                    // face is not refused for it. It reads as the even samples have it.
                    if EDGE_GAP_MARGIN * gap > MAX_TOLERANCE && EDGE_GAP_MARGIN * even <= MAX_TOLERANCE {
                        gap = even;
                    }
                    Ok(gap)
                };
                let (gap, cover) = match proved {
                    Some(bound) => (bound, PROVED_GAP_FACTOR * (bound + PROVED_GAP_ROOM)),
                    None => {
                        let gap = sampled(c)?;
                        let margin = if gap <= 0.5 * tolerance {
                            EDGE_GAP_MARGIN
                        } else if pcurve::SURFACE_GAP_MARGIN * gap <= MAX_TOLERANCE {
                            pcurve::SURFACE_GAP_MARGIN
                        } else {
                            // Past what SMLib takes with the full margin: the most it takes, as before.
                            EDGE_GAP_MARGIN
                        };
                        (gap, margin * gap)
                    }
                };
                // A pcurve this reader made whose gap would raise its edge's tolerance gives way to
                // the boundary's line at the edge's own pace where that line is proved closer than
                // the pcurve reaches at one of its samples (an arc along a loft's row, whose kernel
                // trim is the row's straight line, off it between the parameters the kernel
                // checks): so it raises the tolerance less than the pcurve would. A pcurve whose
                // gap the tolerance holds, or one the line does not beat, is kept as made.
                let (gap, cover) = if !producers && cover > tolerance {
                    match pcurve::boundary_paced(surface, curve, [t0, t1]) {
                        Ok(Some((line, paced))) => {
                            // The samples' gap: measured above where nothing was proved.
                            let reached = if proved.is_some() { sampled(c)? } else { gap };
                            if paced < reached {
                                *c = line;
                                (paced, PROVED_GAP_FACTOR * (paced + PROVED_GAP_ROOM))
                            } else {
                                (gap, cover)
                            }
                        }
                        Err(pcurve::Error::Cancelled) => return Err(solidcore_ops::Error::Cancelled.to_string()),
                        _ => (gap, cover),
                    }
                } else {
                    (gap, cover)
                };
                // The note names edges that lie off their faces' surfaces: found so by
                // `measure_edges` (the file's geometry), or a pcurve past its edge's tolerance
                // that the producer gave, or one this reader made (a closed form, a wound
                // pcurve, the kernel's trim) more than PROVED_GAP_FACTOR times the tolerance it
                // was made to off: past that, what the gap says is the edge's own distance from
                // the surface (a helix of Bezier arcs that sags inside its cylinder by 37 times
                // the fit). Within it, it is the fit's slack between the points it was checked
                // at, which the raise covers and which says nothing about the file (#35256:
                // 39-tee-pipe's intersection edge, its trim on the cylinder's form proved 2.87e-5
                // mm off when fitted to 2e-5, the pcurve the export wrote within 5.8e-6 of it).
                let made_slack = !producers && gap <= PROVED_GAP_FACTOR * self.pcurve_tolerance();
                let noted = self.raised_edges.contains_key(&e) || (!made_slack && EDGE_GAP_MARGIN * gap > tolerance);
                self.cover_edge(e, gap, cover)?;
                if !noted {
                    self.raised_edges.remove(&e);
                } else if !measured {
                    self.off_a_face = self.off_a_face.max(gap);
                }
            }
        }
        Ok(())
    }

    /// Pcurves, outer loops, domains and the canonical order: the finished record of body item
    /// `item` named `name`, whose shells are `shells` (each a list of faces and whether the shell
    /// uses each on its side), making a body of `kind`.
    ///
    /// A body with faces narrower than the tolerance ([`slivers`]) is read with them first; where
    /// that is refused, the slivers the refusal names (each refused on its own: such a face has
    /// no area in its own parameters) are left out, their sides made one, and it is read again. A
    /// sliver the refusal does not name reads, and is kept; a refusal that names none stands.
    /// So does the refusal where the read after a face of no area is left out (its edges not one
    /// pair, or none long) is refused again: it stays the first read's.
    ///
    /// A body with spline surfaces closed on themselves, their seams put on them, is read again
    /// where that is refused: with each surface closed one way at most, its seams as written.
    /// Not what is left of a body refused already, some of its faces ([`Kind::Open`]) or one alone
    /// ([`Self::finish_as_closed`]): with a face of a ring's four back that way, the ring came in
    /// closed with a quarter of its volume.
    ///
    /// A body with swept walls ([`is_swept_wall`]) that is refused all ways is read once more with
    /// their straight and round edges on looser closed forms ([`Self::loose_forms`]). Not before:
    /// where the kernel makes a wall's trims, as beside the rim of a boss or a side hole, they do
    /// not always meet the looser ones, and a body the first read takes stays as it is.
    pub fn finish(self, item: u64, name: String, shells: Vec<Vec<(u32, bool)>>, kind: Kind) -> R<Solid> {
        let loose = self.faces.iter().any(|f| is_swept_wall(&f.surface)).then(|| Self { loose_walls: true, ..self.clone() });
        let Some(loose) = loose else { return self.finish_closed_or_one_way(item, name, shells, kind) };
        self.finish_closed_or_one_way(item, name.clone(), shells.clone(), kind)
            .or_else(|refusal| loose.finish_closed_or_one_way(item, name, shells, kind).map_err(|_| refusal))
    }

    /// [`Self::finish`] with every wall's edges on the forms the tolerance finds, or as
    /// `loose_walls` says.
    fn finish_closed_or_one_way(self, item: u64, name: String, shells: Vec<Vec<(u32, bool)>>, kind: Kind) -> R<Solid> {
        if matches!(kind, Kind::Open { .. }) || !self.faces.iter().any(|f| f.closed) {
            return self.finish_as_closed(item, name, shells, kind);
        }
        let mut one_way = self.clone();
        one_way.splines_closed = 0;
        for face in &mut one_way.faces {
            face.closed = false;
            if let Some(before) = face.one_way.take() {
                let (surface, closed) = *before;
                face.surface = surface;
                face.extent = None;
                one_way.splines_closed += usize::from(closed);
            }
        }
        self.finish_as_closed(item, name.clone(), shells.clone(), kind)
            .or_else(|refusal| one_way.finish_as_closed(item, name, shells, kind).map_err(|_| refusal))
    }

    /// [`Self::finish`], each spline surface closed as far as it meets itself or the body refused.
    ///
    /// A face on a spindle torus's inner sheet beside a face that is no hole's wall can be the
    /// rest of the sheet or a patch of it with its `same_sense` taken from out of the tube. It is read as the rest first. Where the sign of the
    /// volume of its shell, so read, is certified to be the wrong one, or that reading is
    /// refused, it is read once more with those faces as patches, and that reading is taken
    /// where no shell of it has the wrong sign. All such faces of the wrong shells are turned
    /// together: the sign of a volume does not say which of them to turn.
    pub fn finish_as_closed(self, item: u64, name: String, shells: Vec<Vec<(u32, bool)>>, kind: Kind) -> R<Solid> {
        let mut reading = Reading::default();
        if !self.has_spindle_inner_sheet() {
            return self.finish_slivers(item, name, shells, kind, &mut reading);
        }
        let first = self.clone().finish_slivers(item, name.clone(), shells.clone(), kind, &mut reading);
        let patches = match &first {
            Ok(_) => reading.inside_out,
            Err(_) => reading.completed,
        };
        if patches.is_empty() {
            return first;
        }
        let mut second = self;
        second.read_as_patch = patches;
        let mut reading = Reading::default();
        match second.finish_slivers(item, name, shells, kind, &mut reading) {
            Ok(solid) if reading.inside_out.is_empty() => Ok(solid),
            Ok(_) | Err(_) => first,
        }
    }

    /// [`Self::finish`] of one reading of the faces.
    fn finish_slivers(mut self, item: u64, name: String, shells: Vec<Vec<(u32, bool)>>, kind: Kind, reading: &mut Reading) -> R<Solid> {
        if !self.has_slivers()? {
            return self.finish_as_given(item, name, shells, kind, reading);
        }
        let refusal = match self.clone().finish_as_given(item, name.clone(), shells.clone(), kind, reading) {
            Ok(solid) => return Ok(solid),
            Err(m) => m,
        };
        let (shells, dropped) = self.collapse_slivers(shells, &reading.named, &reading.empty)?;
        if dropped.is_empty() {
            return Err(refusal);
        }
        // A face of the shapes the collapse was not first made for (a dot, several pairs of edges)
        // that leaves the body refused stays as the first read refused it: the body is refused as
        // it was, never by what the collapse made of it.
        let wide = dropped.iter().any(|(_, wide)| *wide);
        let mut note = format!("{} faces narrower than {} mm left out, their two sides made one edge", dropped.len(), self.tol);
        let faces = dropped.iter().map(|(origin, _)| format!("#{origin}")).collect::<Vec<_>>().join(", ");
        note += &format!(" (face {faces}: it encloses no area; the faces beside it meet where it was)");
        let mut solid = match self.finish_as_given(item, name, shells, kind, reading) {
            Ok(solid) => solid,
            Err(_) if wide => return Err(refusal),
            Err(e) => return Err(e),
        };
        solid.notes.insert(0, note);
        Ok(solid)
    }

    /// Notes in `reading` the faces that could be read either way, in shells of a solid whose
    /// volume has the certified sign its place rules out: positive for a void, negative for any
    /// other. A sign that is not certified (a volume near zero) says nothing. The estimate
    /// ([`crate::kernel::shell_volume_estimate`]) is not asked: it has no bound, and only a proved
    /// sign may say that a face was read the wrong way.
    fn note_inside_out(&self, brep: &Brep, shells: &[Vec<(u32, bool)>], kind: Kind, reading: &mut Reading) {
        for (k, shell) in shells.iter().enumerate() {
            let held: Vec<u64> = shell
                .iter()
                .filter_map(|(f, _)| self.faces.get(*f as usize).map(|face| face.origin))
                .filter(|o| self.completed_either_way.contains(o) || self.read_as_patch.contains(o))
                .collect();
            let cavity = kind == Kind::Voids && k > 0;
            if !held.is_empty() && crate::kernel::shell_volume_positive(brep, k).is_ok_and(|positive| positive == cavity) {
                reading.inside_out.extend(held);
            }
        }
    }

    /// [`Self::finish`] with the faces as the reader gave them. The file faces a refusal names
    /// are added to `reading`'s `named`, and the one a loop of no area refuses to its `empty`.
    fn finish_as_given(mut self, item: u64, name: String, shells: Vec<Vec<(u32, bool)>>, kind: Kind, reading: &mut Reading) -> R<Solid> {
        let mut notes = Vec::new();
        let mut shells = shells;
        let before_shells = shells.clone();
        let flat_voids = self.drop_flat_voids(&mut shells, kind)?;
        let retained: HashSet<u32> = shells.iter().flatten().map(|(f, _)| *f).collect();
        for (f, _) in before_shells.iter().flatten() {
            if !retained.contains(f) {
                if let Some(face) = self.faces.get(*f as usize) {
                    notes.push(format!("face #{} not imported: its flat void shell encloses no volume", face.origin));
                } else {
                    notes.push(format!("face index {f} not imported: no face at the discarded flat void reference"));
                }
            }
        }
        if flat_voids > 0 {
            notes.push(format!("{flat_voids} voids of no volume left out (each a flat sheet written on both sides, all its faces in one plane)"));
        }
        let before: Vec<u64> = self.faces.iter().map(|f| f.origin).collect();
        let hairpins = self.drop_hairpin_faces(&mut shells)?;
        let retained: HashSet<u64> = self.faces.iter().map(|f| f.origin).collect();
        for origin in before {
            if !retained.contains(&origin) {
                notes.push(format!("face #{origin} not imported: a hairpin wall or its cap has no area within tolerance"));
            }
        }
        if hairpins > 0 {
            notes.push(format!("{hairpins} walls no wider than {} mm left out (an outline running out and back along itself)", self.tol));
        }
        let twins = self.merge_twin_edges()?;
        if twins > 0 {
            notes.push(format!("{twins} edges the file writes twice (two edges on the same vertices and one curve, each used by one face) made one"));
        }
        let paired = self.pair_slit_edges()?;
        if paired > 0 {
            notes.push(format!("{paired} loops of no area written on two coincident edges rewritten to run out and back on one"));
        }
        // A shallow step's floor bounded straight by the edges of the face above it (its walls
        // left out) gets those walls back, before anything is measured on its edges.
        let (walls, highest) = self.rebuild_missing_walls(&mut shells)?;
        if walls > 0 {
            notes.push(format!(
                "{walls} walls of steps up to {highest:.3} mm deep built again (the file bounds each step's floor by the edges of the face above it)"
            ));
        }
        // A face bounded by a slit alone is the whole of its closed surface, closed by its seams
        // (a sphere's frame put on the slit), before anything is measured on the frame or split
        // at its poles.
        self.complete_slits()?;
        // A face on a sphere or torus that is the rest of it round a patch its loop bounds gets
        // the surface's seams, its loop a hole in it.
        // Those the file bounds by a point on them too are told from it, and need no word.
        let outsides = self.complete_outsides(&shells)?.saturating_sub(self.stated_outsides);
        reading.completed.clone_from(&self.completed_either_way);
        reading.inside_out.clear();
        if outsides > 0 {
            notes.push(format!("{outsides} faces on a sphere or torus that are the outside of their loops given the surface's seams"));
        }
        // A torus face's seams where its torus starts, so its (u, v) box is read whole.
        self.seat_torus_seams()?;
        let slits = self.drop_inner_slits()?;
        if slits > 0 {
            notes.push(format!("{slits} slits of no area left out of the faces they lie in"));
        }
        let at_poles = self.split_at_poles()?;
        if at_poles > 0 {
            notes.push(format!("{at_poles} edges split where they pass through a face's pole"));
        }
        // A face past both poles of its surface, wider than half a turn where the faces beside
        // it say so, before its box is measured.
        self.settle_lunes(&shells, kind)?;
        self.reduce_pole_closed_seams()?;
        self.put_seams_on_closed_splines();
        self.start_splines_clear_of_faces()?;
        // A face whose seam goes round its axis on the way is opened there, to get a straight one
        // with the faces that have none. Its seam is moved, not added, so it is not noted.
        let moved = self.open_bent_seams()?;
        let (seams, split_bands) = self.add_seams(&mut shells)?;
        let seams = seams.saturating_sub(moved.saturating_add(self.stated_seams));
        if split_bands > 0 {
            notes.push(format!("{split_bands} faces on a periodic surface with several bands split into one face per band"));
        }
        if seams > 0 {
            notes.push(format!("{seams} seam edges added to faces that wind around their surface"));
        }
        let long = self.split_long_wound_edges()?;
        if long > 0 {
            notes.push(format!("{long} edges of faces that wind round their axis split so each one's pcurve fits in a spline"));
        }
        if self.seam_repair_beyond_tolerance > 0.0 {
            notes.push(format!(
                "repaired spline seams whose displacement bound exceeds the file uncertainty of {:e} mm; the surface moved by at most {:e} mm",
                self.tol, self.seam_repair_beyond_tolerance
            ));
        }
        if self.splines_closed > 0 {
            notes.push(format!(
                "{} spline surfaces whose ends meet within {} mm closed on themselves (their end control lines made one)",
                self.splines_closed, self.tol
            ));
        }
        if self.points_unfolded > 0 {
            notes.push(format!(
                "{} control points of spline curves and surfaces whose polygon turned back on itself by less than {} mm moved to take the turn out",
                self.points_unfolded, self.tol
            ));
        }
        if self.poles_made_exact > 0 {
            notes.push(format!(
                "{} sides of spline surfaces that close to a point within {} mm made exact poles (their control points made one)",
                self.poles_made_exact, self.tol
            ));
        }
        if self.curves_rebuilt > 0 {
            notes.push(format!("{} edges with no curve rebuilt from their faces' intersection", self.curves_rebuilt));
        }
        notes.extend(crate::topology::chords_note(&self.chords_rounded));
        if self.lines_between_vertices > 0 {
            notes.push(format!("{} line edges whose vertices lie off their LINE read as the segment between them", self.lines_between_vertices));
        }
        if self.straight_splines_between_vertices > 0 {
            notes.push(format!(
                "{} straight B-spline edges whose vertices lie off their curve read as the segment between them",
                self.straight_splines_between_vertices
            ));
        }
        if self.straight_splines_turned_back > 0 {
            notes.push(format!(
                "{} straight B-spline edges that turn back on themselves read as the segment between their vertices",
                self.straight_splines_turned_back
            ));
        }
        notes.extend(crate::topology::carried_note(&self.carried));
        if self.edges_turned > 0 {
            notes.push(format!("{} edges whose vertices lie at the other ends of their intervals turned round", self.edges_turned));
        }
        if !self.anchored_edges.is_empty() {
            notes.push(format!(
                "{} line edges whose LINE is held by points far from them held from their own start instead, so a move of the body rounds them no more than their vertices",
                self.anchored_edges.len()
            ));
        }
        if self.sense_mismatches > 0 {
            notes.push(format!("{} edges run against their same_sense (read by their vertices)", self.sense_mismatches));
        }
        // Round faces whose forms would run past one turn start on a quarter line of their
        // frames, before their edges are labelled on them.
        self.turn_frames()?;
        // Each edge's label and NURBS form: a circle about a revolved face's axis labelled on that
        // face's frame, so its form lies on the face's quarter grid.
        // A circle round a torus face's tube is labelled from its tube start likewise, and one
        // along a sphere face's meridian from its equator.
        let mut frames: Vec<Vec<brep::Frame>> = vec![Vec::new(); self.edges.len()];
        let mut rounds: Vec<Vec<BSurface>> = vec![Vec::new(); self.edges.len()];
        for f in &self.faces {
            let Some(frame) = crate::kernel::form::frame_of(&f.surface) else { continue };
            let round = matches!(f.surface, BSurface::Torus { .. } | BSurface::Sphere { .. });
            for l in &f.loops {
                if let Bound::Edges(es) = l {
                    for (e, _) in es {
                        if let Some(slot) = frames.get_mut(*e as usize) {
                            slot.push(frame.clone());
                        }
                        if round && let Some(slot) = rounds.get_mut(*e as usize) {
                            slot.push(f.surface.clone());
                        }
                    }
                }
            }
        }
        for ((edge, fr), tr) in self.edges.iter_mut().zip(&frames).zip(&rounds) {
            let (label, interval, form) = crate::kernel::form::edge_on(&edge.curve, edge.interval, fr, tr, self.tol)
                .ok_or_else(|| unsupported("an arc of more than one turn"))?;
            (edge.curve, edge.interval, edge.form) = (label, interval, form);
            if let Some(interval) = edge.conic_ends_on_grid(&self.vertices)
                && let Some(form) = crate::kernel::form::curve(&edge.curve, interval)
            {
                edge.interval = interval;
                edge.form = Some(form);
            }
        }
        // A face between two edges that run alongside each other within the tolerance is left
        // out, where the read's own pcurves take it so, decided before it is made.
        let before: Vec<u64> = self.faces.iter().map(|f| f.origin).collect();
        let lenses = self.collapse_coincident_pairs(&mut shells)?;
        let retained: HashSet<u64> = self.faces.iter().map(|f| f.origin).collect();
        for origin in before {
            if !retained.contains(&origin) {
                notes.push(format!("face #{origin} not imported: its coincident boundary edges were collapsed within tolerance"));
            }
        }
        if lenses > 0 {
            notes.push(format!(
                "{lenses} faces between two edges that lie within {} mm of each other left out, the two edges made one (SMLib's check fails such a face)",
                self.tol
            ));
        }
        // A closed spline has an outside as a sphere does. Settle it before making faces
        // ahead: completing it adds a seam edge and can reuse a boundary's pole vertex.
        let spline_outsides = self.complete_spline_outsides(&shells)?;
        if spline_outsides > 0 {
            notes.push(format!("{spline_outsides} faces on closed spline surfaces given their outside seams"));
        }
        // Each face's pcurves; a face whose loops disagree with its same_sense is turned over.
        let mut pcs: Vec<Vec<Vec<Curve2>>> = Vec::with_capacity(self.faces.len());
        let mut face_forms: Vec<Option<BSurface>> = Vec::with_capacity(self.faces.len());
        let mut domains = Vec::with_capacity(self.faces.len());
        let mut turned = vec![false; self.faces.len()];
        let (mut failed, mut first_failure, mut failed_faces) = (0usize, None, Vec::new());
        self.faces_ahead();
        for fi in 0..self.faces.len() {
            go_on()?;
            let mut read = self.face_in_order(fi);
            // A spline face refused while its edges run past its patch is read on the patch
            // continued to them; where that is refused too, it stays as it was.
            if read.is_err()
                && let Some(longer) = self.patch_to_edges(fi)
                && let Some(face) = self.faces.get_mut(fi)
            {
                let given = std::mem::replace(&mut face.surface, longer);
                match self.face_pcurves(fi) {
                    Ok(made) => {
                        self.patches_extended += 1;
                        read = Ok(made);
                    }
                    Err(_) => {
                        if let Some(face) = self.faces.get_mut(fi) {
                            face.surface = given;
                        }
                    }
                }
            }
            match read {
                Ok((pc, domain, flipped, form)) => {
                    face_forms.push(form);
                    if flipped && let Some(t) = turned.get_mut(fi) {
                        *t = true;
                    }
                    pcs.push(pc);
                    domains.push(domain);
                }
                Err(m) => {
                    failed += 1;
                    let origin = self.faces.get(fi).map_or(0, |f| f.origin);
                    if failed_faces.len() < MAX_NAMED_FAILURES {
                        failed_faces.push(format!("face #{origin}"));
                        reading.named.push(origin);
                    }
                    first_failure.get_or_insert_with(|| format!("face #{origin}: {m}"));
                    pcs.push(Vec::new());
                    domains.push([[0.0; 2]; 2]);
                    face_forms.push(None);
                }
            }
        }
        // A face the cancel itself stopped has not failed: the read is cancelled, not refused.
        go_on()?;
        if let Some(first) = first_failure {
            // Every face that failed is named (up to `MAX_NAMED_FAILURES`), the first first.
            let named = if failed > 1 { format!(" ({})", failed_faces.join(", ")) } else { String::new() };
            return Err(format!("pcurves failed on {failed} of {} faces{named}; first: {first}", self.faces.len()));
        }
        if !self.reseamed.is_empty() {
            notes.push(format!("{} closed spline patches started elsewhere, off the face across their seam", self.reseamed.len()));
        }
        if self.patches_extended > 0 {
            notes.push(format!("{} spline patches continued past their knot range to their faces' trims", self.patches_extended));
        }
        if self.inner_loops_turned > 0 {
            notes.push(format!("{} inner loops written the way their outer loop runs turned round", self.inner_loops_turned));
        }
        if self.sides_in_vertices > 0 {
            notes.push(format!(
                "{} sides of spline faces the file wrote as one vertex run along, the vertex's tolerance raised to reach along them",
                self.sides_in_vertices
            ));
        }
        notes.extend(self.raised_edges_note());
        if self.loops_joined > 0 {
            notes.push(format!(
                "{} loops that touch another loop of their face at one vertex (a hole that touches its face's edge) made one loop with it",
                self.loops_joined
            ));
        }
        if let Some((origin, [x, y, z])) = self.loops_left_touching.first() {
            let more = match self.loops_left_touching.len() {
                0 | 1 => String::new(),
                n => format!(", and {} more faces", n - 1),
            };
            notes.push(format!(
                "face #{origin}: its loops touch at ({x}, {y}, {z}) mm and are left as written{more}: they make no single loop through that point (three or more of their edges' ends meet there, or the loops touch at another point as well). A face whose loops share a vertex fails the body's check, so features on the body are refused until the loops are moved apart in the source model"
            ));
        }
        let flipped = turned.iter().filter(|t| **t).count();
        if flipped > 0 {
            notes.push(format!("{flipped} faces turned over: their loops disagree with their same_sense"));
        }
        let mut shells: Vec<Vec<(u32, bool)>> = shells
            .into_iter()
            .map(|s| s.into_iter().map(|(f, fwd)| (f, if turned.get(f as usize).copied().unwrap_or(false) { !fwd } else { fwd })).collect())
            .collect();

        // Regions: which shells are closed (every edge used at least twice among its faces).
        let closed: Vec<bool> = shells.iter().map(|s| self.closed(s)).collect();
        let kind = match kind {
            Kind::General if closed.len() > 1 && closed.iter().all(|c| *c) => Kind::Voids,
            Kind::General => Kind::Model,
            k => k,
        };
        // A closed solid's edge sides must cancel. Local loop normalization alone can
        // preserve an exporter's inconsistent shell sides (#17149).
        let mut reoriented = false;
        if matches!(kind, Kind::Solid | Kind::Voids) {
            for (shell, closed) in shells.iter_mut().zip(&closed) {
                if *closed {
                    reoriented |= self.orient_shell(shell)?;
                }
            }
        }
        let mut regions = vec![Region { shells: Vec::new(), void: false }];
        match kind {
            Kind::Solid | Kind::Voids => {
                if let Some(k) = closed.iter().position(|c| !c) {
                    return Err(format!("{} shell is not closed", if k == 0 { "the outer" } else { "a void" }));
                }
                if let Some(r) = regions.first_mut() {
                    r.shells.push(0);
                }
                regions.push(Region { shells: (0..index(shells.len())?).collect(), void: false });
                for v in 1..shells.len() {
                    regions.push(Region { shells: vec![index(v)?], void: true });
                }
            }
            Kind::Open { voids, outer } => {
                if let Some(r) = regions.first_mut() {
                    r.shells = (0..index(shells.len())?).collect();
                }
                // A closed shell bounds two regions: the cavity inside a void still whole, or
                // the inside of an outer shell or a model's shell still whole.
                for (k, c) in closed.iter().enumerate() {
                    if *c {
                        regions.push(Region { shells: vec![index(k)?], void: voids && (k > 0 || !outer) });
                    }
                }
            }
            Kind::Surface => {
                if let Some(r) = regions.first_mut() {
                    r.shells = (0..index(shells.len())?).collect();
                }
                for (k, c) in closed.iter().enumerate() {
                    if *c {
                        regions.push(Region { shells: vec![index(k)?], void: true });
                    }
                }
            }
            Kind::Model | Kind::General => {
                if let Some(r) = regions.first_mut() {
                    r.shells = (0..index(shells.len())?).collect();
                }
                for (k, c) in closed.iter().enumerate() {
                    if *c {
                        regions.push(Region { shells: vec![index(k)?], void: false });
                    }
                }
            }
        }
        let sheet = matches!(kind, Kind::Open { .. } | Kind::Surface) || !closed.iter().any(|c| *c);

        // Canonical order: faces walking regions → shells → oriented faces.
        let nf = self.faces.len();
        let mut face_new = vec![u32::MAX; nf];
        let mut face_order = Vec::with_capacity(nf);
        let mut direction = vec![true; nf];
        let mut seen_shell = vec![false; shells.len()];
        for r in &regions {
            for &s in &r.shells {
                let Some(seen) = seen_shell.get_mut(s as usize) else { continue };
                if std::mem::replace(seen, true) {
                    continue;
                }
                for &(f, fwd) in shells.get(s as usize).into_iter().flatten() {
                    let slot = face_new.get_mut(f as usize).ok_or("face reference")?;
                    if *slot == u32::MAX {
                        *slot = index(face_order.len())?;
                        face_order.push(f);
                        if let Some(d) = direction.get_mut(f as usize) {
                            *d = fwd;
                        }
                    }
                }
            }
        }
        // Edges walking faces → loops (outer first) → oriented edges, backwards in a face whose
        // first side is reversed; their uses in that order.
        let outer_first: Vec<Vec<usize>> = (0..nf).map(|f| self.loop_order(f)).collect();
        let mut edge_new = vec![u32::MAX; self.edges.len()];
        let mut edge_order = Vec::with_capacity(self.edges.len());
        let mut uses: Vec<Vec<EdgeUseRef>> = vec![Vec::new(); self.edges.len()];
        for (fnew, &f) in face_order.iter().enumerate() {
            let face = self.faces.get(f as usize).ok_or("face reference")?;
            let forward = direction.get(f as usize).copied().unwrap_or(true);
            for (lnew, &l) in outer_first.get(f as usize).into_iter().flatten().enumerate() {
                let Some(Bound::Edges(es)) = face.loops.get(l) else { continue };
                let n = es.len();
                for k in 0..n {
                    let p = if forward { k } else { n - 1 - k };
                    let &(e, fwd) = es.get(p).ok_or("edge reference")?;
                    let slot = edge_new.get_mut(e as usize).ok_or("edge reference")?;
                    if *slot == u32::MAX {
                        *slot = index(edge_order.len())?;
                        edge_order.push(e);
                    }
                    let at = EdgeUseRef { face: index(fnew)?, r#loop: index(lnew)?, position: index(p)?, upper: !fwd };
                    uses.get_mut(e as usize).ok_or("edge reference")?.push(at);
                }
            }
        }
        // Vertices walking edges (start, end), then vertex loops.
        let mut vertex_new = vec![u32::MAX; self.vertices.len()];
        let mut vertex_order = Vec::with_capacity(self.vertices.len());
        let mut visit = |v: u32, vertex_new: &mut Vec<u32>| -> R<u32> {
            let slot = vertex_new.get_mut(v as usize).ok_or("vertex reference")?;
            if *slot == u32::MAX {
                *slot = index(vertex_order.len())?;
                vertex_order.push(v);
            }
            Ok(*slot)
        };
        for &e in &edge_order {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            for v in edge.vertices {
                visit(v, &mut vertex_new)?;
            }
        }
        for &f in &face_order {
            for &l in outer_first.get(f as usize).into_iter().flatten() {
                if let Some(Bound::Vertex(v)) = self.faces.get(f as usize).and_then(|x| x.loops.get(l)) {
                    visit(*v, &mut vertex_new)?;
                }
            }
        }
        let vmap = |v: u32| vertex_new.get(v as usize).copied().filter(|x| *x != u32::MAX).ok_or("vertex reference".to_string());
        let emap = |e: u32| edge_new.get(e as usize).copied().filter(|x| *x != u32::MAX).ok_or("edge reference".to_string());
        let fmap = |f: u32| face_new.get(f as usize).copied().filter(|x| *x != u32::MAX).ok_or("face reference".to_string());
        let mut turned_faces = Vec::with_capacity(flipped);
        for (f, t) in turned.iter().enumerate() {
            if *t {
                turned_faces.push(fmap(index(f)?)?);
            }
        }
        turned_faces.sort_unstable();

        // Vertex loops: their vertex's distance from the surface is its tolerance.
        for &f in &face_order {
            let Some(face) = self.faces.get(f as usize) else { continue };
            let surface = SurfaceEval::new(&face.surface).map_err(|m| m.to_string())?;
            for l in &face.loops {
                if let Bound::Vertex(v) = l
                    && let Some(x) = self.vertices.get_mut(*v as usize)
                {
                    let p = v3(x.point);
                    let gap = surface.project(p, None, f64::INFINITY).and_then(|q| surface.point(q)).map_or(f64::INFINITY, |s| s.dist(p));
                    if !(gap <= MAX_TOLERANCE) {
                        return Err(format!("face #{}: a vertex loop's vertex lies {gap} mm off its surface", face.origin));
                    }
                    x.tolerance = x.tolerance.max(vertex_cover(gap, self.stated));
                }
            }
        }

        let mut vertices = Vec::with_capacity(vertex_order.len());
        for &v in &vertex_order {
            vertices.push(self.vertices.get(v as usize).cloned().ok_or("vertex reference")?);
        }
        let mut edges = Vec::with_capacity(edge_order.len());
        let mut edge_origin = Vec::new();
        for &e in &edge_order {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            edge_origin.push(edge.origin);
            let (nurbs, interval) = match &edge.form {
                Some((c, i)) => (Some(c.clone().into()), *i),
                None => (None, edge.interval),
            };
            edges.push(Edge {
                nurbs,
                curve: edge.curve.clone(),
                interval,
                vertices: [vmap(edge.vertices[0])?, vmap(edge.vertices[1])?],
                tolerance: edge.tolerance,
                uses: uses.get(e as usize).cloned().unwrap_or_default(),
            });
        }
        let mut faces = Vec::with_capacity(face_order.len());
        let mut face_origin = Vec::with_capacity(face_order.len());
        for &f in &face_order {
            let face = self.faces.get(f as usize).ok_or("face reference")?;
            face_origin.push(face.origin);
            let pc = pcs.get(f as usize).ok_or("face reference")?;
            let mut loops = Vec::with_capacity(face.loops.len());
            let mut edge_loop = 0;
            // pcurves come in the face's edge-loop order; loops go out outer first.
            let mut fitted: Vec<Option<&Vec<Curve2>>> = Vec::with_capacity(face.loops.len());
            for l in &face.loops {
                fitted.push(match l {
                    Bound::Edges(_) => {
                        edge_loop += 1;
                        pc.get(edge_loop - 1)
                    }
                    Bound::Vertex(_) => None,
                });
            }
            for &l in outer_first.get(f as usize).into_iter().flatten() {
                match face.loops.get(l) {
                    Some(Bound::Edges(es)) => {
                        let curves = fitted.get(l).copied().flatten().ok_or("pcurves")?;
                        let mut out = Vec::with_capacity(es.len());
                        for (&(e, forward), c) in es.iter().zip(curves) {
                            out.push(OrientedEdge { edge: emap(e)?, forward, pcurve: c.clone().into() });
                        }
                        loops.push(Loop::Edges { edges: out });
                    }
                    Some(Bound::Vertex(v)) => loops.push(Loop::Vertex { vertex: vmap(*v)? }),
                    None => return Err("loop reference".into()),
                }
            }
            let domain = *domains.get(f as usize).ok_or("face reference")?;
            let nurbs = face_forms.get(f as usize).cloned().flatten();
            faces.push(Face { nurbs: nurbs.map(Into::into), surface: face.surface.clone(), domain, loops });
        }
        let mut out_shells = Vec::with_capacity(shells.len());
        for s in &shells {
            let mut faces = Vec::with_capacity(s.len());
            for &(f, forward) in s {
                faces.push(OrientedFace { face: fmap(f)?, forward });
            }
            out_shells.push(Shell::Faces { faces, wires: Vec::new() });
        }
        // The file lists faces, not their radial order. At an edge more than two
        // faces use, order their inward directions on the actual shared segment.
        // Keep two-use edges in their existing order, including periodic seams.
        for edge in &mut edges {
            if edge.uses.len() <= 2 {
                continue;
            }
            let radial_faces = edge
                .uses
                .iter()
                .map(|u| {
                    let face = faces.get(u.face as usize).ok_or("radial face reference")?;
                    let Some(Loop::Edges { edges }) = face.loops.get(u.r#loop as usize) else {
                        return Err("radial loop reference");
                    };
                    let oriented = edges.get(u.position as usize).ok_or("radial edge use reference")?;
                    Ok((face.parameters(), &*oriented.pcurve, oriented.forward))
                })
                .collect::<Result<Vec<_>, &str>>()?;
            let order = crate::kernel::radial_order(edge.parameters(), edge.interval, &radial_faces)?;
            edge.uses = order.into_iter().map(|i| edge.uses.get(i).copied().ok_or("radial edge use reference")).collect::<Result<Vec<_>, &str>>()?;
        }
        let mut brep = Brep { version: brep::VERSION, tolerance: self.tol, regions, shells: out_shells, faces, edges, vertices };
        let mut flipped_shells = false;
        let mut sides_known = false;
        // Sides the shell repair made relative say nothing of how the faces were read.
        if !reoriented && matches!(kind, Kind::Solid | Kind::Voids) {
            self.note_inside_out(&brep, &shells, kind, reading);
        }
        if reoriented {
            // Parity fixes relative sides only. Every shell's absolute side is then certified,
            // including a cavity's: the traversal's starting face may itself be reversed, and a
            // repaired shell is not settled by the volume estimate (import-assembly.md, stage 13).
            for shell in 0..brep.shells.len() {
                let cavity = kind == Kind::Voids && shell > 0;
                let positive = crate::kernel::shell_volume_positive(&brep, shell)?;
                if positive == cavity {
                    let Some(Shell::Faces { faces, .. }) = brep.shells.get_mut(shell) else { return Err("shell reference".into()) };
                    for side in faces {
                        side.forward = !side.forward;
                    }
                    flipped_shells = true;
                }
            }
            sides_known = true;
        } else if matches!(kind, Kind::Solid | Kind::Voids) {
            // The outer shell faces out (encloses positive volume) even where the file writes it
            // consistently: an inside-out solid (#21738) is turned outward. A void's faces face
            // into the cavity, out of the material: it encloses volume of the opposite sign to
            // the outer shell's. The ORIENTED_CLOSED_SHELL flag alone doesn't say so: some
            // exporters write .F. over a shell already facing into the cavity (#3730), SolidCraft
            // .T.; read by the flag, such a void added its cavity's volume to the solid's.
            // Each shell's side is settled by the kernel's translation-invariant volume estimate
            // where it supports the side the shell's place gives it, and by its interval enclosure
            // otherwise, instead of world-origin `face_flux` quadrature (#23913). A shell whose
            // sign cannot be certified is left as read (and `sides_known` becomes `false`), while
            // every other shell is still checked independently so an inconclusive outer shell does
            // not leave an inside-out void unturned (#35840).
            sides_known = true;
            for shell in 0..brep.shells.len() {
                let cavity = shell > 0;
                // A solid without voids already has consistent sides. Checking whether it
                // faces outward is optional: an estimate that agrees with the file keeps its
                // sides, and only a certified negative sign, within a capped enclosure even for
                // small nets, turns it (#24948).
                let sign = if kind == Kind::Solid {
                    crate::kernel::solid_faces_out(&brep, shell)
                } else {
                    crate::kernel::shell_volume_positive_at_its_place(&brep, shell, cavity)
                };
                let Ok(positive) = sign else {
                    sides_known = false;
                    continue;
                };
                if positive == cavity {
                    let Some(Shell::Faces { faces, .. }) = brep.shells.get_mut(shell) else { return Err("shell reference".into()) };
                    for side in faces {
                        side.forward = !side.forward;
                    }
                    flipped_shells = true;
                    if !cavity {
                        notes.push("solid turned outward: its shells faced inward".to_string());
                    }
                }
            }
        }
        if reoriented || flipped_shells {
            // Face order is unchanged; shell sides also determine the edge/vertex walk.
            let part = brep.canonical().map_err(|e| e.to_string())?;
            edge_origin = part.edges.iter().map(|&e| edge_origin.get(e as usize).copied().ok_or("edge reference")).collect::<Result<_, _>>()?;
            brep = part.brep;
        }
        // Trim construction returns a continuous lift on a periodic surface. Only now, with
        // the whole body mutable, can its crossed cuts become edges and its trim pieces be
        // moved into the base period. An internal seam used on both sides is replaced rather
        // than retained as a boundary that would divide the same material into sliver faces.
        seat_seam_trims(&mut brep);
        let (completion, skipped) = match pcurve::complete_periodic_seams_noted(&brep) {
            Ok((completion, None)) => (completion, None),
            // The completion failed, or was made and failed the import's checks. A face whose
            // trims lie past its closed spline surface's range is then put on the same surface
            // started elsewhere, off the face ([`start_patches_off_faces`]), which leaves it
            // nothing to complete; that body is taken where it needs no completion or its
            // completion is used. Otherwise the first answer stands.
            first => {
                let mut started = brep.clone();
                let moved = start_patches_off_faces(&mut started);
                match (moved > 0).then(|| pcurve::complete_periodic_seams_noted(&started)) {
                    Some(Ok((completion, None))) => {
                        brep = started;
                        notes.push(format!("{moved} closed spline patches started elsewhere, off the face across their seam"));
                        (completion, None)
                    }
                    _ => first.map_err(|e| e.to_string())?,
                }
            }
        };
        if let Some(why) = skipped {
            // A face kept with a trim wholly past its closed surface's range (lifted a period
            // round) is measured on the surface's continuation past its range, not on the
            // surface: refused, the face named, rather than kept as a closed body of the wrong
            // volume.
            if let Some(f) = face_with_trim_past_range(&brep) {
                if let Some(o) = face_origin.get(f) {
                    reading.named.push(*o);
                }
                return Err(format!(
                    "the seams of faces on closed surfaces were not completed ({why}), and a trim of face {f} lies wholly past its surface's range"
                ));
            }
            // The body keeps its imported trims, which passed every check; say so rather than
            // leave a reader to find that its round faces were not tidied along their seams.
            notes.push(format!("the seams of faces on closed surfaces were not completed, the body keeps its imported trims ({why})"));
        }
        if let Some((mut completed, from)) = completion {
            // The completion raises a vertex to several times its gap, past what a record may
            // carry. The most it may carry covers every gap up to [`MAX_TOLERANCE`]; the record
            // check below names a larger one.
            let raised = completed.vertices.iter_mut().map(|v| &mut v.tolerance).chain(completed.edges.iter_mut().map(|e| &mut e.tolerance));
            for tolerance in raised {
                *tolerance = tolerance.min(MAX_TOLERANCE);
            }
            face_origin = from
                .iter()
                .map(|&i| face_origin.get(i).copied().ok_or_else(|| pcurve::PeriodicSeamError::InputFaceLost(i).to_string()))
                .collect::<R<Vec<_>>>()?;
            turned_faces =
                from.iter().enumerate().filter(|(_, i)| turned_faces.contains(&(**i as u32))).map(|(i, _)| index(i)).collect::<R<Vec<_>>>()?;
            brep = completed;
            edge_origin = Vec::new();
        }
        // Only now, each face divided at its surface's seam, are the loops of every face within
        // its surface's range.
        let smooth_pieces = keep_smooth_pieces(&mut brep, self.stated)?;
        if smooth_pieces > 0 {
            notes.push(format!("{smooth_pieces} spline faces kept to the piece of their surface between creases beyond them"));
        }
        solidcore_ops::record_check::validate_file(&brep, self.source_bytes)
            .map_err(|e| if e.contains("the file is valid but too large") { e } else { format!("the record is invalid: {e}") })?;
        cover_use_ends(&mut brep, self.stated);
        // A disagreement on a face names the file's face too, so a reader can leave it out.
        solidcore_ops::record_check::agreement(&brep).map_err(|e| {
            use solidcore_ops::record_check::Record;
            if let Record::Face(f) | Record::Use { face: f, .. } | Record::VertexLoop { face: f, .. } | Record::Loop { face: f, .. } = e.record
                && let Some(o) = face_origin.get(f as usize)
            {
                reading.named.push(*o);
                if matches!(e.problem, solidcore_ops::record_check::Problem::Empty { .. }) {
                    reading.empty.push(*o);
                }
            }
            disagreement(&e, &face_origin)
        })?;
        let loose = self.tolerance_for_loose_edges();
        if loose > brep.tolerance {
            brep.tolerance = loose;
            for edge in &mut brep.edges {
                edge.tolerance = edge.tolerance.max(loose);
            }
            for vertex in &mut brep.vertices {
                vertex.tolerance = vertex.tolerance.max(loose);
            }
        }
        // A surface model's closed shells are each read as a solid; one that is a hollow of
        // another is made one now that the record is whole. The rest is as it was if the record
        // with the hollow in it does not hold.
        let mut shell_as_listed = Vec::new();
        if kind == Kind::Model
            && let Some(part) = hollows::with_hollows(&brep)?
            && solidcore_ops::record_check::validate_file(&part.brep, self.source_bytes).is_ok()
        {
            let faces: Option<Vec<_>> = part.faces.iter().map(|&f| face_origin.get(f as usize).copied()).collect();
            let edges: Option<Vec<_>> = match edge_origin.is_empty() {
                true => Some(Vec::new()),
                false => part.edges.iter().map(|&e| edge_origin.get(e as usize).copied()).collect(),
            };
            if let (Some(faces), Some(edges)) = (faces, edges) {
                if !part.faces.is_sorted() {
                    let mut listed = vec![0; brep.faces.len()];
                    for (s, shell) in brep.shells.iter().enumerate() {
                        let Shell::Faces { faces, .. } = shell else { continue };
                        for side in faces {
                            if let Some(slot) = listed.get_mut(side.face as usize) {
                                *slot = index(s)?;
                            }
                        }
                    }
                    shell_as_listed = part.faces.iter().filter_map(|&f| listed.get(f as usize).copied()).collect();
                }
                let turned: HashSet<u32> = turned_faces.iter().copied().collect();
                turned_faces = part.faces.iter().enumerate().filter(|(_, f)| turned.contains(f)).map(|(i, _)| index(i)).collect::<R<Vec<_>>>()?;
                (brep, face_origin, edge_origin) = (part.brep, faces, edges);
            }
        }
        let enclosing_shell_first = kind == Kind::Voids && sides_known && brep.shells.len() > 1;
        Ok(Solid {
            item,
            name,
            product: None,
            brep,
            face_origin,
            edge_origin,
            sheet,
            notes,
            turned: turned_faces,
            enclosing_shell_first,
            shell_as_listed,
        })
    }

    /// Leaves out the voids of a solid with voids that enclose no volume: a shell after the first
    /// whose faces are all planar and all lie in one plane, a flat sheet written on both sides (as
    /// mesh converters write a cavity of no thickness). It bounds no material, and its faces,
    /// coincident two by two round the edges they share, have no radial order there: the body
    /// was refused for want of one (#15018). The number left out.
    fn drop_flat_voids(&self, shells: &mut Vec<Vec<(u32, bool)>>, kind: Kind) -> R<usize> {
        if kind != Kind::Voids || shells.len() < 2 {
            return Ok(0);
        }
        let mut flat = Vec::new();
        for (s, shell) in shells.iter().enumerate() {
            flat.push(s > 0 && self.is_flat_shell(shell)?);
        }
        let dropped = flat.iter().filter(|&&f| f).count();
        if dropped > 0 {
            let all = std::mem::take(shells);
            *shells = all.into_iter().zip(flat).filter_map(|(shell, f)| (!f).then_some(shell)).collect();
        }
        Ok(dropped)
    }

    /// Whether every face of `shell` is planar and every point of its edges and vertex loops lies
    /// within the tolerance of the first face's plane. A planar face whose boundary lies in that
    /// plane lies in it, so the shell encloses no volume.
    fn is_flat_shell(&self, shell: &[(u32, bool)]) -> R<bool> {
        let Some(&(first, _)) = shell.first() else { return Ok(false) };
        let face = self.faces.get(first as usize).ok_or("face reference")?;
        let Some((origin, normal)) = plane_frame(&face.surface) else { return Ok(false) };
        let off = |p: Vec3| (p - origin).dot(normal).abs() > self.tol;
        for &(f, _) in shell {
            let face = self.faces.get(f as usize).ok_or("face reference")?;
            if plane_frame(&face.surface).is_none() {
                return Ok(false);
            }
            for bound in &face.loops {
                match bound {
                    Bound::Vertex(v) => {
                        if off(v3(self.point(*v)?)) {
                            return Ok(false);
                        }
                    }
                    Bound::Edges(es) => {
                        for &(e, _) in es {
                            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                            let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                            let [lo, hi] = edge.interval;
                            for k in 0..=8 {
                                let p = c.point(lo + (hi - lo) * f64::from(k) / 8.0).ok_or("edge point")?;
                                if off(p) {
                                    return Ok(false);
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(true)
    }

    /// Leaves out each face that is no wider than the tolerance: one loop whose two open edges
    /// are the same curve record over the same interval between the same two vertices (its two
    /// sides one line), its other edges closed edges whose curves stay within the tolerance of
    /// their vertex. Such a face is a wall an outline makes where it runs out and back along
    /// itself (a hairpin some exporters write, tangency-labs/solidcore#3292's [T-24]); kept, its
    /// two sides are coincident edges of one face (`SmFace` tests #33 and #34) and the body
    /// fails the check before any operation. Left out, its closed edges (points at the
    /// tolerance) drop out of the faces beside it (a face they alone bound, the wall's cap, goes
    /// too), and its two sides, each now used by one face, are one edge
    /// ([`Self::merge_twin_edges`]). Faces are renumbered in `shells`. Returns how many walls were
    /// left out.
    ///
    /// [T-24]: https://tickets.solidcraft.io/t/24
    fn drop_hairpin_faces(&mut self, shells: &mut [Vec<(u32, bool)>]) -> R<usize> {
        let mut gone: Vec<usize> = Vec::new();
        let mut points: HashSet<u32> = HashSet::new();
        for (fi, face) in self.faces.iter().enumerate() {
            let [Bound::Edges(es)] = face.loops.as_slice() else { continue };
            let (mut open, mut closed): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
            for &(e, _) in es {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let [a, b] = edge.vertices;
                if a == b { closed.push(e) } else { open.push(e) }
            }
            let [x, y] = open.as_slice() else { continue };
            let (ex, ey) = (self.edges.get(*x as usize).ok_or("edge reference")?, self.edges.get(*y as usize).ok_or("edge reference")?);
            let same_ends = {
                let ([a, b], [c, d]) = (ex.vertices, ey.vertices);
                (a == c && b == d) || (a == d && b == c)
            };
            if x == y || !same_ends || ex.curve != ey.curve || ex.interval != ey.interval {
                continue;
            }
            let mut narrow = true;
            for &e in &closed {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let at = v3(self.point(edge.vertices[0])?);
                let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
                let [lo, hi] = edge.interval;
                for k in 0..=32 {
                    let p = c.point(lo + (hi - lo) * f64::from(k) / 32.0).ok_or("edge point")?;
                    if !(p.dist(at) <= self.tol) {
                        narrow = false;
                    }
                }
            }
            if narrow {
                gone.push(fi);
                points.extend(closed);
            }
        }
        if gone.is_empty() {
            return Ok(0);
        }
        let walls = gone.len();
        // A face bounded by those closed edges alone (the wall's cap, inside the outline's
        // excursion) is no wider than the tolerance either: it goes too.
        for (fi, face) in self.faces.iter().enumerate() {
            let edge_loops: Vec<&Vec<(u32, bool)>> = face
                .loops
                .iter()
                .filter_map(|l| match l {
                    Bound::Edges(es) => Some(es),
                    Bound::Vertex(_) => None,
                })
                .collect();
            if !gone.contains(&fi) && !edge_loops.is_empty() && edge_loops.iter().all(|es| es.iter().all(|(e, _)| points.contains(e))) {
                gone.push(fi);
            }
        }
        // The closed edges out of every other loop. A hole of nothing else (the outline's
        // excursion seen from the face it runs into) goes with them; an outer loop of nothing
        // else keeps its face whole.
        for (fi, face) in self.faces.iter_mut().enumerate() {
            if gone.contains(&fi) {
                continue;
            }
            let outer = face.outer.unwrap_or(0);
            let mut kept = Vec::new();
            let mut new_outer = None;
            for (k, mut l) in std::mem::take(&mut face.loops).into_iter().enumerate() {
                if let Bound::Edges(es) = &mut l {
                    if es.iter().all(|(e, _)| points.contains(e)) {
                        if k != outer {
                            continue;
                        }
                    } else {
                        es.retain(|(e, _)| !points.contains(e));
                    }
                }
                if k == outer && face.outer.is_some() {
                    new_outer = Some(kept.len());
                }
                kept.push(l);
            }
            face.loops = kept;
            if face.outer.is_some() {
                face.outer = new_outer;
            }
        }
        // The faces out, the rest renumbered in the shells.
        let mut new_index: Vec<Option<u32>> = Vec::new();
        let mut next = 0u32;
        for fi in 0..self.faces.len() {
            if gone.contains(&fi) {
                new_index.push(None);
            } else {
                new_index.push(Some(next));
                next += 1;
            }
        }
        let mut k = 0usize;
        self.faces.retain(|_| {
            let keep = !gone.contains(&k);
            k += 1;
            keep
        });
        for shell in shells.iter_mut() {
            shell.retain_mut(|(f, _)| match new_index.get(*f as usize).copied().flatten() {
                Some(n) => {
                    *f = n;
                    true
                }
                None => false,
            });
        }
        Ok(walls)
    }

    /// Edges the file writes twice: two EDGE_CURVEs on the same two vertices and the same curve
    /// record over the same interval (equal, not near), each used by one face of the solid. The
    /// faces share one boundary, so they share one edge: the second is the first, run the way its vertices run against the first's. An edge used more than once, or one whose
    /// twin is another curve, is left as the file has it. Returns how many.
    fn merge_twin_edges(&mut self) -> R<usize> {
        let mut uses: HashMap<u32, usize> = HashMap::new();
        for face in &self.faces {
            for l in &face.loops {
                if let Bound::Edges(es) = l {
                    for (e, _) in es {
                        *uses.entry(*e).or_default() += 1;
                    }
                }
            }
        }
        let mut by_vertices: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for (&e, &n) in &uses {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let [a, b] = edge.vertices;
            if n == 1 && a != b {
                by_vertices.entry((a.min(b), a.max(b))).or_default().push(e);
            }
        }
        let mut pairs: Vec<(u32, u32)> =
            by_vertices.into_values().filter_map(|mut v| if let [a, b] = v.as_mut_slice() { Some((*a.min(b), *a.max(b))) } else { None }).collect();
        pairs.sort_unstable();
        // Each edge is in at most one pair, so no redirect meets another: all are applied in one pass.
        let mut redirect: HashMap<u32, (u32, bool)> = HashMap::new();
        for (a, b) in pairs {
            let (ea, eb) = (self.edges.get(a as usize).ok_or("edge reference")?, self.edges.get(b as usize).ok_or("edge reference")?);
            let against = ea.vertices[0] != eb.vertices[0];
            // Only the same curve record over the same interval: the two edges then coincide
            // exactly, and nothing is decided by how near two different curves come.
            if ea.curve != eb.curve || ea.interval != eb.interval {
                continue;
            }
            redirect.insert(b, (a, against));
        }
        for face in &mut self.faces {
            for l in &mut face.loops {
                if let Bound::Edges(es) = l {
                    for u in es.iter_mut() {
                        if let Some(&(a, against)) = redirect.get(&u.0) {
                            *u = (a, u.1 != against);
                        }
                    }
                }
            }
        }
        Ok(redirect.len())
    }

    /// A loop that walks a line, or lines that branch like a tree, out and back, where the way out
    /// is on one edge and the way back on another of the same vertices, curve record and interval
    /// (a bore or a cavity that touches a flat face along a line writes the loop so), and each of
    /// the two edges is also used by exactly one other face. The loop is a slit of no area, so it
    /// is rewritten to use one edge of each two twice, and the other faces then share the other
    /// edge: the pairing a file that writes the slit as one edge has. Without this the loop is not
    /// seen as a slit and the shell reads as contradictory. The line may be in several pieces, each
    /// with two edges of its own (#37222); a piece may also be one edge walked both ways.
    /// Returns how many loops were rewritten.
    fn pair_slit_edges(&mut self) -> R<usize> {
        let mut uses: HashMap<u32, Vec<(usize, usize, usize)>> = HashMap::new();
        for (fi, face) in self.faces.iter().enumerate() {
            for (li, l) in face.loops.iter().enumerate() {
                if let Bound::Edges(es) = l {
                    for (pos, (e, _)) in es.iter().enumerate() {
                        uses.entry(*e).or_default().push((fi, li, pos));
                    }
                }
            }
        }
        let mut work: Vec<SlitTwins> = Vec::new();
        let mut touched: HashSet<u32> = HashSet::new();
        let mut count = 0;
        for (fi, face) in self.faces.iter().enumerate() {
            for (li, l) in face.loops.iter().enumerate() {
                let Bound::Edges(es) = l else { continue };
                let Some(pairs) = self.slit_twins(es)? else { continue };
                let mut found = Vec::new();
                for (at, x, y, against) in pairs {
                    let (Some(ux), Some(uy)) = (uses.get(&x), uses.get(&y)) else { break };
                    if ux.len() != 2 || uy.len() != 2 || touched.contains(&x) || touched.contains(&y) {
                        break;
                    }
                    // Each edge's other use is a different face's, and not this loop's twin.
                    let other = |u: &Vec<(usize, usize, usize)>| u.iter().find(|&&(f, l, _)| !(f == fi && l == li)).copied();
                    let (Some(ox), Some(oy)) = (other(ux), other(uy)) else { break };
                    if ox.0 == fi || oy.0 == fi || ox.0 == oy.0 {
                        break;
                    }
                    found.push(SlitTwins { at: (fi, li, at), other: oy, x, y, against });
                }
                // All of the loop's pieces or none: half a slit is no slit.
                if found.len().saturating_mul(2) != es.len().saturating_sub(walked_twice(es)) {
                    continue;
                }
                touched.extend(found.iter().flat_map(|t| [t.x, t.y]));
                work.extend(found);
                count += 1;
            }
        }
        for SlitTwins { at, other, x, y, against } in work {
            // The other face that used y now uses x, run the way its vertices run against x's, and
            // this loop's use of x becomes a use of y, so the loop is y out and y back.
            for ((fi, li, pos), edge) in [(other, x), (at, y)] {
                let face = self.faces.get_mut(fi).ok_or("face reference")?;
                if let Some(Bound::Edges(es)) = face.loops.get_mut(li)
                    && let Some(u) = es.get_mut(pos)
                {
                    *u = (edge, u.1 != against);
                }
            }
        }
        Ok(count)
    }

    /// The pairs of edges the loop `es` runs out on one and back on the other of (the place of the
    /// first in the loop, the two edges, whether the second runs against the first), where the loop
    /// with each pair made one edge walks a tree out and back ([`Self::walks_a_tree`]); `None`
    /// where it has no such pair or is another loop.
    fn slit_twins(&self, es: &[(u32, bool)]) -> R<Option<Vec<(usize, u32, u32, bool)>>> {
        let mut between: HashMap<[u32; 2], Vec<usize>> = HashMap::new();
        for (at, (e, _)) in es.iter().enumerate() {
            let [a, b] = self.edges.get(*e as usize).ok_or("edge reference")?.vertices;
            between.entry([a.min(b), a.max(b)]).or_default().push(at);
        }
        let mut pairs = Vec::new();
        let mut one = es.to_vec();
        for (ends, ats) in between {
            let [i, j] = ats.as_slice() else { return Ok(None) };
            let (Some(&(x, dx)), Some(&(y, dy))) = (es.get(*i), es.get(*j)) else { return Ok(None) };
            if x == y {
                continue;
            }
            let (ex, ey) = (self.edges.get(x as usize).ok_or("edge reference")?, self.edges.get(y as usize).ok_or("edge reference")?);
            let against = ex.vertices[0] != ey.vertices[0];
            // Only the same curve record over the same interval: the two edges then coincide
            // exactly. Out along one, back along the other: the two uses run against each other
            // on the line.
            if ends[0] == ends[1] || ex.curve != ey.curve || ex.interval != ey.interval || (dx == dy) != against {
                return Ok(None);
            }
            if let Some(u) = one.get_mut(*j) {
                *u = (x, dy != against);
            }
            pairs.push((*i, x, y, against));
        }
        pairs.sort_unstable();
        Ok((!pairs.is_empty() && self.walks_a_tree(&one)?).then_some(pairs))
    }

    /// Orient a closed manifold shell by exact shared-edge parity. Across an edge,
    /// the two physical traversals oppose: equal directions require opposite flips.
    /// An already coherent shell keeps its sides, including a nonmanifold shell and one whose
    /// line where four faces meet is written as two edges paired either way; an inconsistent
    /// nonmanifold or disconnected shell has no supported repair.
    fn orient_shell(&self, shell: &mut [(u32, bool)]) -> R<bool> {
        let mut uses: BTreeMap<u32, Vec<(usize, bool)>> = BTreeMap::new();
        for (side, &(f, forward)) in shell.iter().enumerate() {
            let face = self.faces.get(f as usize).ok_or("face reference")?;
            for bound in &face.loops {
                if let Bound::Edges(edges) = bound {
                    for &(edge, along) in edges {
                        uses.entry(edge).or_default().push((side, along == forward));
                    }
                }
            }
        }
        // An edge the file writes twice where four faces meet along one line (two edges on the
        // same vertices, interval and curve, each used by two of them) counts as one edge: the
        // file may pair the faces across the twins either way, and the sides are coherent where
        // the line's uses cancel.
        let mut twins: HashMap<[u32; 2], Vec<u32>> = HashMap::new();
        let mut pooled: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
        for (&e, sides) in &uses {
            let edge = self.edges.get(e as usize).ok_or("edge reference")?;
            let same = twins.entry(edge.vertices).or_default();
            let twin =
                same.iter().copied().find(|t| self.edges.get(*t as usize).is_some_and(|t| t.interval == edge.interval && t.curve == edge.curve));
            let key = twin.unwrap_or_else(|| {
                same.push(e);
                e
            });
            let along = sides.iter().filter(|(_, forward)| *forward).count();
            let count = pooled.entry(key).or_default();
            *count = (count.0 + along, count.1 + sides.len().saturating_sub(along));
        }
        if pooled.values().all(|(along, against)| along == against) {
            return Ok(false);
        }
        let mut adjacent: BTreeMap<usize, Vec<(usize, bool)>> = BTreeMap::new();
        for sides in uses.values() {
            let [(a, along_a), (b, along_b)] = sides.as_slice() else {
                return Err(unsupported("orienting an inconsistent shell with a nonmanifold edge"));
            };
            let opposite = along_a == along_b;
            adjacent.entry(*a).or_default().push((*b, opposite));
            adjacent.entry(*b).or_default().push((*a, opposite));
        }
        let mut flips = BTreeMap::new();
        let mut started = false;
        for seed in 0..shell.len() {
            if flips.contains_key(&seed) {
                continue;
            }
            if started {
                return Err(unsupported("orienting an inconsistent shell with disconnected faces"));
            }
            started = true;
            let mut pending = vec![(seed, false)];
            while let Some((side, flip)) = pending.pop() {
                if let Some(&known) = flips.get(&side) {
                    if known != flip {
                        return Err(unsupported("a shell with contradictory edge orientations"));
                    }
                    continue;
                }
                flips.insert(side, flip);
                for &(next, opposite) in adjacent.get(&side).into_iter().flatten() {
                    pending.push((next, flip != opposite));
                }
            }
        }
        for (side, (_, forward)) in shell.iter_mut().enumerate() {
            let flip = flips.get(&side).ok_or("face side reference")?;
            *forward ^= *flip;
        }
        Ok(true)
    }

    /// Every edge of the shell's faces used at least twice among them.
    fn closed(&self, shell: &[(u32, bool)]) -> bool {
        let mut count: HashMap<u32, u32> = HashMap::new();
        for &(f, _) in shell {
            for l in self.faces.get(f as usize).map(|f| f.loops.as_slice()).unwrap_or(&[]) {
                if let Bound::Edges(es) = l {
                    for (e, _) in es {
                        *count.entry(*e).or_default() += 1;
                    }
                }
            }
        }
        count.values().all(|n| *n >= 2)
    }

    /// The face's loops, outer first (the rest in the file's order).
    fn loop_order(&self, f: usize) -> Vec<usize> {
        let Some(face) = self.faces.get(f) else { return Vec::new() };
        let outer = face.outer.unwrap_or(0);
        std::iter::once(outer).chain((0..face.loops.len()).filter(|l| *l != outer)).collect()
    }

    /// A face's box on its label over its edge loops (`crate::kernel::form::extent`), a boundary
    /// point on a pole within the face's tolerance (the largest of its edges' and vertices': a
    /// cone's apex or a sphere's pole a file places a few µm off); `None` where the boundary does
    /// not project onto it.
    fn face_extent(&self, fi: usize) -> R<Option<[[f64; 2]; 2]>> {
        self.loops_extent(fi, None)
    }

    /// [`Self::face_extent`] over the face's loop `only` alone where given: each loop is followed
    /// from its own first point, so a loop's box is wider than a turn only where the loop itself
    /// goes round its axis more than once (a thread's helix and back).
    fn loops_extent(&self, fi: usize, only: Option<usize>) -> R<Option<[[f64; 2]; 2]>> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        let vertex_tolerance = |v: u32| self.vertices.get(v as usize).map(|x| x.tolerance).ok_or("vertex reference");
        let (mut boundary, mut reach) = (Vec::new(), self.tol);
        for (li, l) in face.loops.iter().enumerate() {
            if only.is_some_and(|o| o != li) {
                continue;
            }
            let es = match l {
                Bound::Edges(es) => es,
                Bound::Vertex(v) => {
                    reach = reach.max(vertex_tolerance(*v)?);
                    continue;
                }
            };
            let mut b = Vec::new();
            for &(e, forward) in es {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                let [v0, v1] = edge.vertices;
                reach = reach.max(edge.tolerance).max(vertex_tolerance(v0)?).max(vertex_tolerance(v1)?);
                b.push((&edge.curve, edge.interval, forward));
            }
            boundary.push(b);
        }
        Ok(crate::kernel::form::extent(&face.surface, &boundary, reach, face.sided))
    }

    /// The pcurves of a face's edge loops (in its edge-loop order), its domain, whether it was
    /// turned over, and its NURBS form. Picks the outer loop when the file
    /// marks none (or marks one that another loop encloses), and turns the face over when its
    /// outer loop runs clockwise about the natural normal on a surface where that cannot be a
    /// face's outer boundary.
    /// Loops that touch at one vertex are then one loop through it ([`touching::join`]).
    fn face_pcurves(&mut self, fi: usize) -> R<(Vec<Vec<Curve2>>, [[f64; 2]; 2], bool, Option<BSurface>)> {
        let face = self.faces.get(fi).ok_or("face reference")?;
        let label = face.surface.clone();
        let face_given = face.given.clone();
        let edge_loops: Vec<Vec<(u32, bool)>> = face
            .loops
            .iter()
            .filter_map(|l| match l {
                Bound::Edges(es) => Some(es.clone()),
                Bound::Vertex(_) => None,
            })
            .collect();
        // Which loop index in `face.loops` each edge loop is.
        let positions: Vec<usize> = face.loops.iter().enumerate().filter(|(_, l)| matches!(l, Bound::Edges(_))).map(|(i, _)| i).collect();
        let tol = self.tol;
        // A cylinder, cone, sphere, torus or revolution on its NURBS form, over the extent of its
        // boundary on its label; then every pcurve on the forms.
        let form = match crate::kernel::form::frame_of(&label) {
            Some(_) => {
                let extent = match face.extent {
                    Some(e) => Some(e),
                    None => self.face_extent(fi)?,
                };
                let extent = extent.ok_or_else(|| unsupported("a face whose boundary does not lie on its surface"))?;
                let turns = (extent[0][1] - extent[0][0]) / TAU;
                let (f, d) = if crate::kernel::form::winds(extent) {
                    if !matches!(label, BSurface::Cylinder { .. } | BSurface::Cone { .. }) {
                        return Err(unsupported(format!(
                            "a face that winds {turns:.1} turns about its axis on a surface that is not a cylinder or a cone"
                        )));
                    }
                    // The form ends where the boundary does to a tenth of the tolerance, as the
                    // pcurves on it follow their edges ([`wound`]): on one that ends a whole
                    // tolerance short, the edges past its end lie as far off it, and that is all
                    // the tolerance they have. (All of it where the form has no quarter left.)
                    let on_form = |reach: f64| crate::kernel::form::wound_surface(&label, extent, reach);
                    on_form(wound::LIFT * tol).or_else(|| on_form(tol)).ok_or_else(|| {
                        unsupported(format!(
                            "a face that winds {turns:.1} turns about its axis, past the {} a form takes",
                            crate::kernel::form::MAX_WOUND_QUARTERS / 4
                        ))
                    })?
                } else {
                    crate::kernel::form::surface_within(&label, extent, tol).ok_or_else(|| unsupported("a face of more than one turn"))?
                };
                Some((f, d, extent))
            }
            None => None,
        };
        let (mut form, box_on_form, extent) = match form {
            Some((f, d, e)) => (Some(f), Some(d), Some(e)),
            None => (None, None, None),
        };
        let mut surface = form.clone().unwrap_or_else(|| label.clone());
        // A face that winds round its axis more than a turn is on a form that does not close:
        // no analytic surface has it (SMLib's cylinder is one turn), so it is a spline face.
        let wound = extent.is_some_and(crate::kernel::form::winds);
        let mut extended = false;
        // How far each edge lies off this surface, so its closed form is checked at that.
        self.measure_edges(&label, &edge_loops, box_on_form.filter(|_| !wound), face.loops.len())?;
        // The producer's own pcurves, on a face with no form of its own, where its bounds are
        // still those they were given on ([`Assembly::add_face_with_pcurves`]).
        let given = match (&form, face_given) {
            (None, Some(g)) if g.loops == edge_loops && g.surface == label => Some(g.pcurves),
            _ => None,
        };
        // Closed forms where the geometry has them; the kernel makes the rest (`trims`).
        let fit = self.pcurve_tolerance();
        let mut exact = pcurve::exact_pcurves(&surface, &uses_of(&self.edges, &edge_loops, None)?, fit, box_on_form).map_err(|e| e.to_string())?;
        // The producer's pcurve of each use with no closed form, where it gives one.
        let mut took_given = false;
        for ((l, g), es) in exact.iter_mut().zip(given.iter().flatten()).zip(&edge_loops) {
            for ((pc, g), &(e, _)) in l.iter_mut().zip(g).zip(es) {
                // A use of an edge on a NURBS form runs in the form's parameter, not the curve's.
                let on_form = self.edges.get(e as usize).is_none_or(|x| x.form.is_some());
                if pc.is_none()
                    && !on_form
                    && let Some(c) = g
                {
                    *pc = Some(c.clone());
                    took_given = true;
                }
            }
        }
        // A straight or round edge of a swept wall that the file's rounding leaves off it: its
        // closed form is taken as far off as the edge lies, and `raise_edges` covers the gap.
        // Only on the second read of a refused body ([`Assembly::finish`]).
        let loosened = self.loose_walls && form.is_none() && is_swept_wall(&surface) && self.loose_forms(&surface, &edge_loops, &mut exact)?;
        // A form ends on the quarter line its face's boundary runs past by up to the tolerance,
        // so an edge that lies wholly past that line (a few µm of a tube circle beyond it) has no
        // closed form on it, and the kernel's trims are made for an edge off their surface. Its
        // closed form is taken on the face's form not cut short (the same quarter grid, so the
        // same parameters), and put on the range below as the others are ([`onto_form`]).
        let mut uncut_forms = false;
        if !wound
            && exact.iter().flatten().any(Option::is_none)
            && let (Some(e), Some(_)) = (extent, &form)
            && let Some((uncut, d)) = crate::kernel::form::surface_within(&label, e, 0.0)
        {
            let wide = pcurve::exact_pcurves(&uncut, &uses_of(&self.edges, &edge_loops, None)?, fit, Some(d)).map_err(|e| e.to_string())?;
            for (l, w) in exact.iter_mut().zip(wide) {
                for (pc, w) in l.iter_mut().zip(w) {
                    if pc.is_none() && w.is_some() {
                        *pc = w;
                        uncut_forms = true;
                    }
                }
            }
        }
        // On a form of many turns a closed form does not say which turn each of its ends is on:
        // an arc's two ends came out turns apart. An edge that goes round the axis (an arc, a
        // helix) takes its pcurve from its own angle, followed ([`wound::pcurve`]); a ruling,
        // at one angle, keeps its closed form, which the loop's unwinding moves by whole turns.
        if wound {
            for (l, given) in edge_loops.iter().zip(exact.iter_mut()) {
                for (&(e, _), pc) in l.iter().zip(given.iter_mut()) {
                    if !matches!(self.edges.get(e as usize).map(|x| &x.curve), Some(BCurve::Line { .. })) {
                        *pc = None;
                    }
                }
            }
        }

        // Without a kernel, a use with neither is refused below with why.
        let missing = exact.iter().flatten().any(Option::is_none);
        // Closed forms taken on the uncut form, and the producer's pcurves, are given as they
        // are: made again on the form, they would have none.
        // A maker that does not take every such use is as none.
        let trims = self.trims.filter(|t| {
            exact.iter().zip(&edge_loops).all(|(pcs, es)| {
                pcs.iter().zip(es).all(|(pc, &(e, _))| pc.is_some() || self.edges.get(e as usize).is_some_and(|x| t.takes(&label, &x.curve)))
            })
        });
        let made = match trims {
            _ if (uncut_forms || took_given || loosened) && !missing => {
                Some(exact.iter().map(|l| l.iter().cloned().collect::<Option<Vec<_>>>()).collect::<Option<Vec<_>>>().ok_or("a closed form")?)
            }
            // A face that winds round its axis is on a form SMLib's trims hop sheets on.
            _ if wound && missing => Some(self.wound_pcurves(&label, &edge_loops, &exact)?),
            Some(trims) if missing => {
                let domain = match box_on_form {
                    Some(d) => d,
                    None => match natural_box(&surface) {
                        Some(d) => d,
                        // An unbounded surface (a plane) is bounded where the face is: its
                        // boundary's box, with room round it.
                        None => self
                            .face_extent(fi)?
                            .and_then(|e| bounded_by(&surface, e, tol))
                            .ok_or_else(|| unsupported("a face on an unbounded surface without closed-form pcurves"))?,
                    },
                };
                Some(trims.trims(&self.trim_face(&label, form.as_ref(), domain, &edge_loops, exact)?)?)
            }
            _ => None,
        };
        let mut pcs =
            pcurve::pcurves_within(&surface, &uses_of(&self.edges, &edge_loops, made.as_ref())?, fit, box_on_form).map_err(|e| e.to_string())?;
        // A spline face's trim that lies far off its edge (the kernel's drop settled on another part
        // of the surface) is made again by following the edge along the surface.
        if form.is_none() {
            tracked::retrack(&surface, &self.edges, &edge_loops, &mut pcs)?;
        }
        // Each loop's uses are moved by whole turns (four form parameters) to run on from one
        // another, on the form that does not close.
        if wound {
            let range = match solidcore_ops::label::surface_natural(&surface).first() {
                Some(Natural::Range(a, b)) => [*a, *b],
                _ => return Err(unsupported("a face that winds round a surface that closes on itself")),
            };
            wound::unwind(&edge_loops, &mut pcs, range)?;
        }
        // A form ends on a quarter line its face's boundary runs past by up to the tolerance: the
        // pcurves are put on its range, as the face's domain is ([`face_domain`]), and the edges'
        // tolerances cover the move.
        // A cylinder or cone NURBS form is exact and linear in height (`v`). When a fitted smooth
        // pcurve's control polygon dips slightly past the form's height range (for example, a cubic
        // Bezier tangent to `v_min` on an obliquely trimmed cone), extending the linear `v` span
        // covers the control polygon exactly instead of shifting a joint group and creating an
        // artificial edge gap.
        if let (Some(f), Some(mut e)) = (form.as_ref(), extent)
            && !wound
            && let Some((wider_form, wider_v)) = widen_linear_height_form(&label, f, e, tol, &pcs)
        {
            e[1] = wider_v;
            form = Some(wider_form.clone());
            surface = wider_form;
            onto_form(&surface, &label, e, tol, &mut pcs);
        } else if let (Some(f), Some(e)) = (&form, extent) {
            onto_form(f, &label, e, tol, &mut pcs);
        }
        // A spline face's pcurve may end a little past the patch's knot range (a closed form
        // whose ends are where the edge's own lie, up to its tolerance past the corner): put on
        // the range, as the face's domain is, where that moves the surface within the edge's
        // tolerance ([`onto_knots`]).
        if form.is_none() {
            let tolerances = edge_loops
                .iter()
                .map(|l| {
                    l.iter().map(|&(e, _)| self.edges.get(e as usize).map(|x| x.tolerance).ok_or("edge reference")).collect::<Result<Vec<_>, _>>()
                })
                .collect::<Result<Vec<_>, _>>()?;
            onto_knots(&surface, &tolerances, &mut pcs);
            // Pcurves still past the range (moving them would move the surface more than their
            // edges' tolerance) are on the patch continued to reach them ([`extend`]).
            if let Some(longer) = extend::extended(&surface, pcurve_box(&pcs), tol) {
                surface = longer;
                extended = true;
                self.patches_extended += 1;
            }
        }
        // On a surface that closes on itself a pcurve may run past the seam by its fit's
        // rounding while the uses beside it end on it: put on the range ([`onto_seam`]).
        onto_seam(&surface, &edge_loops, &mut pcs);
        self.raise_edges(&surface, &edge_loops, &mut pcs, took_given, nearest_in_closed_form(&label))?;
        // Signed areas of the loops that close in (u, v).
        let periods = natural_periods(&surface);
        // Each use starts near where the one before it ends, along a bounded direction that
        // does not wrap: a loop around a closed spline surface without a seam edge jumps across
        // its domain.
        let natural = solidcore_ops::label::surface_natural(&surface);
        // At a pole (where the surface collapses to a point across a direction, to within the
        // tolerance of the vertex the two uses meet at) a loop may jump in that direction: the
        // seam's two uses meet there a period apart, and a side collapsed to within the vertex's
        // tolerance (a corner patch with one side shrunk to a few µm) is run along between them,
        // its boundary iso line. As the record check (`brep::geometry`) takes it.
        let poles = SurfaceEval::new(&surface).ok();
        let at_pole = |uv: [f64; 2], reach: f64| -> R<bool> {
            Ok(match &poles {
                Some(e) => match e.pole_if_certified(uv, reach) {
                    Ok(p) => p.iter().any(|p| *p),
                    // A use's end past the knot range by more than the certificate covers is
                    // not shown to be at a pole: the loop is held to the stricter test below,
                    // without one, instead of losing its face (#43650).
                    Err(why) if why.contains("OffRangeBeyondReach") => false,
                    Err(why) => return Err(why),
                },
                None => false,
            })
        };
        for (l, pc) in edge_loops.iter().zip(&pcs) {
            let mut ends = Vec::with_capacity(l.len());
            for (&(_, forward), c) in l.iter().zip(pc) {
                let [a, b] = c.interval().ok_or("pcurve interval")?;
                let (s, e) = (solidcore_ops::pcurve::eval(c, a).ok_or("pcurve start")?, solidcore_ops::pcurve::eval(c, b).ok_or("pcurve end")?);
                ends.push(if forward { (s, e) } else { (e, s) });
            }
            for k in 0..ends.len() {
                let (Some((start, _)), Some((_, end))) = (ends.get(k), ends.get(if k == 0 { ends.len() - 1 } else { k - 1 })) else { continue };
                // The vertex use k starts at, where the one before it ends.
                let &(e, forward) = l.get(k).ok_or("edge use")?;
                let v = self.edges.get(e as usize).ok_or("edge reference")?.vertices;
                let v = if forward { v[0] } else { v[1] };
                let reach = self.vertices.get(v as usize).ok_or("vertex reference")?.tolerance.max(tol);
                if at_pole(*start, reach)? || at_pole(*end, reach)? {
                    continue;
                }
                for d in 0..2 {
                    // Only a bounded direction has a seam to jump; half its width is no gap.
                    let Some(Natural::Range(a, b)) = natural.get(d) else { continue };
                    if !(b - a).is_finite() {
                        continue;
                    }
                    let (Some(sd), Some(ed)) = (start.get(d), end.get(d)) else { continue };
                    if !((sd - ed).abs() <= 0.5 * (b - a)) {
                        // The two uses meet a jump apart along `d`, but the iso-line run between
                        // them lies within the vertex's tolerance of it (a narrow strip's end
                        // an exporter closed with one vertex, not an edge): the loop runs along
                        // it there, as at a pole. Certified on the iso-lines through both ends.
                        let centre = v3(self.vertices.get(v as usize).ok_or("vertex reference")?.point);
                        let within = |at: &[f64; 2]| -> bool {
                            poles.as_ref().is_some_and(|s| matches!(s.iso_within(*at, d, (*ed, *sd), centre, reach), Ok(true)))
                        };
                        if within(start) && within(end) {
                            continue;
                        }
                        // Whether the surface closes across `d` there: its two boundaries meet.
                        let ends_at = |x: f64| {
                            let mut q = *start;
                            if let Some(c) = q.get_mut(d) {
                                *c = x;
                            }
                            poles.as_ref().and_then(|s| s.point(q))
                        };
                        let closed = matches!((ends_at(*a), ends_at(*b)), (Some(p), Some(q)) if p.dist(q) <= reach);
                        // A side of a spline face the file made one vertex (a corner patch's
                        // side a few µm long, its two corners written as one): where every point
                        // of it lies within the vertex's tolerance of the vertex, the loop runs
                        // along it, as at a pole, the vertex's tolerance raised to reach along
                        // it from the loop's point there, as the record check measures it.
                        if !closed
                            && form.is_none()
                            && let Some(e) = &poles
                            && let Some(x) = self.vertices.get(v as usize)
                            && let Some(r) = side_reach(e, *start, d, [*a, *b], Vec3::from(x.point), reach)
                        {
                            if let Some(x) = self.vertices.get_mut(v as usize) {
                                x.tolerance = x.tolerance.max(r);
                            }
                            self.sides_in_vertices += 1;
                            continue;
                        }
                        // The patch started instead inside the widest gap the face's boundary
                        // leaves round it ([`reseam`]), and the face's pcurves made on that
                        // (once: a face whose loop still jumps is refused).
                        if closed && form.is_none() && !self.reseamed.contains(&fi) {
                            // Each pcurve's control hull along `d` encloses it there, so the gap
                            // the seam goes in is one no pcurve reaches into.
                            let along: Option<Vec<[f64; 2]>> = pcs.iter().flatten().map(|c| pcurve_span(c, d)).collect();
                            if let Some(moved) =
                                along.and_then(|along| reseam::gap_middle_of(&along, [*a, *b])).and_then(|at| reseam::reseamed(&surface, d, at))
                            {
                                self.reseamed.insert(fi);
                                self.faces.get_mut(fi).ok_or("face reference")?.surface = moved;
                                return self.face_pcurves(fi);
                            }
                        }
                        return Err(unsupported(if closed {
                            "a loop across a closed spline surface's seam without a seam edge".to_string()
                        } else {
                            format!(
                                "a loop that jumps across its spline surface's {} range where the surface neither closes nor collapses to a point",
                                if d == 0 { "u" } else { "v" }
                            )
                        }));
                    }
                }
            }
        }
        // The areas the loops' pcurves enclose, each within bounds the kernel proves: which loop
        // is the largest and which way each runs are decided by them, as the record check and
        // Repair decide a loop's sense, never by samples (the chords of a thin ring's long arc can
        // fall past its other side). A loop they don't decide is left the way the file has it,
        // and turned only with the whole face.
        let areas = loop_areas(&edge_loops, &pcs, periods, &[])?;
        let clockwise = |i: usize| areas.get(i).copied().flatten().and_then(|a| a.clockwise());
        let all_close = areas.iter().all(Option::is_some);
        let face = self.faces.get_mut(fi).ok_or("face reference")?;
        let marked = face.outer.and_then(|o| positions.iter().position(|p| *p == o));
        // Certainly the largest; else the file's own outer bound; else, with nothing better, the
        // one proved to enclose the most at least.
        let largest = largest_loop(&areas).or(marked).or_else(|| {
            let least = |a: LoopArea| a.size()[0];
            areas.iter().enumerate().filter_map(|(i, a)| a.map(|a| (i, least(a)))).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
        });
        let outer = match (marked, largest) {
            // A marked outer loop that closes in (u, v) but another encloses more: that one.
            (Some(m), Some(l)) if areas.get(m).copied().flatten().is_some() => l,
            (Some(m), _) => m,
            (None, Some(l)) if all_close => l,
            (None, _) => 0,
        };
        face.outer = positions.get(outer).copied();
        if wound || extended {
            face.surface = surface.clone();
        }
        let can_turn = matches!(
            surface,
            BSurface::Plane { .. } | BSurface::Cylinder { .. } | BSurface::Cone { .. } | BSurface::Spline { .. } | BSurface::RationalSpline { .. }
        );
        let outer_way = clockwise(outer);
        // A face bounded by seam uses alone (a whole torus within its two seams) has loops that
        // run each edge both ways: run backwards they are the same uses, so they say nothing of
        // the face's side. One running clockwise is run the other way; the face keeps its side.
        let seams_only = edge_loops.iter().all(|l| seam_only(l));
        let backwards = outer_way == Some(true);
        let flip = can_turn && backwards && !seams_only;
        let rerun = flip || (backwards && seams_only);
        if rerun {
            for l in &mut face.loops {
                if let Bound::Edges(es) = l {
                    reverse(es);
                }
            }
        }
        if flip {
            face.forward = !face.forward;
        }
        let mut pcs: Vec<Vec<Curve2>> = if rerun { pcs.into_iter().map(|l| l.into_iter().rev().collect()).collect() } else { pcs };
        // Whether each loop runs clockwise as it now runs, where its area proves it.
        let mut ways: Vec<Option<bool>> = (0..areas.len()).map(|i| clockwise(i).map(|way| way != rerun)).collect();
        // An inner bound written the way the outer one runs (its FACE_BOUND orientation wrong):
        // on a face whose loops all close in (u, v), each loop but the outer runs clockwise, so
        // such a loop is run the other way. Its uses and their pcurves are the same. Where the
        // outer loop's own way is not proved, nothing says which way the others are to run.
        if can_turn && !seams_only && all_close && outer_way.is_some() {
            for (i, way) in ways.iter_mut().enumerate() {
                if i == outer || *way != Some(false) {
                    continue;
                }
                if let Some(Bound::Edges(es)) = positions.get(i).and_then(|&p| face.loops.get_mut(p)) {
                    reverse(es);
                }
                if let Some(l) = pcs.get_mut(i) {
                    l.reverse();
                }
                *way = Some(true);
                self.inner_loops_turned += 1;
            }
        }
        // Loops that touch at one vertex are one loop through it, where they bound one region
        // that way ([`touching::join`]); the others are noted, with where they touch.
        let mut starts: Vec<Vec<u32>> = Vec::new();
        let mut places: Vec<Vec<Option<[f64; 2]>>> = Vec::new();
        for (&p, pc) in positions.iter().zip(&pcs) {
            let Some(Bound::Edges(es)) = face.loops.get(p) else { return Err("loop reference".into()) };
            let mut vs = Vec::new();
            for &(e, forward) in es {
                let [a, z] = self.edges.get(e as usize).ok_or("edge reference")?.vertices;
                vs.push(if forward { a } else { z });
            }
            starts.push(vs);
            places.push(
                es.iter()
                    .zip(pc)
                    .map(|(&(_, forward), c)| {
                        let [a, b] = c.interval()?;
                        solidcore_ops::pcurve::eval(c, if forward { a } else { b })
                    })
                    .collect(),
            );
        }
        // The outer loop runs counter-clockwise and every other loop clockwise.
        let sound: Vec<bool> = ways.iter().enumerate().map(|(i, way)| *way == Some(i != outer)).collect();
        // Two uses that start at one vertex start at one place of (u, v), not a period apart.
        let place = |(l, k): (usize, usize)| places.get(l).and_then(|ps| ps.get(k)).copied().flatten();
        let same_place = |a: (usize, usize), b: (usize, usize)| {
            let (Some(p), Some(q)) = (place(a), place(b)) else { return false };
            natural.iter().zip(p.iter().zip(&q)).all(|(n, (x, y))| {
                let half = match n {
                    Natural::Periodic => 0.5 * TAU,
                    Natural::Range(lo, hi) => 0.5 * (hi - lo),
                };
                (x - y).abs() < half
            })
        };
        let joins = touching::join(&starts, Some(outer), &sound, &same_place);
        if let Some(&v) = joins.left.first() {
            let at = self.vertices.get(v as usize).ok_or("vertex reference")?.point;
            self.loops_left_touching.push((face.origin, at));
        }
        if !joins.walks.is_empty() {
            let written: Vec<Vec<(u32, bool)>> = positions
                .iter()
                .map(|&p| match face.loops.get(p) {
                    Some(Bound::Edges(es)) => es.clone(),
                    _ => Vec::new(),
                })
                .collect();
            for (stay, walk) in &joins.walks {
                let (mut uses, mut curves) = (Vec::new(), Vec::new());
                for &(l, k) in walk {
                    uses.push(*written.get(l).and_then(|es| es.get(k)).ok_or("edge use")?);
                    curves.push(pcs.get(l).and_then(|pc| pc.get(k)).cloned().ok_or("pcurve")?);
                }
                if let Some(Bound::Edges(es)) = positions.get(*stay).and_then(|&p| face.loops.get_mut(p)) {
                    *es = uses;
                }
                if let Some(pc) = pcs.get_mut(*stay) {
                    *pc = curves;
                }
            }
            // The loops now part of another leave the face, and the outer loop's index follows.
            let gone = |i: usize| joins.gone.get(i).copied().unwrap_or(false);
            let mut leaves = vec![false; face.loops.len()];
            for (i, &p) in positions.iter().enumerate() {
                if gone(i)
                    && let Some(slot) = leaves.get_mut(p)
                {
                    *slot = true;
                }
            }
            let outer_at = positions.get(outer).copied();
            face.outer = outer_at.map(|o| o - leaves.iter().take(o).filter(|g| **g).count());
            let mut at = 0;
            face.loops.retain(|_| {
                at += 1;
                !leaves.get(at - 1).copied().unwrap_or(false)
            });
            let mut at = 0;
            pcs.retain(|_| {
                at += 1;
                !gone(at - 1)
            });
            self.loops_joined += joins.gone.iter().filter(|g| **g).count();
        }
        let domain = face_domain(&surface, &pcs)?;
        Ok((pcs, domain, flip, if wound { None } else { form }))
    }

    /// Face `fi`'s spline patch continued ([`extend`]) just far enough to hold the edges that
    /// run off it. A producer may write a face bigger than its patch, its edges on the patch's
    /// polynomial continuation. `None` for another surface, where every edge is on the patch, or
    /// where one lies off the continued patch too.
    fn patch_to_edges(&self, fi: usize) -> Option<BSurface> {
        let face = self.faces.get(fi)?;
        let wide = extend::widest(&face.surface, self.tol)?;
        let (on, longer) = (SurfaceEval::new(&face.surface).ok()?, SurfaceEval::new(&wide).ok()?);
        let (starts, longer_starts) = (crate::kernel::Starts::default(), crate::kernel::Starts::default());
        let mut need = natural_box(&face.surface)?;
        let mut off = false;
        for l in &face.loops {
            let Bound::Edges(es) = l else { continue };
            for &(e, _) in es {
                let edge = self.edges.get(e as usize)?;
                let (curve, interval) = match &edge.form {
                    Some((c, i)) => (c, *i),
                    None => (&edge.curve, edge.interval),
                };
                let eval = CurveEval::new(curve).ok()?;
                let reach = edge.tolerance.max(self.tol).max(crate::topology::DEFAULT_TOLERANCE);
                for t in gap_samples(curve, interval, false) {
                    let p = eval.point(t)?;
                    let near = on.project_with(&starts, p, None, f64::INFINITY).and_then(|q| on.point(q));
                    if near.is_some_and(|s| s.dist(p) <= reach) {
                        continue;
                    }
                    let q = longer.project_with(&longer_starts, p, None, f64::INFINITY)?;
                    if !(longer.point(q)?.dist(p) <= reach) {
                        return None;
                    }
                    off = true;
                    for (range, x) in need.iter_mut().zip(q) {
                        *range = [range[0].min(x), range[1].max(x)];
                    }
                }
            }
        }
        if !off {
            return None;
        }
        extend::extended(&face.surface, need, self.tol)
    }

    /// Split each spline edge of a face that winds round its axis (a thread's helix, round it
    /// dozens of times) whose pcurve there ([`wound::pcurve`]) would take more control points than
    /// this assembly keeps whole ([`Assembly::wound_edges_whole_to`]; [`WOUND_PCURVE_PART`] when
    /// not told): into the fewest parts of at most `WOUND_PCURVE_PART` each, at ends of its pieces
    /// spread evenly along it, so each part's pcurve fits with room to spare. The parts share
    /// their new vertices with every face the edge bounds. Returns how many edges were split. A
    /// pcurve that cannot be made is left for the face's own pcurves to refuse.
    fn split_long_wound_edges(&mut self) -> R<usize> {
        let mut split = 0;
        for fi in 0..self.faces.len() {
            let Some(face) = self.faces.get(fi) else { continue };
            if !matches!(face.surface, BSurface::Cylinder { .. } | BSurface::Cone { .. }) {
                continue;
            }
            go_on()?;
            let label = face.surface.clone();
            let mut edges: Vec<u32> =
                face.loops.iter().filter_map(|l| if let Bound::Edges(es) = l { Some(es) } else { None }).flatten().map(|u| u.0).collect();
            edges.sort_unstable();
            edges.dedup();
            if !matches!(self.face_extent(fi), Ok(Some(e)) if crate::kernel::form::winds(e)) {
                continue;
            }
            for e in edges {
                let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                // A line or circle on a cylinder or cone has its pcurve in closed form.
                if !matches!(edge.curve, BCurve::Spline { .. } | BCurve::RationalSpline { .. }) {
                    continue;
                }
                let Ok(ends) = wound::piece_ends(&label, &edge.curve, edge.interval, edge.pcurve_tolerance) else { continue };
                let pieces = ends.len().saturating_sub(1);
                if wound::points_of(pieces) <= self.whole_wound_points {
                    continue;
                }
                let half = WOUND_PCURVE_PART;
                let parts = wound::points_of(pieces).saturating_add(half.saturating_sub(1)).checked_div(half).unwrap_or(0);
                if parts < 2 {
                    continue;
                }
                // From the last cut back, so the edge keeps the part before each cut.
                let [lo, hi] = edge.interval;
                let cuts: Vec<f64> = (1..parts)
                    .rev()
                    .filter_map(|j| pieces.checked_mul(j).and_then(|n| n.checked_div(parts)).and_then(|i| ends.get(i)).copied())
                    .filter(|t| lo < *t && *t < hi)
                    .collect();
                for t in cuts {
                    self.split_edge(e, t)?;
                    split += 1;
                }
            }
        }
        Ok(split)
    }

    /// The pcurve of every use of a face that winds round its axis: the closed form where `exact`
    /// has one, else the edge's own ([`wound::pcurve`]).
    fn wound_pcurves(&self, label: &BSurface, edge_loops: &[Vec<(u32, bool)>], exact: &[Vec<Option<Curve2>>]) -> R<Vec<Vec<Curve2>>> {
        let mut out = Vec::new();
        for (l, given) in edge_loops.iter().zip(exact) {
            let mut pcs = Vec::new();
            for (&(e, _), pc) in l.iter().zip(given) {
                pcs.push(match pc {
                    Some(c) => c.clone(),
                    None => {
                        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                        let (curve, interval) = match &edge.form {
                            Some((c, i)) => (c, *i),
                            None => (&edge.curve, edge.interval),
                        };
                        wound::pcurve(label, curve, interval, edge.pcurve_tolerance)?
                    }
                });
            }
            out.push(pcs);
        }
        Ok(out)
    }

    /// The face as a kernel takes it to make its missing pcurves: its edges and vertices
    /// numbered within it, each use with its closed-form pcurve where `exact` has one.
    fn trim_face<'s>(
        &'s self,
        surface: &'s BSurface,
        nurbs: Option<&'s BSurface>,
        domain: [[f64; 2]; 2],
        edge_loops: &[Vec<(u32, bool)>],
        exact: Vec<Vec<Option<Curve2>>>,
    ) -> R<TrimFace<'s>> {
        let (mut edge_at, mut vertex_at) = (HashMap::new(), HashMap::new());
        let (mut edges, mut vertices, mut vertex_tolerances) = (Vec::new(), Vec::new(), Vec::new());
        let mut loops = Vec::with_capacity(edge_loops.len());
        for (l, pcs) in edge_loops.iter().zip(exact) {
            let mut uses = Vec::with_capacity(l.len());
            for (&(e, forward), pcurve) in l.iter().zip(pcs) {
                let local = match edge_at.get(&e) {
                    Some(i) => *i,
                    None => {
                        let edge = self.edges.get(e as usize).ok_or("edge reference")?;
                        let mut ends = [0u32; 2];
                        for (end, v) in ends.iter_mut().zip(edge.vertices) {
                            *end = match vertex_at.get(&v) {
                                Some(i) => *i,
                                None => {
                                    let i = index(vertices.len())?;
                                    vertices.push(self.point(v)?);
                                    vertex_tolerances.push(self.vertices.get(v as usize).ok_or("vertex reference")?.tolerance);
                                    vertex_at.insert(v, i);
                                    i
                                }
                            };
                        }
                        let (curve, nurbs, interval) = match &edge.form {
                            Some((n, i)) => (&edge.curve, Some(n), *i),
                            None => (&edge.curve, None, edge.interval),
                        };
                        let i = index(edges.len())?;
                        edges.push(TrimEdge { curve, nurbs, interval, vertices: ends, tolerance: edge.pcurve_tolerance });
                        edge_at.insert(e, i);
                        i
                    }
                };
                uses.push(TrimUse { edge: local, forward, pcurve });
            }
            loops.push(uses);
        }
        Ok(TrimFace { surface, nurbs, domain, edges, vertices, vertex_tolerances, loops, tolerance: self.pcurve_tolerance() })
    }

    /// Source uncertainty bounds the data's gaps; it is not a target for fitting new curves.
    /// Keep finer declarations, but never fit more loosely than an import with no declaration.
    pub(crate) fn pcurve_tolerance(&self) -> f64 {
        self.tol.min(crate::topology::DEFAULT_TOLERANCE)
    }
}

pub(crate) fn unsupported(what: impl std::fmt::Display) -> String {
    format!("not supported yet: {what}")
}

pub(crate) fn index(i: usize) -> R<u32> {
    u32::try_from(i).map_err(|_| "too many items".to_string())
}

/// A planar surface's origin and unit normal; `None` for any other surface or a degenerate plane.
fn plane_frame(surface: &BSurface) -> Option<(Vec3, Vec3)> {
    let (origin, n) = match surface {
        BSurface::Plane { origin, u_axis, v_axis } => (v3(*origin), v3(*u_axis).cross(v3(*v_axis))),
        BSurface::PlaneThrough { origin, u_point, v_point } => {
            let o = v3(*origin);
            (o, (v3(*u_point) - o).cross(v3(*v_point) - o))
        }
        _ => return None,
    };
    Some((origin, n.normalized()?))
}

pub(crate) fn v3(p: P3) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// How many roundings of a coordinate a move of the record puts on each of a line's two points:
/// a rotation sums three products per coordinate and a translation adds one more term, each
/// rounded to half an ulp; four keeps the bound above that with room.
const LINE_MOVE_ROUNDINGS: f64 = 4.0;
/// The share of the tolerance a line's rounding under a move may take before the line is held
/// from its edge's start ([`anchored_line`]): far below what the record check notices.
const LINE_ANCHOR_SHARE: f64 = 0.01;

/// A line edge's `curve` (`start + t (end - start)`) over `interval`, held from the edge's own
/// start instead when its points are so far from the edge that rounding them could move the
/// edge by more than [`LINE_ANCHOR_SHARE`] of `tolerance`: the same line, its `start` the
/// point at the interval's start, its `end` one direction on from there, and the interval
/// `[0, t1 - t0]`. `None` (keep it as given) for any other curve, an interval that is not finite,
/// and a line already held near its edge.
///
/// A producer that measures a line's parameter from a point anywhere along it (OCCT, and so
/// FreeCAD's files, hold lines that way) can hold a short edge from a point hundreds of metres
/// away, at a parameter of the same size. Each coordinate of the line's points rounds by up to
/// ε times its size whenever the record is moved (a placement), and the parameter multiplies that
/// rounding into the edge: a 0.14 mm edge held from 705 m away at t ≈ −7·10⁵ came out 2.4·10⁻⁵
/// mm off its vertex after a rotation, past the 1.5·10⁻⁵ mm the record held it to, and the record
/// was then refused. Held from its own start, the parameter is at most the edge's length over the
/// direction's, and a move rounds the edge by no more than it rounds any vertex.
///
/// The bound is `LINE_MOVE_ROUNDINGS · ε · reach · (1 + 2 |t|)`, `reach` the larger distance of
/// the two points from the origin: a point at `t` is `(1 − t) start + t end`, so the rounding of
/// `start` and `end` reaches it `|1 − t| + |t| ≤ 1 + 2 |t|` times. Only the record's coordinates
/// are rounded: the direction `end - start` is taken as the line has it.
pub(crate) fn anchored_line(curve: &BCurve, [t0, t1]: [f64; 2], tolerance: f64) -> Option<(BCurve, [f64; 2])> {
    let BCurve::Line { start, end } = curve else { return None };
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return None;
    }
    let (s, e) = (v3(*start), v3(*end));
    let reach = s.len().max(e.len());
    let rounding = LINE_MOVE_ROUNDINGS * f64::EPSILON * reach * (1.0 + 2.0 * t0.abs().max(t1.abs()));
    if !(rounding > LINE_ANCHOR_SHARE * tolerance) {
        return None;
    }
    let direction = e - s;
    let from = s + direction * t0;
    let to = from + direction;
    let length = t1 - t0;
    // Both new points must be numbers, and the edge must still run forward: a line whose points
    // coincide has no direction to keep, and is left as given for the record check to name.
    if ![from.x, from.y, from.z, to.x, to.y, to.z, length].iter().all(|x| x.is_finite()) || !(length > 0.0) || !(direction.len() > 0.0) {
        return None;
    }
    // The line held anew must be the edge it was: both its ends within the share of the tolerance
    // the anchoring is for, of where the given line puts them, with every rounding made in holding
    // it anew bounded (comparing rounded ends could find them equal where the lines differ). Where
    // that bound is past the share (a direction too small for the points it is taken from, a
    // parameter so large its rounding alone is), the line is kept as given.
    if !(anchoring_bound(direction, from, to, t0, length) <= LINE_ANCHOR_SHARE * tolerance) {
        return None;
    }
    Some((BCurve::Line { start: [from.x, from.y, from.z], end: [to.x, to.y, to.z] }, [0.0, length]))
}

/// An upper bound (mm) on how far the line `from + u (to - from)`, `u` in `[0, length]`, has its
/// ends from those of the given line `start + t (end - start)`, `t` in `[t0, t0 + length]`, where
/// `direction`, `from`, `to` and `length` are [`anchored_line`]'s, each computed in floating point
/// from the given line: `direction = end - start`, `from = start + direction · t0`,
/// `to = from + direction`, `length = t1 - t0`.
///
/// Each rounding is within `u = ε/2` of its rounded result. Per coordinate, with `d` the direction's,
/// the direction is off `end - start` by `δ = u |d| (1 + 2u)`, so the start is off by
/// `|t0| δ + u |t0 d| + u |from|` (the direction's error `t0` times, the product's rounding and the
/// sum's). The far end is `from + length (to - from)` against `start + t1 (end - start)`: the start's
/// error, the direction's over the edge (`length δ`), `to`'s rounding over the edge
/// (`length u |to|`), and `length`'s own rounding along the new direction
/// (`u length (|d| + u |to|)`). The sum of the three squares is taken for each end, and the
/// larger end's distance, from those few operations, is raised by 16 ε for their own rounding.
fn anchoring_bound(direction: Vec3, from: Vec3, to: Vec3, t0: f64, length: f64) -> f64 {
    let u = f64::EPSILON / 2.0;
    let (mut start, mut end) = (0.0_f64, 0.0_f64);
    for (d, f, t) in [(direction.x, from.x, to.x), (direction.y, from.y, to.y), (direction.z, from.z, to.z)] {
        let off = u * d.abs() * (1.0 + 2.0 * u);
        let near = t0.abs() * off + u * (t0 * d).abs() + u * f.abs();
        let far = near + length * off + length * u * t.abs() + u * length * (d.abs() + u * t.abs());
        start += near * near;
        end += far * far;
    }
    start.sqrt().max(end.sqrt()) * (1.0 + 16.0 * f64::EPSILON)
}

/// Whether a spline surface is a curve moved along a vector: of degree 1 in v, its two rows of
/// control points one vector apart to rounding: the wall's width's and each coordinate's own, as a
/// wall far out along x is no less exact in y.
fn is_swept_wall(surface: &BSurface) -> bool {
    let swept = |v_knots: &[f64], rows: &[Vec<[f64; 4]>]| {
        let step = |row: &Vec<[f64; 4]>| match row.as_slice() {
            &[[x0, y0, z0, w0], [x1, y1, z1, w1]] if w0 == w1 && w0 > 0.0 => Some([(x1 - x0) / w0, (y1 - y0) / w0, (z1 - z0) / w0]),
            _ => None,
        };
        let (4, Some(d)) = (v_knots.len(), rows.first().and_then(step)) else { return false };
        let mut boxed = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
        for &[x, y, z, w] in rows.iter().flatten() {
            for ([lo, hi], c) in boxed.iter_mut().zip([x / w, y / w, z / w]) {
                (*lo, *hi) = (lo.min(c), hi.max(c));
            }
        }
        let wide = boxed.iter().map(|[lo, hi]| hi - lo).fold(0.0, f64::max);
        let off = boxed.map(|[lo, hi]| 1e-14 * (wide + lo.abs().max(hi.abs())));
        rows.iter().all(|row| step(row).is_some_and(|s| s.iter().zip(d).zip(off).all(|((a, b), off)| (a - b).abs() <= off)))
    };
    match surface {
        BSurface::RationalSpline { v_knots, homogeneous, .. } => swept(v_knots, homogeneous),
        BSurface::Spline { v_knots, points, .. } => {
            let rows: Vec<Vec<[f64; 4]>> = points.iter().map(|row| row.iter().map(|&[x, y, z]| [x, y, z, 1.0]).collect()).collect();
            swept(v_knots, &rows)
        }
        _ => false,
    }
}

/// A face's uses on their edges' NURBS forms, with `given` pcurves where a kernel made them.
fn uses_of<'e>(edges: &'e [EdgeB], edge_loops: &[Vec<(u32, bool)>], given: Option<&'e Vec<Vec<Curve2>>>) -> R<Vec<Vec<EdgeUse<'e>>>> {
    let mut uses = Vec::with_capacity(edge_loops.len());
    for (li, l) in edge_loops.iter().enumerate() {
        let mut u = Vec::with_capacity(l.len());
        for (p, &(e, forward)) in l.iter().enumerate() {
            let edge = edges.get(e as usize).ok_or("edge reference")?;
            let (curve, interval) = match &edge.form {
                Some((c, i)) => (c, *i),
                _ => (&edge.curve, edge.interval),
            };
            let given = match given {
                Some(g) => Some(g.get(li).and_then(|l| l.get(p)).ok_or("a pcurve the kernel did not make")?),
                None => None,
            };
            u.push(EdgeUse { edge: e, curve, interval, forward, tolerance: edge.pcurve_tolerance, given });
        }
        uses.push(u);
    }
    Ok(uses)
}

/// Points along a side of a spline face measured against the vertex it was made ([`side_reach`]).
const SIDE_SAMPLES: usize = 32;

/// The tolerance a vertex at `start` (its point `vertex`, its tolerance `tolerance`) needs for a
/// loop to run along the face's side through `start` in direction `d` over `[a, b]` as at a pole:
/// the least of a few steps past the side's farthest sampled point from `start` at which the
/// side, certified, stays within that of `start` ([`SurfaceEval::pole_within`], which the record
/// check asks again of the finished record: what the vertex's raised tolerance claims is that
/// certificate, not the samples). `None` unless the side's points at `SIDE_SAMPLES + 1`
/// parameters lie within `tolerance` of the vertex: a screen for a side the file made one vertex
/// (it decides only whether the certificate is asked for), and where no step's reach is certified
/// up to two and a half times the tolerance.
fn side_reach(surface: &SurfaceEval, start: [f64; 2], d: usize, [a, b]: [f64; 2], vertex: Vec3, tolerance: f64) -> Option<f64> {
    let at = |x: f64| {
        let mut q = start;
        *q.get_mut(d)? = x;
        surface.point(q)
    };
    let from = surface.point(start)?;
    let mut far = 0.0f64;
    for k in 0..=SIDE_SAMPLES {
        let p = at(a + (b - a) * (k as f64 / SIDE_SAMPLES as f64))?;
        if !(p.dist(vertex) <= tolerance) {
            return None;
        }
        far = far.max(p.dist(from));
    }
    [1.01, 1.1, 1.25, 1.5]
        .into_iter()
        .map(|m| (m * far).min(MAX_TOLERANCE.max(far)))
        .filter(|r| *r > 0.0 && *r <= MAX_TOLERANCE && *r <= 2.5 * tolerance)
        .find(|r| surface.pole_within(start, *r).ok().and_then(|p| p.get(d).copied()).unwrap_or(false))
}

/// The refusal of a record whose geometry disagrees with its topology: on a face (not an edge
/// alone), naming the file's face too (`face #origin`, of `face_origin`), so a reader can leave it
/// out.
pub(crate) fn disagreement(e: &solidcore_ops::record_check::Mismatch, face_origin: &[u64]) -> String {
    use solidcore_ops::record_check::Record;
    let face = match e.record {
        Record::Face(f) | Record::Use { face: f, .. } | Record::VertexLoop { face: f, .. } | Record::Loop { face: f, .. } => Some(f),
        Record::Edge(_) => None,
    };
    match face.and_then(|f| face_origin.get(f as usize)) {
        Some(o) => format!("the record's geometry disagrees: {e}: face #{o}"),
        None => format!("the record's geometry disagrees: {e}"),
    }
}

/// The interval a pcurve's control points span along `d`: the pcurve lies within it (its control
/// hull). `None` for a rational pcurve with a weight that is not positive, whose hull does not
/// enclose it, or for no control points.
fn pcurve_span(c: &Curve2, d: usize) -> Option<[f64; 2]> {
    let xs: Vec<f64> = match c {
        Curve2::Spline { points, .. } => points.iter().map(|p| p.get(d).copied()).collect::<Option<_>>()?,
        Curve2::RationalSpline { homogeneous, .. } => {
            homogeneous.iter().map(|h| if h[2] > 0.0 { h.get(d).map(|x| x / h[2]) } else { None }).collect::<Option<_>>()?
        }
    };
    let out = xs.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |o, x| [o[0].min(*x), o[1].max(*x)]);
    (out[0] <= out[1]).then_some(out)
}

/// The even samples over an edge's interval, and with `spans` also the middles of a spline's
/// knot spans: crowded knots can lie off a face only between the even samples. Asked for on a
/// plane, where the closed-form pcurve is checked and there is no bounded domain for the
/// kernel's trims to fall back on (#11652), and where an edge's gap from its pcurve raises its
/// tolerance, which the mesher holds every node to.
fn gap_samples(curve: &BCurve, [t0, t1]: [f64; 2], spans: bool) -> Vec<f64> {
    let mut ts: Vec<f64> =
        (0..=EDGE_GAP_SAMPLES).map(|k| if k == EDGE_GAP_SAMPLES { t1 } else { t0 + (t1 - t0) * (k as f64 / EDGE_GAP_SAMPLES as f64) }).collect();
    if let (true, BCurve::Spline { knots, .. } | BCurve::RationalSpline { knots, .. }) = (spans, curve) {
        let mut cut = vec![t0];
        cut.extend(knots.iter().copied().filter(|k| *k > t0 && *k < t1));
        cut.push(t1);
        ts.extend(cut.windows(2).filter_map(|w| match w {
            [a, b] if a < b => Some(0.5 * (a + b)),
            _ => None,
        }));
    }
    ts
}

/// A spline surface's parameter box: its knot ranges.
fn natural_box(s: &BSurface) -> Option<[[f64; 2]; 2]> {
    match solidcore_ops::label::surface_natural(s) {
        [Natural::Range(a, b), Natural::Range(c, d)] if [a, b, c, d].iter().all(|x| x.is_finite()) => Some([[a, b], [c, d]]),
        _ => None,
    }
}

/// The box an unbounded surface's face is trimmed within: the face's `extent`, a quarter of its
/// size (and at least ten times `tol`) wider on every side along a direction the surface does not
/// bound, its natural range along one it does. `None` for an extent that is not finite.
fn bounded_by(s: &BSurface, extent: [[f64; 2]; 2], tol: f64) -> Option<[[f64; 2]; 2]> {
    let natural = solidcore_ops::label::surface_natural(s);
    let mut out = extent;
    for (d, o) in out.iter_mut().enumerate() {
        let [a, b] = *o;
        if !(a.is_finite() && b.is_finite() && a <= b) {
            return None;
        }
        *o = match natural.get(d) {
            Some(Natural::Range(lo, hi)) if lo.is_finite() && hi.is_finite() => [*lo, *hi],
            _ => {
                let pad = (0.25 * (b - a)).max(10.0 * tol);
                [a - pad, b + pad]
            }
        };
    }
    Some(out)
}

/// Two edges on one line that a loop of no area runs out and back on ([`Assembly::slit_twins`]):
/// the loop's use of `x` and the other face's use of `y`, each as face, loop and place in the loop.
struct SlitTwins {
    at: (usize, usize, usize),
    other: (usize, usize, usize),
    x: u32,
    y: u32,
    /// `y` runs against `x`.
    against: bool,
}

/// How many uses in the loop are of an edge the loop uses more than once.
fn walked_twice(uses: &[(u32, bool)]) -> usize {
    let mut times: HashMap<u32, usize> = HashMap::new();
    for (e, _) in uses {
        *times.entry(*e).or_default() += 1;
    }
    times.into_values().filter(|n| *n > 1).sum()
}

/// Every edge of the loop is used in it exactly twice, once each way: a loop of seam uses alone.
fn seam_only(uses: &[(u32, bool)]) -> bool {
    let mut ways: HashMap<u32, [u32; 2]> = HashMap::with_capacity(uses.len() / 2);
    for &(e, forward) in uses {
        if let Some(n) = ways.entry(e).or_default().get_mut(usize::from(forward)) {
            *n += 1;
        }
    }
    !uses.is_empty() && ways.values().all(|n| *n == [1, 1])
}

/// `loops` is one loop going round two circular seams, `a b a⁻¹ b⁻¹`, each closed on the one
/// vertex they share: on a surface closed both ways it leaves out nothing but those two circles.
pub(crate) fn is_circle_seams(loops: &[Bound], asm: &Assembly) -> bool {
    let [Bound::Edges(uses)] = loops else { return false };
    let [(a, _), (b, _), (c, _), (d, _)] = uses.as_slice() else { return false };
    let seam = |e: &u32| asm.edges.get(*e as usize).filter(|x| matches!(x.curve, BCurve::Circle { .. })).map(|x| x.vertices);
    a == c && b == d && a != b && seam_only(uses) && seam(a).is_some_and(|[s, t]| s == t && seam(b) == Some([s, t]))
}

/// The loop run the other way.
pub(crate) fn reverse(uses: &mut [(u32, bool)]) {
    uses.reverse();
    for u in uses {
        u.1 = !u.1;
    }
}

/// How far, as a share of the period, a seam's trim may lie off its surface's boundary line and
/// still be put on it ([`seat_seam_trims`]); within that the edge's tolerance decides.
const SEAM_SLIVER: f64 = 1e-3;

/// The control points of `pcurve` in (u, v), a rational one's divided out (none of weight 0).
fn pcurve_points(pcurve: &Curve2) -> Vec<[f64; 2]> {
    match pcurve {
        Curve2::Spline { points, .. } => points.clone(),
        Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().filter(|h| h[2] != 0.0).map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
    }
}

/// Coordinate `d` of the control points of `pcurve` at `which` (all, or only its first or last)
/// set to `x`, a rational one's weights kept.
fn set_pcurve_coordinate(pcurve: &mut Curve2, d: usize, x: f64, which: Option<bool>) {
    fn set(points: &mut [[f64; 3]], d: usize, x: f64) {
        for h in points {
            let w = h[2];
            if let Some(c) = h.get_mut(d) {
                *c = x * w;
            }
        }
    }
    let pick = |n: usize| -> std::ops::Range<usize> {
        match which {
            None => 0..n,
            Some(true) => 0..n.min(1),
            Some(false) => n.saturating_sub(1)..n,
        }
    };
    match pcurve {
        Curve2::Spline { points, .. } => {
            let r = pick(points.len());
            for p in points.get_mut(r).into_iter().flatten() {
                if let Some(c) = p.get_mut(d) {
                    *c = x;
                }
            }
        }
        Curve2::RationalSpline { homogeneous, .. } => {
            let r = pick(homogeneous.len());
            if let Some(points) = homogeneous.get_mut(r) {
                set(points, d, x);
            }
        }
    }
}

/// An enclosed bound, rounded up, on how far the surface under `pcurve` moves, at any parameter,
/// when `which` of its control points (all, or only its first or last) have their coordinate `d`
/// set to `line`: `None` where it is not decided (a surface that is not a spline, a weight that is
/// not positive, anything not finite) or where a moved coordinate lies further than
/// [`SEAM_SLIVER`] of the period from `line`; the move is then not made.
///
/// A B-spline (a rational one with positive weights) is a convex combination of its control
/// points, so its point at each parameter has its coordinate `d` within `o` of where it is moved
/// to (`o` the largest move of a control point), and both lie in the hull of the coordinates of
/// the control points that count there (all of them, or the pcurve's degree and one more at the
/// end that moves: the other ones' B-splines are zero there) and `line`. Across, the hull is the
/// same points' other coordinate and does not change. The surface moves by at most `o` times its
/// partial along `d` over that strip, which [`SurfaceEval::strip_shift_bound`] encloses with its
/// rounding. Where `d` is the surface's period the strip is cut at the base period's ends and each
/// part taken on the range, the part past an end one period on (the surface is closed there); the
/// parts' bounds are added, as a move crosses the boundary at most once and each part's bound is
/// for the whole of `o`. The sum and `o` are rounded up.
fn seating_shift(eval: &SurfaceEval, d: usize, [lo, hi]: [f64; 2], period: f64, pcurve: &Curve2, which: Option<bool>, line: f64) -> Option<f64> {
    let (knots, count) = match pcurve {
        Curve2::Spline { knots, points } => (knots.len(), points.len()),
        Curve2::RationalSpline { knots, homogeneous } => (knots.len(), homogeneous.len()),
    };
    let degree = knots.checked_sub(count.checked_add(1)?)?;
    if let Curve2::RationalSpline { homogeneous, .. } = pcurve
        && !homogeneous.iter().all(|h| h[2] > 0.0 && h[2].is_finite())
    {
        return None;
    }
    let points = pcurve_points(pcurve);
    let n = points.len();
    let reach = degree.checked_add(1)?;
    // The control points whose B-splines move the pcurve, and the ones moved.
    let (window, moved) = match which {
        None => (points.get(..)?, points.get(..)?),
        Some(true) => (points.get(..reach.min(n))?, points.get(..1)?),
        Some(false) => (points.get(n.saturating_sub(reach)..)?, points.get(n.checked_sub(1)?..)?),
    };
    let coordinate = |ps: &[[f64; 2]], e: usize| -> Option<Vec<f64>> { ps.iter().map(|p| p.get(e).copied()).collect() };
    let (xs, ys, moved) = (coordinate(window, d)?, coordinate(window, 1 - d)?, coordinate(moved, d)?);
    if !(line.is_finite() && period > 0.0 && period.is_finite() && lo.is_finite() && hi.is_finite() && xs.iter().chain(&ys).all(|x| x.is_finite())) {
        return None;
    }
    let o = moved.iter().map(|x| (x - line).abs()).fold(0.0, f64::max);
    if !(o <= SEAM_SLIVER * period) {
        return None;
    }
    let ulp = f64::EPSILON;
    let o = o * (1.0 + 4.0 * ulp);
    let a = xs.iter().copied().fold(line, f64::min);
    let b = xs.iter().copied().fold(line, f64::max);
    let across = [ys.iter().copied().fold(f64::INFINITY, f64::min), ys.iter().copied().fold(f64::NEG_INFINITY, f64::max)];
    // The strip's parts on the base period, each widened past the rounding of its ends.
    let mut parts: Vec<[f64; 2]> = Vec::new();
    if b >= lo && a <= hi {
        parts.push([a.max(lo), b.min(hi)]);
    }
    if a < lo {
        parts.push([a + period, b.min(lo) + period]);
    }
    if b > hi {
        parts.push([a.max(hi) - period, b - period]);
    }
    let pad = 8.0 * ulp * (lo.abs() + hi.abs() + period + a.abs() + b.abs());
    let mut shift = 0.0;
    for [x0, x1] in parts {
        // A part of no width holds no stretch of the move.
        if !(x0 < x1) {
            continue;
        }
        shift += eval.strip_shift_bound(d, [x0 - pad, x1 + pad], across, o).ok()?;
    }
    let shift = shift * (1.0 + 4.0 * ulp);
    shift.is_finite().then_some(shift)
}

/// Seam trims put on their surface's boundary line: on a face closed in u or v, an edge its loop
/// uses twice (a seam the file writes) whose two trims lie along the two boundary lines of the
/// surface's base period, each within a sliver of its line and, by an enclosed bound rounded up
/// over the whole trim ([`seating_shift`]), within the edge's tolerance of it on the surface, has
/// each trim made the line itself (its coordinate across the line set to the line's, along it
/// kept), and the ends of the uses on either side that meet it there put on the line too, by the
/// same test; a trim whose bound is not decided or is past the tolerance stays as it is. An edge
/// fitted to a little off the surface's own boundary (a wire's
/// seam written on its exact tube, the surface fitted 0.2 % off it) is projected a sliver across
/// the line, its trims then crossing the base period; the seam completion takes such a seam for
/// one to delete and insert again, and that insertion, which projects the face's other edges
/// afresh, can put a trim of an edge that passes close to another part of the surface there
/// (a cut almost touching the next turn of a coil) and leave the loop a period short. On the line,
/// the seam stands as the file wrote it. Returns how many trims were moved.
fn seat_seam_trims(brep: &mut Brep) -> usize {
    let tolerances: Vec<f64> = brep.edges.iter().map(|e| e.tolerance).collect();
    let mut seated = 0;
    for face in &mut brep.faces {
        let Ok(eval) = SurfaceEval::new(face.parameters()) else { continue };
        let dom = eval.domain();
        let seated_before = seated;
        for d in 0..2 {
            let (Some(Some(period)), Some(Some((lo, hi)))) = (dom.period.get(d).copied(), dom.range.get(d).copied()) else { continue };
            if !(period > 0.0) {
                continue;
            }
            // Whether putting `which` of `pcurve`'s control points on `line` is proved, by an enclosed
            // bound over the whole pcurve ([`seating_shift`]), to move the surface under it by no more
            // than `tol`.
            let near = |pcurve: &Curve2, which: Option<bool>, line: f64, tol: f64| -> bool {
                seating_shift(&eval, d, [lo, hi], period, pcurve, which, line).is_some_and(|shift| shift <= tol)
            };
            for l in &mut face.loops {
                let Loop::Edges { edges } = l else { continue };
                // Each seam use and the boundary line its trim lies along.
                let mut lines: Vec<(usize, u32, f64)> = Vec::new();
                for (i, u) in edges.iter().enumerate() {
                    if edges.iter().filter(|o| o.edge == u.edge).count() != 2 {
                        continue;
                    }
                    let tol = tolerances.get(u.edge as usize).copied().unwrap_or(0.0);
                    let points = pcurve_points(&u.pcurve);
                    let Some(x) = points.first().and_then(|p| p.get(d)).copied() else { continue };
                    let line = if (x - lo).abs() <= (x - hi).abs() { lo } else { hi };
                    if near(&u.pcurve, None, line, tol) {
                        lines.push((i, u.edge, line));
                    }
                }
                // Only a seam whose two uses lie on the two lines, one each.
                let seams: Vec<(usize, f64)> = lines
                    .iter()
                    .filter(|(i, e, line)| lines.iter().any(|(j, f, other)| j != i && f == e && other != line))
                    .map(|(i, _, line)| (*i, *line))
                    .collect();
                let n = edges.len();
                for (i, line) in seams {
                    let on_line = |u: &OrientedEdge| pcurve_points(&u.pcurve).iter().all(|p| p.get(d) == Some(&line));
                    if let Some(u) = edges.get_mut(i)
                        && !on_line(u)
                    {
                        set_pcurve_coordinate(&mut u.pcurve, d, line, None);
                        seated += 1;
                    }
                    // The use before ends where the seam's starts; the use after starts where it ends.
                    for (k, at_loop_end) in [(i + n - 1, true), (i + 1, false)] {
                        let Some(k) = k.checked_rem(n) else { continue };
                        if seams_at(&lines, k) {
                            continue;
                        }
                        let Some(u) = edges.get_mut(k) else { continue };
                        let tol = tolerances.get(u.edge as usize).copied().unwrap_or(0.0);
                        // The pcurve runs along its edge; the loop runs it backwards on a reversed use.
                        let first = at_loop_end != u.forward;
                        let points = pcurve_points(&u.pcurve);
                        let end = if first { points.first() } else { points.last() };
                        if let Some(p) = end
                            && p.get(d) != Some(&line)
                            && near(&u.pcurve, Some(first), line, tol)
                        {
                            set_pcurve_coordinate(&mut u.pcurve, d, line, Some(first));
                            seated += 1;
                        }
                    }
                }
            }
        }
        if seated > seated_before {
            // The face's domain is around every loop (`Face::domain`), and a trim moved to the
            // base period's boundary can lie a sliver outside the box taken before: take it again
            // from the moved pcurves, by the rule that made it. `face_domain` refuses only a face
            // without finite pcurves, which the record check rejects; the box then stays as it was.
            let pcs: Vec<Vec<Curve2>> = face
                .loops
                .iter()
                .filter_map(|l| match l {
                    Loop::Edges { edges } => Some(edges.iter().map(|u| (*u.pcurve).clone()).collect()),
                    Loop::Vertex { .. } => None,
                })
                .collect();
            if let Ok(domain) = face_domain(face.parameters(), &pcs) {
                face.domain = domain;
            }
        }
    }
    seated
}

/// The closed spline patches started elsewhere, off the faces whose trims leave their base
/// period: on a face of its own spline surface, or of the form of a revolved spline profile (along
/// the profile, which keeps its own knots there), closed exactly along a direction, whose loops'
/// pcurves (lifted continuously round the closed direction, as the trims are made) leave the
/// surface's parameter range along it, the surface is started instead in the middle of the widest
/// gap the loops leave round it ([`reseam`]), which leaves it the same
/// surface, and every pcurve of the face is moved the whole number of periods that puts the loops
/// inside the new range. The face is then the same face, its trims on its surface's range, with
/// no seam to complete. A face that goes exactly once round, on a seam of its own, leaves no gap:
/// its surface is started at that seam, where its loops begin. A face whose loops cover more than
/// once round, or whose surface cannot be started elsewhere, stays as it is. Returns how many
/// faces were moved.
///
/// The seam completion is the first answer to such a face; this is the one where it fails: a
/// split line that meets the seam at a vertex at one end and runs off it at the other (the
/// completion's pieces then end a whole period apart), or one a hair inside it (the completion
/// leaves a trim crossing the base period). Kept as lifted, a face lying half a period and more
/// past its surface's range is measured on the surface's polynomial continuation past it, not
/// on the surface: a closed body of the wrong volume.
fn start_patches_off_faces(brep: &mut Brep) -> usize {
    let mut moved = 0;
    for face in &mut brep.faces {
        // A form of another surface is on its quarter grid and covers the face's extent; a
        // revolved spline profile's keeps the profile's own knots, so a boundary can run past
        // them. Only that direction of it is moved.
        let along = match (&face.nurbs, &face.surface) {
            (None, _) => None,
            (Some(_), BSurface::PlacedRevolution { profile, forward, .. })
                if matches!(**profile, BCurve::Spline { .. } | BCurve::RationalSpline { .. }) =>
            {
                Some(usize::from(!*forward))
            }
            _ => continue,
        };
        let Ok(eval) = SurfaceEval::new(face.parameters()) else { continue };
        let dom = eval.domain();
        for d in 0..2 {
            let (Some(Some(period)), Some(Some((lo, hi)))) = (dom.period.get(d).copied(), dom.range.get(d).copied()) else { continue };
            if along.is_some_and(|a| a != d) || !(period > 0.0 && period.is_finite()) {
                continue;
            }
            let spans: Option<Vec<[f64; 2]>> = face
                .loops
                .iter()
                .filter_map(|l| match l {
                    Loop::Edges { edges } => Some(edges),
                    Loop::Vertex { .. } => None,
                })
                .flatten()
                .map(|u| pcurve_span(&u.pcurve, d))
                .collect();
            let Some(spans) = spans else { continue };
            let (Some(first), Some(last)) = (spans.iter().map(|s| s[0]).min_by(f64::total_cmp), spans.iter().map(|s| s[1]).max_by(f64::total_cmp))
            else {
                continue;
            };
            let round = 1e-9 * period;
            if first >= lo - round && last <= hi + round {
                continue;
            }
            // The lifted loops are connected and leave a gap round the period, or end a whole
            // period from where they start, so a whole number of periods puts all of them inside
            // the new range `[at, at + period]`.
            let whole = (last - first - period).abs() <= round;
            let at = if whole {
                let seam = lo + (first - lo).rem_euclid(period);
                (seam - lo > round && hi - seam > round).then_some(seam)
            } else {
                reseam::gap_middle_of(&spans, [lo, hi])
            };
            let Some(at) = at else { continue };
            let Some(surface) = reseam::reseamed(face.parameters(), d, at) else { continue };
            // At its own seam the face starts where the surface does, to rounding.
            let (periods, slack) = if whole { (((at - first) / period).round(), round) } else { (-((first - at) / period).floor(), 0.0) };
            let shift = periods * period;
            if !(first + shift >= at - slack && last + shift <= at + period + slack) {
                continue;
            }
            for l in &mut face.loops {
                let Loop::Edges { edges } = l else { continue };
                for u in edges {
                    shift_pcurve(&mut u.pcurve, d, shift);
                }
            }
            match &mut face.nurbs {
                Some(form) => *form = surface.into(),
                None => face.surface = surface,
            }
            let pcs: Vec<Vec<Curve2>> = face
                .loops
                .iter()
                .filter_map(|l| match l {
                    Loop::Edges { edges } => Some(edges.iter().map(|u| (*u.pcurve).clone()).collect()),
                    Loop::Vertex { .. } => None,
                })
                .collect();
            if let Ok(domain) = face_domain(face.parameters(), &pcs) {
                face.domain = domain;
            }
            moved += 1;
            // One direction per face: the surface is now another, its range the new one.
            break;
        }
    }
    moved
}

/// The first face on its own spline surface (no separate NURBS form) with a trim lying wholly
/// past the surface's parameter range along a closed direction (beyond the period's rounding):
/// a face whose trims, lifted round the period, were kept off the base period, where the spline
/// has no points of its own, only its last span's polynomial carried on.
fn face_with_trim_past_range(brep: &Brep) -> Option<usize> {
    brep.faces.iter().position(|face| {
        if face.nurbs.is_some() {
            return false;
        }
        let Ok(eval) = SurfaceEval::new(&face.surface) else { return false };
        let dom = eval.domain();
        (0..2).any(|d| {
            let (Some(Some(period)), Some(Some((lo, hi)))) = (dom.period.get(d).copied(), dom.range.get(d).copied()) else { return false };
            let round = 1e-9 * period.abs();
            face.loops.iter().any(|l| match l {
                Loop::Edges { edges } => edges.iter().any(|u| pcurve_span(&u.pcurve, d).is_some_and(|[a, b]| a > hi + round || b < lo - round)),
                Loop::Vertex { .. } => false,
            })
        })
    })
}

/// Coordinate `d` of every control point of `pcurve` moved by `by`, a rational one's weights kept.
fn shift_pcurve(pcurve: &mut Curve2, d: usize, by: f64) {
    match pcurve {
        Curve2::Spline { points, .. } => {
            for p in points {
                if let Some(c) = p.get_mut(d) {
                    *c += by;
                }
            }
        }
        Curve2::RationalSpline { homogeneous, .. } => {
            for h in homogeneous {
                let w = h[2];
                if let Some(c) = h.get_mut(d) {
                    *c += by * w;
                }
            }
        }
    }
}

/// Whether use `k` of a loop is one of the seam uses in `lines`.
fn seams_at(lines: &[(usize, u32, f64)], k: usize) -> bool {
    lines.iter().any(|(i, _, _)| *i == k)
}

fn natural_periods(s: &BSurface) -> [bool; 2] {
    solidcore_ops::label::surface_natural(s).map(|n| matches!(n, Natural::Periodic))
}

/// The signed area each loop of a face encloses in (u, v) (positive counter-clockwise), within
/// bounds the kernel proves ([`pcurve::loop_areas`]), as far as they settle which way it runs and
/// which loop is the largest ([`largest_loop`]). `slack` is how far each loop's area may lie from
/// its pcurves' (none past its end). `None` for a loop that does not close there: it winds round
/// a direction that is `periodic`. A gap between one use's end and the next one's start (within
/// the file's tolerance) is closed by a straight chord.
fn loop_areas(loops: &[Vec<(u32, bool)>], pcs: &[Vec<Curve2>], periodic: [bool; 2], slack: &[f64]) -> R<Vec<Option<LoopArea>>> {
    let mut closed = Vec::new();
    let mut asked = Vec::new();
    for (i, (l, pc)) in loops.iter().zip(pcs).enumerate() {
        closed.push(loop_closes(l, pc, periodic));
        if closed.last() == Some(&true) {
            let uses: Vec<(&Curve2, bool)> = pc.iter().zip(l).map(|(c, &(_, forward))| (c, forward)).collect();
            asked.push((uses, slack.get(i).copied().unwrap_or(0.0)));
        }
    }
    let mut areas = pcurve::loop_areas(&asked).map_err(|e| e.to_string())?.into_iter();
    Ok(closed.into_iter().map(|closes| if closes { areas.next() } else { None }).collect())
}

/// Whether a loop's pcurves end where they start in (u, v), and not a turn of a `periodic`
/// direction away.
fn loop_closes(l: &[(u32, bool)], pcs: &[Curve2], periodic: [bool; 2]) -> bool {
    let end = |k: Option<(&(u32, bool), &Curve2)>, last: bool| {
        let (&(_, forward), c) = k?;
        let [a, b] = c.interval()?;
        solidcore_ops::pcurve::eval(c, if forward == last { b } else { a })
    };
    let (Some(first), Some(last)) = (end(l.iter().zip(pcs).next(), false), end(l.iter().zip(pcs).next_back(), true)) else { return false };
    first.iter().zip(&last).zip(periodic).all(|((a, b), wraps)| !wraps || (a - b).abs() <= 1.0)
}

/// The loop that encloses the most, by `areas` (`None` for a loop that doesn't close), where
/// their bounds prove it ([`pcurve::largest_loop`]). `None` when they can't tell; the file's own
/// outer bound (`FACE_OUTER_BOUND`, the file's declaration of which loop is outer) then decides.
fn largest_loop(areas: &[Option<LoopArea>]) -> Option<usize> {
    let known: Vec<(usize, LoopArea)> = areas.iter().enumerate().filter_map(|(i, a)| a.map(|a| (i, a))).collect();
    let largest = pcurve::largest_loop(known.iter().map(|(_, a)| a))?;
    known.get(largest).map(|(i, _)| *i)
}

/// The parameters `tolerance` (mm) moves a face on `label` over the height `v` by, along its two
/// directions: the angle on the widest circle of the face about the axis (a cylinder or cone), and
/// on a sphere's meridian or a torus's tube; along a cylinder's or cone's height, the height that
/// moves the surface by `tolerance` along its line (the whole of it on a cylinder, its cosine of
/// the half angle on a cone). `form::surface_within` ends a face's form on a quarter line its
/// domain ends within these angles of, and at the heights its domain ends at (on a cone's apex
/// where a height lies within this reach of it); zero along another direction.
fn form_reach(label: &BSurface, v: [f64; 2], tolerance: f64) -> [f64; 2] {
    let reach = |radius: f64| if tolerance > 0.0 && radius > 0.0 && radius.is_finite() { tolerance / radius } else { 0.0 };
    let along = |cosine: f64| if tolerance > 0.0 && cosine.is_finite() { tolerance * cosine } else { 0.0 };
    match label {
        BSurface::Cylinder { radius, .. } => [reach(radius.abs()), along(1.0)],
        BSurface::Cone { radius_at_origin, half_angle, .. } => {
            let slope = det::tan(*half_angle);
            [reach(v.iter().map(|h| (radius_at_origin + h * slope).abs()).fold(0.0, f64::max)), along(det::cos(*half_angle).abs())]
        }
        BSurface::Sphere { radius, .. } => [reach(radius.abs()), reach(radius.abs())],
        BSurface::Torus { major_radius, minor_radius, .. } => [reach(major_radius.abs() + minor_radius.abs()), reach(minor_radius.abs())],
        _ => [0.0, 0.0],
    }
}

/// A face's pcurves on the form `form::surface_within` made for it (`form`, over `domain` on
/// the label `label`), put on the form's range. Where the domain ends within `tolerance` of a
/// quarter's end the form ends there, but the boundary still lies where its edges do, as much as
/// `tolerance` past it: a pcurve control point past the form's end by no more than the form
/// parameter of that angle (less than the angle: a quarter's parameter changes by at most 1/√2
/// per radian, [`form_reach`]) is moved onto the end. Along a cylinder's or cone's height the form
/// ends where the domain does (or on a cone's apex, where the domain ends that near it), and a pcurve fitted a few µm past it (an edge's end that lies
/// within its tolerance of the vertex, not on it, or a rim whose middle rises a little over the
/// face) is moved onto it where that height moves the surface by no more than `tolerance`. There a
/// point is moved together with the points beside a joint it is part of ([`joint_groups`]), all by
/// the move the farthest of them needs: a B-spline turns only at a knot of its degree's
/// multiplicity, at the joint point, where the points either side of it are in line, and moving
/// some of the three and not the others would put a corner in a smooth pcurve (a kink SMLib's
/// check refuses), while the three moved alike stay in line. A group moves so only where that one
/// move lands every point of it on the range, within each one's share of the reach. One shift puts
/// all of a group on the range only when the group spans no more of the height than the range
/// does, and then the farthest point's own move is such a shift. Otherwise no shift does: the
/// points past the end are moved on their own, as a point of no joint is, so the pcurve still lies
/// on the form but may turn at that joint (a group as tall as the face is, within one reach: a face
/// about as tall as its tolerance). A B-spline is a convex combination of its control points, so
/// each pcurve whose points are all moved onto the range then lies on the form, and the face's
/// domain, which ends at the form's, holds it (SMLib's check refuses a pcurve past its face's
/// domain); the pcurve moves by no more than its points did, a gap the edges' tolerances are
/// measured to cover (`raise_edges`). A point further out than its share of the reach is left as
/// it is, for the record check to refuse. The number of control point coordinates moved.
/// Extend a cylinder or cone NURBS form's linear height (`v`) range to cover pcurve control points
/// that lie slightly outside `[v0, v1]` (within [`form_reach`]'s height allowance and strictly clear
/// of a cone's apex), keeping `u_knots` and the `(u, v)` parametrisation unchanged.
fn widen_linear_height_form(
    label: &BSurface,
    form: &BSurface,
    domain: [[f64; 2]; 2],
    tolerance: f64,
    pcs: &[Vec<Curve2>],
) -> Option<(BSurface, [f64; 2])> {
    let cone_params = match label {
        BSurface::Cylinder { .. } => None,
        BSurface::Cone { radius_at_origin, half_angle, .. } => Some((*radius_at_origin, det::tan(*half_angle))),
        _ => return None,
    };
    let BSurface::RationalSpline { u_knots, v_knots, homogeneous } = form else {
        return None;
    };
    let [v0, v0_dup, v1_dup, v1] = *v_knots.as_slice() else {
        return None;
    };
    if v0 != v0_dup || v1 != v1_dup || !(v0.is_finite() && v1.is_finite() && v1 > v0) {
        return None;
    }
    if homogeneous.is_empty() || homogeneous.iter().any(|row| row.len() != 2) {
        return None;
    }
    let reach = form_reach(label, domain[1], tolerance)[1];
    if !(reach.is_finite() && reach > 0.0) {
        return None;
    }
    let (mut new_v0, mut new_v1) = (v0, v1);
    for c in pcs.iter().flatten() {
        let mut consider = |v: f64| {
            if !v.is_finite() {
                return;
            }
            if v < new_v0 && v0 - v <= reach {
                new_v0 = v;
            } else if v > new_v1 && v - v1 <= reach {
                new_v1 = v;
            }
        };
        match c {
            Curve2::Spline { points, .. } => {
                for p in points {
                    consider(p[1]);
                }
            }
            Curve2::RationalSpline { homogeneous, .. } => {
                for h in homogeneous {
                    if h[2].is_finite() && h[2] > 0.0 {
                        consider(h[1] / h[2]);
                    }
                }
            }
        }
    }
    if new_v0 == v0 && new_v1 == v1 {
        return None;
    }
    // Keep a cone strictly on the same nappe, away from its apex.
    if let Some((r0, slope)) = cone_params {
        let r_old_lo = r0 + v0 * slope;
        let r_old_hi = r0 + v1 * slope;
        let max_r = r_old_lo.abs().max(r_old_hi.abs());
        let min_r = 1e-6 * max_r;
        let r_new_lo = r0 + new_v0 * slope;
        let r_new_hi = r0 + new_v1 * slope;
        let sign = if r_old_lo + r_old_hi >= 0.0 { 1.0 } else { -1.0 };
        if !(r_new_lo * sign > min_r) {
            new_v0 = v0;
        }
        if !(r_new_hi * sign > min_r) {
            new_v1 = v1;
        }
        if new_v0 == v0 && new_v1 == v1 {
            return None;
        }
    }
    let span = v1 - v0;
    let s0 = (new_v0 - v0) / span;
    let s1 = (new_v1 - v0) / span;
    let widened: Vec<Vec<[f64; 4]>> = homogeneous
        .iter()
        .map(|row| {
            let [a, b] = *row.as_slice() else {
                return None;
            };
            let (wa, wb) = (a[3], b[3]);
            if !(wa.is_finite() && wb.is_finite() && wa > 0.0 && wb > 0.0 && (wa - wb).abs() <= 1e-12 * wa.max(wb)) {
                return None;
            }
            let pa = [a[0] / wa, a[1] / wa, a[2] / wa];
            let pb = [b[0] / wb, b[1] / wb, b[2] / wb];
            let lerp = |s: f64, w: f64| [(pa[0] + (pb[0] - pa[0]) * s) * w, (pa[1] + (pb[1] - pa[1]) * s) * w, (pa[2] + (pb[2] - pa[2]) * s) * w, w];
            Some(vec![lerp(s0, wa), lerp(s1, wb)])
        })
        .collect::<Option<Vec<_>>>()?;
    Some((
        BSurface::RationalSpline { u_knots: u_knots.clone(), v_knots: vec![new_v0, new_v0, new_v1, new_v1], homogeneous: widened },
        [new_v0, new_v1],
    ))
}

pub(crate) fn onto_form(form: &BSurface, label: &BSurface, domain: [[f64; 2]; 2], tolerance: f64, pcs: &mut [Vec<Curve2>]) -> usize {
    let reach = form_reach(label, domain[1], tolerance);
    let ranges = solidcore_ops::label::surface_natural(form);
    let height = matches!(label, BSurface::Cylinder { .. } | BSurface::Cone { .. });
    let mut moved = 0;
    for c in pcs.iter_mut().flatten() {
        let (joints, mut points) = match &*c {
            Curve2::Spline { knots, points } => (joint_groups(knots, points.len()), points.iter().map(|p| Some(*p)).collect::<Vec<_>>()),
            Curve2::RationalSpline { knots, homogeneous } => {
                (joint_groups(knots, homogeneous.len()), homogeneous.iter().map(|h| (h[2] > 0.0).then(|| [h[0] / h[2], h[1] / h[2]])).collect())
            }
        };
        let singles: Vec<Vec<usize>> = (0..points.len()).map(|i| vec![i]).collect();
        // A move along one direction by its whole reach moves the surface by up to `tolerance`;
        // moves along both add (the triangle inequality), so a point is moved along a second
        // direction only while the two moves' shares of their reaches sum to at most one.
        let mut spent = vec![0.0_f64; points.len()];
        for (d, reach) in reach.iter().enumerate() {
            let Some(Natural::Range(a, b)) = ranges.get(d) else { continue };
            if *reach <= 0.0 {
                continue;
            }
            // The end a point lies past, and the move onto it.
            let past = |p: Option<[f64; 2]>| {
                let x = p?.get(d).copied()?;
                if x < *a {
                    Some((*a, *a - x))
                } else if x > *b {
                    Some((*b, *b - x))
                } else {
                    None
                }
            };
            for group in if height && d == 1 { &joints } else { &singles } {
                let needs: Vec<(usize, f64, f64)> =
                    group.iter().filter_map(|&i| past(points.get(i).copied().flatten()).map(|(end, by)| (i, end, by))).collect();
                let Some(&(far, end, by)) = needs.iter().max_by(|x, y| x.2.abs().total_cmp(&y.2.abs())) else { continue };
                let share = by.abs() / *reach;
                let fits = |i: usize| spent.get(i).is_some_and(|s| s + share <= 1.0);
                // (where the point lands, the farthest one exactly on its end)
                let lands = |i: usize| {
                    points.get(i).copied().flatten().and_then(|p| p.get(d).copied()).is_some_and(|x| {
                        let y = if i == far { end } else { x + by };
                        *a <= y && y <= *b
                    })
                };
                let together = needs.iter().all(|n| n.2.signum() == by.signum()) && group.iter().all(|&i| fits(i) && lands(i));
                if together {
                    for &i in group {
                        let (Some(Some(p)), Some(s)) = (points.get_mut(i), spent.get_mut(i)) else { continue };
                        let Some(x) = p.get_mut(d) else { continue };
                        *x = if i == far { end } else { *x + by };
                        *s += share;
                        moved += 1;
                    }
                    continue;
                }
                // No one move lands the whole group on the range: each point past an end alone.
                for &(i, end, by) in &needs {
                    let share = by.abs() / *reach;
                    let (Some(Some(p)), Some(s)) = (points.get_mut(i), spent.get_mut(i)) else { continue };
                    let Some(x) = p.get_mut(d) else { continue };
                    if *s + share <= 1.0 {
                        *x = end;
                        *s += share;
                        moved += 1;
                    }
                }
            }
        }
        match c {
            Curve2::Spline { points: out, .. } => {
                for (o, p) in out.iter_mut().zip(&points) {
                    if let Some(p) = p {
                        *o = *p;
                    }
                }
            }
            Curve2::RationalSpline { homogeneous, .. } => {
                for (h, p) in homogeneous.iter_mut().zip(&points) {
                    let Some(p) = p else { continue };
                    if *p != [h[0] / h[2], h[1] / h[2]] {
                        (h[0], h[1]) = (p[0] * h[2], p[1] * h[2]);
                    }
                }
            }
        }
    }
    moved
}

/// The control points of a pcurve of `count` points on `knots` that [`onto_form`] moves together:
/// at each interior knot of the degree's multiplicity (where the curve is a chain of Bézier pieces
/// and may turn), the joint point and the points either side of it, merged where two such
/// groups share a point (a quadratic's or a polyline's); every other point alone. Every point is
/// in one group, the groups in the order of their points; all alone where the knots do not fit
/// the count. Joints come in the knots' order and two groups share a point only when they are
/// consecutive, so each group is a run of consecutive points, found in one pass.
pub(crate) fn joint_groups(knots: &[f64], count: usize) -> Vec<Vec<usize>> {
    // each joint's run `[first, last]` of points, a run that reaches the one before joined to it
    let mut runs: Vec<[usize; 2]> = Vec::new();
    if let Some(degree) = knots.len().checked_sub(count + 1).filter(|d| *d > 0) {
        let mut i = degree + 1;
        while let Some(&k) = knots.get(i).filter(|_| i < count) {
            let m = knots.iter().skip(i).take_while(|&&x| x == k).count();
            if m == degree && i >= 2 {
                // The joint is point i - 1, between points i - 2 and i: one group.
                match runs.last_mut() {
                    Some(last) if last[1] >= i - 2 => last[1] = i,
                    _ => runs.push([i - 2, i]),
                }
            }
            i += m.max(1);
        }
    }
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut next = 0;
    for [first, last] in runs {
        out.extend((next..first).map(|j| vec![j]));
        out.push((first..=last).collect());
        next = last + 1;
    }
    out.extend((next..count).map(|j| vec![j]));
    out
}

/// A spline face's pcurves put on the surface's knot range where they run a little past it, when
/// that moves the surface within their edge's tolerance (`tolerances`, as `pcs`): the parameter
/// tolerance that edge has on this patch. The kernel moves the control points and proves the
/// bound, along u and v at once ([`SurfaceEval::pcurve_onto_knots`]); the gap to the edge is then
/// measured and covered (`raise_edges`). A pcurve it refuses (farther past, past both ranges of
/// a rational patch, or on a closed patch) is left as it is: the patch is continued to reach it
/// where it can be ([`extend`]), else the record check refuses it. The number of moves made.
pub(crate) fn onto_knots(surface: &BSurface, tolerances: &[Vec<f64>], pcs: &mut [Vec<Curve2>]) -> usize {
    let Ok(on) = SurfaceEval::new(surface) else { return 0 };
    let mut moved = 0;
    for (tl, pc) in tolerances.iter().zip(pcs.iter_mut()) {
        for (&tolerance, c) in tl.iter().zip(pc.iter_mut()) {
            if let Ok(Some((onto, _))) = on.pcurve_onto_knots(c, tolerance) {
                *c = onto;
                moved += 1;
            }
        }
    }
    moved
}

/// The parameter box around every pcurve's control points (`[[u_lo, u_hi], [v_lo, v_hi]]`): a
/// pcurve lies within it. Empty (lows above highs) where there are none.
pub(crate) fn pcurve_box(pcs: &[Vec<Curve2>]) -> [[f64; 2]; 2] {
    let mut out = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for c in pcs.iter().flatten() {
        let pts: Vec<[f64; 2]> = match c {
            Curve2::Spline { points, .. } => points.clone(),
            Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().filter(|h| h[2] > 0.0).map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
        };
        for p in pts {
            for (o, x) in out.iter_mut().zip(p) {
                o[0] = o[0].min(x);
                o[1] = o[1].max(x);
            }
        }
    }
    out
}

/// A face's pcurves on a surface that closes on itself (`surface`, its loops `edge_loops`, as
/// `pcs`) put on the surface's range along each closed direction where the fit leaves one past
/// it by more than a billionth of the period (as the base period holds a trim, and the seam
/// completion moves a trim further out by whole periods), but by no more than the use misses
/// the uses beside it in its loop at its own two vertices: its control points past an end move
/// onto that end. Left there, the seam completion moves the use a whole period, to the seam's
/// other side, a period from the uses it joins (face #553893 of the Pro Shop file, a period of
/// 0.0215 and a seam use 4.3e-11 past it). A use further past crosses the seam, and a loop of
/// one use has no neighbour: those stay. The miss counts only the uses beside it that end on the
/// seam, and a use with none stays: in a loop lifted past the seam, whose next use starts a turn
/// back (as at a sphere's pole), that jump is no rounding, and put on the seam the use would lie
/// a quarter turn from its edge. The miss is taken around the period, the seam's two sides being
/// one place: a use from one side beside a use ending on the other misses it by nothing. A
/// B-spline is a convex combination of its control points, so the pcurve then lies on the range,
/// and moves by no more than its points did; the gap to the edge is measured and covered
/// (`raise_edges`). The number of uses moved.
pub(crate) fn onto_seam(surface: &BSurface, edge_loops: &[Vec<(u32, bool)>], pcs: &mut [Vec<Curve2>]) -> usize {
    let Ok(on) = SurfaceEval::new(surface) else { return 0 };
    let domain = on.domain();
    let mut moved = 0;
    for (l, pc) in edge_loops.iter().zip(pcs.iter_mut()) {
        let n = pc.len();
        if n < 2 || l.len() != n {
            continue;
        }
        // Where each use starts and ends, in the loop's direction.
        let ends: Vec<Option<([f64; 2], [f64; 2])>> = l
            .iter()
            .zip(pc.iter())
            .map(|(&(_, forward), c)| {
                let [a, b] = c.interval()?;
                let (s, e) = (solidcore_ops::pcurve::eval(c, a)?, solidcore_ops::pcurve::eval(c, b)?);
                Some(if forward { (s, e) } else { (e, s) })
            })
            .collect();
        for d in 0..2 {
            let (Some(Some(period)), Some(Some((lo, hi)))) = (domain.period.get(d), domain.range.get(d)) else { continue };
            let (lo, hi) = (lo.min(*hi), lo.max(*hi));
            let round = 1e-9 * period;
            if !(round > 0.0 && lo.is_finite() && hi.is_finite()) {
                continue;
            }
            for k in 0..n {
                let (Some(before), Some(after)) = ((k + n - 1).checked_rem(n), (k + 1).checked_rem(n)) else {
                    continue;
                };
                let (Some(Some((start, end))), Some(Some((_, prev_end))), Some(Some((next_start, _)))) =
                    (ends.get(k), ends.get(before), ends.get(after))
                else {
                    continue;
                };
                // How far it misses the uses beside it that end on the seam, at its vertices, as
                // points on the surface (the seam's two sides, `lo` and `hi`, are one place, so a
                // use from `hi` beside one ending at `lo` misses it by nothing, not a turn); none
                // of them on the seam, it stays.
                let at = |q: &[f64; 2]| q.get(d).copied().unwrap_or(f64::NAN);
                let on_end = |x: f64| (x - lo).abs() <= round || (x - hi).abs() <= round;
                let apart = |a: f64, b: f64| {
                    let r = (a - b).rem_euclid(*period);
                    r.min(*period - r)
                };
                let misses: Vec<f64> = [(at(start), at(prev_end)), (at(end), at(next_start))]
                    .into_iter()
                    .filter(|&(_, beside)| on_end(beside))
                    .map(|(own, beside)| apart(own, beside))
                    .collect();
                if misses.is_empty() {
                    continue;
                }
                let miss = misses.into_iter().fold(0.0f64, f64::max);
                let Some(c) = pc.get_mut(k) else { continue };
                let xs: Vec<f64> = control_points(c).iter().map(at).collect();
                let past = xs.iter().fold(0.0f64, |m, &x| m.max(lo - x).max(x - hi));
                if !(past > round && past <= miss) {
                    continue;
                }
                let onto = |x: f64| x.max(lo).min(hi);
                match c {
                    Curve2::Spline { points, .. } => points.iter_mut().filter_map(|p| p.get_mut(d)).for_each(|x| *x = onto(*x)),
                    Curve2::RationalSpline { homogeneous, .. } => {
                        for h in homogeneous.iter_mut().filter(|h| h[2] > 0.0) {
                            let w = h[2];
                            if let Some(x) = h.get_mut(d) {
                                let y = onto(*x / w);
                                if y != *x / w {
                                    *x = y * w;
                                }
                            }
                        }
                    }
                }
                moved += 1;
            }
        }
    }
    moved
}

/// The control points of `c` in (u, v).
fn control_points(c: &Curve2) -> Vec<[f64; 2]> {
    match c {
        Curve2::Spline { points, .. } => points.clone(),
        Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
    }
}

/// Keeps each spline face of `brep` on the piece of its surface between the creases on either
/// side of it (the kernel's, and each knot of the degree's multiplicity, [`with_full_knots`]), its
/// box cut to the piece, and returns how many it kept so. A face on one span of a
/// spline that turns where the face ends (a corner written with the sides it continues into)
/// otherwise holds the turn, which is no part of it: the kernel's check refuses a surface creased
/// in its own domain, and an offset of the face takes its normal at that edge from the span past
/// it.
///
/// Where the face's loops reach past a crease (by the rounding of the file's coordinates), the
/// piece is the one on the side they reach least past ([`piece_at_edges`]), and the face's
/// pcurves are put into it ([`into_box`]). The face keeps the piece when each use's move on the
/// surface ([`move_bound`]) is within its edge's tolerance (or the file's, `stated`, if larger).
/// Each moved edge's tolerance is then raised so that the kernel's zone of it (`zone_tolerance`,
/// half of it, the margin the kernel's own pcurves are held to) grows by the move, so a pcurve
/// the old zone held, moved, lies in the new one; and the face keeps the piece only if that
/// leaves the tolerance within [`MAX_TOLERANCE`], past which the record's consumer refuses the
/// edge. A move the kernel gives no bound for keeps the whole surface. The
/// raises are judged face by face and made at the end, each edge raised by the most any of its
/// faces needs. A face with a NURBS form, a vertex loop or no pcurve keeps its surface.
/// Cancellation, a fuel stop and an unported kernel path are passed on.
pub(crate) fn keep_smooth_pieces(brep: &mut Brep, stated: f64) -> R<usize> {
    use solidcore::curve::from_parameters::zone_tolerance;
    // the tolerance whose zone is `m` (`zone_tolerance` is linear)
    let widen = |m: f64| m / zone_tolerance(1.0);
    let tolerances: Vec<f64> = brep.edges.iter().map(|e| e.tolerance).collect();
    let mut raise = vec![0.0f64; brep.edges.len()];
    let mut kept = 0;
    for face in &mut brep.faces {
        if face.nurbs.is_some() || !matches!(face.surface, BSurface::Spline { .. } | BSurface::RationalSpline { .. }) {
            continue;
        }
        // a vertex loop's point need not lie in the hull of the edges' pcurves
        let Some(pcurves) = face
            .loops
            .iter()
            .map(|l| match l {
                Loop::Edges { edges } => Some(edges.iter().map(|u| (*u.pcurve).clone()).collect::<Vec<_>>()),
                Loop::Vertex { .. } => None,
            })
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let Some(hull) = pcurve_hull(&pcurves) else { continue };
        let Some(mut creases) = crate::kernel::spline_creases(&face.surface, face.domain)? else { continue };
        with_full_knots(&mut creases, &face.surface);
        let Some(piece) = piece_at_edges(&creases, hull) else { continue };
        if creases.iter().zip(piece).all(|((range, _), p)| *range == p) {
            continue;
        }
        let Ok(eval) = SurfaceEval::new(&face.surface) else { continue };
        let edges_of = |l: &Loop| match l {
            Loop::Edges { edges } => edges.iter().map(|u| u.edge as usize).collect(),
            Loop::Vertex { .. } => Vec::new(),
        };
        let uses: Vec<usize> = face.loops.iter().flat_map(edges_of).collect();
        // each pcurve put into the piece, and the raise its edge then needs
        let mut moved = Vec::new();
        let mut needs = Vec::new();
        for (c, e) in pcurves.into_iter().flatten().zip(uses) {
            let mut c = c;
            let before = points_box(&c);
            let shift = into_box(&mut c, piece);
            if shift != [0.0, 0.0] {
                let bound = before.zip(points_box(&c)).and_then(|(b, a)| move_bound(&eval, b, a, shift));
                let fits = |m: f64| tolerances.get(e).is_some_and(|own| m <= own.max(stated));
                let Some(m) = bound.filter(|m| fits(*m)) else { break };
                needs.push((e, widen(m)));
            }
            moved.push(c);
        }
        let all = pcurves_count(&face.loops);
        let within = |&(e, r): &(usize, f64)| match (tolerances.get(e), raise.get(e)) {
            (Some(own), Some(had)) => own + had.max(r) <= MAX_TOLERANCE,
            _ => false,
        };
        if moved.len() != all || !needs.iter().all(within) {
            continue;
        }
        let Some(surface) = crate::kernel::spline_piece(&face.surface, face.domain, piece)? else { continue };
        let mut moved = moved.into_iter();
        for l in &mut face.loops {
            let Loop::Edges { edges } = l else { continue };
            for (u, c) in edges.iter_mut().zip(moved.by_ref()) {
                u.pcurve = c.into();
            }
        }
        for (e, r) in needs {
            if let Some(x) = raise.get_mut(e) {
                *x = x.max(r);
            }
        }
        let [[u0, u1], [v0, v1]] = piece;
        let [[a0, a1], [b0, b1]] = face.domain;
        face.domain = [[a0.max(u0), a1.min(u1)], [b0.max(v0), b1.min(v1)]];
        face.surface = surface;
        kept += 1;
    }
    for (e, r) in brep.edges.iter_mut().zip(raise) {
        e.tolerance += r;
    }
    Ok(kept)
}

/// The number of edge uses in `loops`.
fn pcurves_count(loops: &[Loop]) -> usize {
    loops
        .iter()
        .map(|l| match l {
            Loop::Edges { edges } => edges.len(),
            Loop::Vertex { .. } => 0,
        })
        .sum()
}

/// `creases` with each inner knot of spline `surface` of its degree's multiplicity or more added, in
/// u and in v: across such a knot the surface is only continuous whatever its points, so a face of
/// a file beside it is kept to its own piece however little the surface turns there. The kernel's
/// creases (`calculate_continuities`) read a turn of up to half a degree there as tangent, the
/// check's tolerance, and an offset across a turn `a` at distance `d` opens a gap of
/// `2 |d| sin(a / 2)`. A surface tangent there to its numbers' rounding is cut too, so the cut does
/// not depend on where the body lies. The knots and degrees are the record's (a full knot vector:
/// `points + degree + 1` knots); a surface whose counts do not agree adds none.
pub(crate) fn with_full_knots(creases: &mut solidcore::surface::face_surface::Creases, surface: &BSurface) {
    let (u_knots, v_knots, [nu, nv]) = match surface {
        BSurface::Spline { u_knots, v_knots, points } => (u_knots, v_knots, [points.len(), points.first().map_or(0, Vec::len)]),
        BSurface::RationalSpline { u_knots, v_knots, homogeneous } => {
            (u_knots, v_knots, [homogeneous.len(), homogeneous.first().map_or(0, Vec::len)])
        }
        _ => return,
    };
    for (([first, last], at), (knots, count)) in creases.iter_mut().zip([(u_knots, nu), (v_knots, nv)]) {
        let Some(degree) = knots.len().checked_sub(count + 1).filter(|&p| p > 0) else { continue };
        for run in knots.chunk_by(|a, b| a == b) {
            let Some(&t) = run.first() else { continue };
            if run.len() >= degree && t > *first && t < *last {
                at.push(t);
            }
        }
        at.sort_by(f64::total_cmp);
        at.dedup();
    }
}

/// The piece `[[u0, u1], [v0, v1]]` of a spline between the creases nearest a face (`creases`,
/// the knot ranges and creased knots in u and v), whose loops' control points lie in `hull`;
/// `None` where the loops leave the surface's range. A crease the loops reach past by no more
/// than `100 SM_EFF_ZERO (1 + |t|)` in that parameter (the distance within which
/// `BSplineSurface::split_at` takes a parameter for the knot) is at their edge; so is one they
/// reach past by more, on the side they reach least past it, for [`keep_smooth_pieces`] to judge
/// by the move that putting the loops into the piece takes (a crease inside the face takes a
/// move far past any tolerance, and the face keeps its surface).
pub(crate) fn piece_at_edges(creases: &solidcore::surface::face_surface::Creases, hull: [[f64; 2]; 2]) -> Option<[[f64; 2]; 2]> {
    let mut piece = [[0.0; 2]; 2];
    for (([first, last], at), (out, [lo, hi])) in creases.iter().zip(piece.iter_mut().zip(hull)) {
        let snap = |t: f64| 100.0 * solidcore::math::EFF_ZERO * (1.0 + t.abs());
        if lo < first - snap(*first) || hi > last + snap(*last) {
            return None;
        }
        let (mut from, mut to) = (*first, *last);
        for &t in at {
            let low = if t <= lo + snap(t) {
                true
            } else if t >= hi - snap(t) {
                false
            } else {
                t - lo <= hi - t
            };
            if low {
                from = from.max(t);
            } else {
                to = to.min(t);
            }
        }
        *out = [from, to];
    }
    Some(piece)
}

/// A bound on how far the points of a pcurve move on the surface `eval` when its control points
/// move from the box `before` (`[[u0, u1], [v0, v1]]`) to the box `after`, by at most `shift`
/// along u and along v. A pcurve is a convex combination of its control points (weights
/// positive and kept), so each of its points moves by at most those shifts, from a point in
/// `before` to one in `after`: along u to its new u at its old v, then along v at its new u (or
/// v first), each leg within the strip of both boxes' values along it and the one box's values
/// across it, bounded by the kernel on each knot span it meets
/// ([`SurfaceEval::piece_shift_bound`]). The lesser of the two orders the kernel bounds; `None`
/// where it bounds neither.
pub(crate) fn move_bound(eval: &SurfaceEval, before: [[f64; 2]; 2], after: [[f64; 2]; 2], shift: [f64; 2]) -> Option<f64> {
    let ([bu, bv], [au, av], [su, sv]) = (before, after, shift);
    let both = |[a0, a1]: [f64; 2], [c0, c1]: [f64; 2]| [a0.min(c0), a1.max(c1)];
    let leg = |d: usize, along: [f64; 2], across: [f64; 2], o: f64| -> Option<f64> {
        if o == 0.0 {
            return Some(0.0);
        }
        eval.piece_shift_bound(d, along, across, o).ok()
    };
    let (along_u, along_v) = (both(bu, au), both(bv, av));
    // the sum of two bounds rounded up
    let sum = |(a, b): (f64, f64)| (a + b) * (1.0 + f64::EPSILON);
    let u_first = leg(0, along_u, bv, su).zip(leg(1, along_v, au, sv)).map(sum);
    let v_first = leg(1, along_v, bu, sv).zip(leg(0, along_u, av, su)).map(sum);
    match (u_first, v_first) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// The box `[[u0, u1], [v0, v1]]` of pcurve `c`'s control points; `None` without one.
fn points_box(c: &Curve2) -> Option<[[f64; 2]; 2]> {
    let pts = control_points(c);
    let [u, v] = *pts.first()?;
    Some(pts.iter().fold([[u, u], [v, v]], |[[a0, a1], [b0, b1]], &[u, v]| [[a0.min(u), a1.max(u)], [b0.min(v), b1.max(v)]]))
}

/// Puts pcurve `c`'s control points into `piece` (a rational one's points, its weights kept) and
/// returns the largest move along u and along v.
fn into_box(c: &mut Curve2, piece: [[f64; 2]; 2]) -> [f64; 2] {
    let [[u0, u1], [v0, v1]] = piece;
    let mut moved = [0.0f64; 2];
    let fit = |x: &mut f64, lo: f64, hi: f64, m: &mut f64| {
        // `max` then `min`: no panic where a degenerate piece has `lo > hi`
        let y = x.max(lo).min(hi);
        *m = m.max((y - *x).abs());
        *x = y;
    };
    let [mu, mv] = &mut moved;
    match c {
        Curve2::Spline { points, .. } => {
            for p in points {
                fit(&mut p[0], u0, u1, mu);
                fit(&mut p[1], v0, v1, mv);
            }
        }
        Curve2::RationalSpline { homogeneous, .. } => {
            for h in homogeneous {
                let w = h[2];
                let (mut x, mut y) = (h[0] / w, h[1] / w);
                fit(&mut x, u0, u1, mu);
                fit(&mut y, v0, v1, mv);
                (h[0], h[1]) = (x * w, y * w);
            }
        }
    }
    moved
}

/// The box `[[u0, u1], [v0, v1]]` of every pcurve's control points, which holds the face's loops;
/// `None` without a pcurve, and where a rational pcurve has a weight that is not positive and
/// finite (its curve then need not lie in its points' hull).
pub(crate) fn pcurve_hull(pcs: &[Vec<Curve2>]) -> Option<[[f64; 2]; 2]> {
    let mut hull: Option<[[f64; 2]; 2]> = None;
    for c in pcs.iter().flatten() {
        if let Curve2::RationalSpline { homogeneous, .. } = c
            && !homogeneous.iter().all(|h| h[2] > 0.0 && h[2].is_finite())
        {
            return None;
        }
        for [u, v] in control_points(c) {
            let h = hull.get_or_insert([[u, u], [v, v]]);
            *h = [[h[0][0].min(u), h[0][1].max(u)], [h[1][0].min(v), h[1][1].max(v)]];
        }
    }
    hull.filter(|h| h.iter().flatten().all(|x| x.is_finite()))
}

/// The parameter box around every pcurve's control points, padded a little, within the
/// surface's natural domain (at most one turn where periodic).
pub(crate) fn face_domain(surface: &BSurface, pcs: &[Vec<Curve2>]) -> R<[[f64; 2]; 2]> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for c in pcs.iter().flatten() {
        let pts: Vec<[f64; 2]> = match c {
            Curve2::Spline { points, .. } => points.clone(),
            Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().filter(|h| h[2] > 0.0).map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
        };
        for p in pts {
            for ((lo, hi), x) in lo.iter_mut().zip(hi.iter_mut()).zip(p) {
                *lo = lo.min(x);
                *hi = hi.max(x);
            }
        }
    }
    let natural = solidcore_ops::label::surface_natural(surface);
    let mut out = [[0.0; 2]; 2];
    for (d, (a, b)) in lo.into_iter().zip(hi).enumerate() {
        if !(a.is_finite() && b.is_finite() && a <= b) {
            return Err("a face without pcurves".into());
        }
        let pad = 1e-6 * (1.0 + (b - a)) + 1e-9 * a.abs().max(b.abs());
        let (mut x, mut y) = (a - pad, b + pad);
        match natural.get(d) {
            Some(Natural::Periodic) => {
                if y - x > TAU {
                    x = a;
                    y = a + TAU;
                }
            }
            // A direction not closed on itself: the box is the reader's to choose within the
            // natural range (all of it for a plane, or along a cylinder's axis), and SMLib
            // refuses a surface whose opposite sides lie within its tolerance of each other
            // (`SmSurface` test #6, "partially coincident boundaries"), so a sliver face's box
            // is at least `OPEN_DOMAIN_SPAN` across where its range has room: widened about its
            // middle, and shifted off a bound it would cross. Pcurves wholly outside the range
            // stay an empty box.
            Some(Natural::Range(n0, n1)) => {
                x = x.max(*n0);
                y = y.min(*n1);
                if x < y && y - x < OPEN_DOMAIN_SPAN {
                    let span = OPEN_DOMAIN_SPAN.min(*n1 - *n0);
                    // the box's latest start: the range's own where the range is narrower than
                    // the span (`n1 - span` there is `n0`, which rounding may put below it)
                    let last = if span < OPEN_DOMAIN_SPAN { *n0 } else { *n1 - span };
                    // the range is the surface's, from the file: refused where it leaves no
                    // room (crossed, or not a number), never clamped into one
                    if !(*n0 <= last) {
                        return Err(format!("a face's natural range [{n0}, {n1}] leaves no room for a box {span} across"));
                    }
                    let lo = (0.5 * (x + y) - 0.5 * span).clamp(*n0, last);
                    (x, y) = (lo, (lo + span).min(*n1));
                }
            }
            None => {}
        }
        if !(x < y) {
            return Err("an empty face domain".into());
        }
        if let Some(slot) = out.get_mut(d) {
            *slot = [x, y];
        }
    }
    Ok(out)
}

/// An edge on a closed (periodic) spline over `interval` in the spline's parameter, which may
/// lie a whole number of periods from the curve's own range and run across its seam (a producer
/// that evaluates a periodic spline modulo its period): the curve and interval the record takes,
/// the interval moved into the range by whole periods, and the curve restarted there (exactly:
/// knot insertion) when the edge runs across the seam, as the STEP reader reads such an edge.
/// An end a rounding from the seam is at the seam: an edge all the way round, start to end, is
/// the curve as it is.
pub fn periodic_edge(curve: BCurve, [t0, t1]: [f64; 2]) -> R<(BCurve, [f64; 2])> {
    let Natural::Range(a, b) = curve.natural() else { return Err("a periodic spline without a range".into()) };
    let period = b - a;
    // Rounding is allowed for (`eps`): an edge all the way round may be written a rounding long.
    let eps = 1e-9 * period;
    if !(period > 0.0) || !(t0 <= t1) || !(t1 - t0 <= period + eps) {
        return Err("an edge longer than its periodic spline's period".into());
    }
    let turns = ((t0 - a) / period).floor();
    let (mut lo, mut hi) = (t0 - turns * period, t1 - turns * period);
    // Moving by whole periods rounds: a start a rounding short of the range's end is the seam
    // (the range's start), and an end a rounding past it is that end, as the STEP reader takes an
    // end within a rounding of its seam. A restart is only ever strictly inside the range. An edge
    // that ends before the range does (a short one a rounding short of it) stays where it is.
    if b - lo <= eps && hi > b {
        (lo, hi) = (a, hi - period);
    }
    if lo - a <= eps {
        lo = a;
    }
    if hi <= b + eps {
        return Ok((curve, [lo, hi.min(b)]));
    }
    Ok((crate::kernel::restart_curve(&curve, lo)?, [lo, hi]))
}

/// The exact spline of a parabola edge over `interval` in the parabola's parameter: about
/// `vertex`, `axis` its plane's normal, `reference` its axis of symmetry, `focal` its focal
/// distance (`vertex + f t² x + 2 f t y`).
pub fn parabola_curve(vertex: P3, axis: P3, reference: P3, focal: f64, interval: [f64; 2]) -> BCurve {
    crate::topology::parabola_curve(&crate::geom::Placement { origin: vertex, axis, ref_direction: reference }, focal, interval)
}

/// The exact spline of a hyperbola edge over `interval` in the hyperbola's parameter: about
/// `center`, `axis` its plane's normal, `reference` its major axis (`center + a cosh t x +
/// b sinh t y`). Its ends and knots are at the hyperbola's parameters; between knots its
/// parameter is not the hyperbola's (see `topology::hyperbola_curve`).
pub fn hyperbola_curve(center: P3, axis: P3, reference: P3, radii: [f64; 2], interval: [f64; 2]) -> BCurve {
    crate::topology::hyperbola_curve(&crate::geom::Placement { origin: center, axis, ref_direction: reference }, radii[0], radii[1], interval)
}

/// A B-spline curve of `degree` on its full knot vector `knots` (one knot per entry, `points`
/// plus `degree` plus one of them) over `points`, rational with `weights` when given: the
/// record's spline, an unclamped knot vector (a periodic spline written with uniform knots)
/// clamped by knot insertion ([`clamped`]). The conversion is `solidcore_nurbs::net::curve_net`, which a
/// net given to the kernel shares.
pub fn spline_curve(degree: usize, knots: Vec<f64>, points: &[[f64; 3]], weights: Option<&[f64]>) -> R<BCurve> {
    let (knots, homogeneous) = solidcore_nurbs::net::curve_net(degree, knots, points, weights).map_err(|e| e.to_string())?;
    Ok(match weights {
        None => BCurve::Spline { knots, points: homogeneous.iter().map(|h| [h[0], h[1], h[2]]).collect() },
        Some(_) => BCurve::RationalSpline { knots, homogeneous },
    })
}

/// A B-spline surface of degrees `[u, v]` on full knot vectors `[u, v]` over `points` (row i
/// along u, entry j along v), rational with `weights` when given: the record's spline surface,
/// unclamped knots in either direction clamped by knot insertion, line by line. Within the reader's budget
/// of points, the conversion is `solidcore_nurbs::net::tensor_net`, which a net given to the
/// kernel (`surface.from_net`) shares, so one net makes one record either way.
pub fn spline_surface(degrees: [usize; 2], knots: [Vec<f64>; 2], points: &[Vec<[f64; 3]>], weights: Option<&[Vec<f64>]>) -> R<BSurface> {
    let nu = points.len();
    let nv = points.first().map_or(0, Vec::len);
    let net = solidcore::eval::MAX_EVAL_POINTS.min(crate::read::MAX_CTRL);
    if nu.checked_mul(nv).is_none_or(|n| n > net) {
        return Err(unsupported(format!("a B-spline surface with {nu} × {nv} control points")));
    }
    solidcore_nurbs::net::tensor_net(degrees, knots, points, weights).map_err(|e| e.to_string())
}

/// A spline of `degree` on `knots` over `homogeneous` control points with an unclamped knot
/// vector as the same spline clamped at its domain's ends, exactly (knot insertion); a clamped
/// one comes back as it is (`solidcore_nurbs::net::clamped`).
pub(crate) fn clamped(degree: usize, knots: Vec<f64>, homogeneous: Vec<[f64; 4]>) -> Result<(Vec<f64>, Vec<[f64; 4]>), String> {
    solidcore_nurbs::net::clamped(degree, knots, homogeneous).map_err(|e| e.to_string())
}

/// `grid`'s columns as rows.
pub(crate) fn transposed(grid: &[Vec<[f64; 4]>]) -> Vec<Vec<[f64; 4]>> {
    solidcore_nurbs::net::transposed(grid)
}

#[cfg(test)]
#[path = "assembly_tests.rs"]
mod tests;

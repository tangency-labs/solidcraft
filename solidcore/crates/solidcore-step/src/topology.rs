//! STEP topology (ISO 10303-42 topology and geometric model entities) into the kernel-neutral
//! B-rep, schema 4 ([`solidcore_record::brep`]). Written from the public
//! ISO 10303-42 specification.
//!
//! Each MANIFOLD_SOLID_BREP, BREP_WITH_VOIDS and SHELL_BASED_SURFACE_MODEL becomes one
//! [`Brep`]: a closed shell separates the infinite region from a solid (or, as a void, a solid
//! from its cavity); an open shell lies in the infinite region. A solid that cannot be read is
//! skipped with its reason and the rest of the file is still read.
//!
//! Geometry: LINE, CIRCLE, ELLIPSE, B-spline curves and POLYLINE map to the schema's curve kinds
//! (SURFACE_CURVE and its subtypes by their 3D curve, TRIMMED_CURVE by its basis: the edge's
//! vertices bound it); PLANE, CYLINDRICAL_, CONICAL_, SPHERICAL_ and (ring) TOROIDAL_SURFACE and
//! B-spline surfaces map to the surface kinds (RECTANGULAR_TRIMMED_SURFACE by its basis). Anything
//! else refuses its solid ("not supported yet: …").
//!
//! Orientation: an EDGE_CURVE's interval is the parameters of its vertices on its curve, from
//! min to max; the schema edge runs with the STEP edge or against it (`same_sense` .F. on a
//! closed curve, or vertices in decreasing parameter order on an open one), and each oriented
//! edge's `forward` says how the loop runs along the schema edge. Loops are stored relative to
//! the surface's natural normal: FACE_BOUND orientation and ADVANCED_FACE same_sense both
//! reverse a loop, and same_sense (with ORIENTED_FACE and ORIENTED_CLOSED_SHELL orientation)
//! gives the oriented face's side.
//!
//! Tolerances: the representation context's distance uncertainty (default [`DEFAULT_TOLERANCE`]
//! when the file has none, never below [`MIN_TOLERANCE`]) is the brep's tolerance and every
//! vertex's and edge's to start with. A vertex measurably off its curve or surface, or an edge
//! whose curve lies measurably off a face's surface, gets that distance (with margin) as its
//! tolerance, and the solid's notes say how many and how far.
//! Pcurves use a separate construction tolerance, never coarser than [`DEFAULT_TOLERANCE`]
//! merely because the context states a coarse uncertainty. Measured gaps and explicit fit
//! deviations still carry their own allowances; the source's tolerance remains the record's.
//!
//! Pcurves are the closed forms the 3D edges have on our surfaces ([`pcurve::exact_pcurves`]); a
//! use with none gets its pcurve from the kernel ([`read_solids_with`], SMLib's own trims; with no
//! maker given, only for an intersection curve on a cylinder, cone, sphere or torus), except
//! on a face that winds round its axis more than a turn, whose pcurves are its edges' own angle
//! and height, followed round the axis (`crate::assembly`'s `wound`). The file's own PCURVE
//! entities are not used.
//!
//! Input is hostile: every reference is checked, nesting and counts are capped, and the work of
//! a whole file is bounded (shared shells count each time a solid uses them).

use crate::vec::Vec3Geom as _;
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;
use std::sync::OnceLock;

pub use crate::assembly::Solid;
use crate::assembly::{
    Assembly, Bound, EdgeB, Kind, MAX_SPLINE_DEGREE, MAX_SPLINE_POINTS, MAX_TOLERANCE, VERTEX_GAP_MARGIN, index, is_circle_seams, reverse,
    spline_curve, spline_surface, transposed, unsupported, v3,
};
use crate::kernel::{CurveEval, SurfaceEval};
use solidcore_ops::pcurve::{KernelTrims, TrimFace, Trims};
use solidcore_record::Vec3;
use solidcore_record::brep::{self, Brep, Curve as BCurve, Curve2, Frame, Natural, Surface as BSurface, Vertex};

use crate::geom::{BSplineCurve, BSplineSurface, Curve, P3, Placement, Transform, cross, dot, norm, scale, sub};
use crate::p21::{Entity, Exchange, Param};
use crate::read::{R, Reader};
use crate::units;
use solidcore::math::{EFF_ZERO, det};

mod chords;
pub(crate) mod swept;

/// Tolerance (mm) when the file states no uncertainty.
pub const DEFAULT_TOLERANCE: f64 = 1e-3;
/// The least tolerance (mm) a record gets, whatever the file states.
pub const MIN_TOLERANCE: f64 = 1e-7;
/// The loosest tolerance (mm) a face's pcurves are fitted at before the solid is refused.
pub const MAX_FIT_TOLERANCE: f64 = 1.0;
/// Most faces in one solid.
pub const MAX_FACES: usize = 500_000;
/// Most edges in one loop, and in all of one face's loops.
pub const MAX_LOOP: usize = 100_000;
/// Most bounds of one face: as many as it may have edges, so a perforated plate is held to the one
/// limit (#8873).
pub const MAX_BOUNDS: usize = MAX_LOOP;
/// Most faces read in one file, counting a shell again for each solid that uses it.
pub const MAX_FILE_FACES: usize = 5_000_000;
/// Most solid items read from one file.
pub const MAX_SOLIDS: usize = 100_000;
/// Most threads a file's solids are read on.
#[cfg(not(target_arch = "wasm32"))]
const MOST_READERS: usize = 16;
/// Their stack: no less than a main thread's, which reads a file of one solid.
#[cfg(not(target_arch = "wasm32"))]
const READER_STACK: usize = 16 << 20;
/// Deepest nesting of ORIENTED_EDGE in ORIENTED_EDGE, ORIENTED_FACE in ORIENTED_FACE.
const MAX_NESTING: usize = 4;
/// Samples along a curve when projecting a vertex onto it.
const MAX_SAMPLES: usize = 4096;
/// A solid item that could not be read, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub item: u64,
    pub message: String,
}

/// Every solid of a file: those read and those refused.
#[derive(Clone, Debug, Default)]
pub struct Solids {
    pub solids: Vec<Solid>,
    pub failures: Vec<Failure>,
}

fn entity(ex: &Exchange, id: u64) -> R<&Entity> {
    ex.get(id).ok_or_else(|| format!("missing entity #{id}"))
}

fn rid(p: Option<&Param>, what: &str) -> R<u64> {
    p.and_then(Param::as_ref_id).ok_or_else(|| format!("{what}: expected a reference"))
}

fn refs(p: Option<&Param>, what: &str) -> R<Vec<u64>> {
    let list = p.and_then(Param::as_list).ok_or_else(|| format!("{what}: expected a list"))?;
    list.iter().map(|x| x.as_ref_id().ok_or_else(|| format!("{what}: expected references"))).collect()
}

fn flag(p: Option<&Param>, what: &str) -> R<bool> {
    p.and_then(Param::as_bool).ok_or_else(|| format!("{what}: expected a boolean"))
}

/// Items and context of a representation entity (plain or complex).
pub(crate) fn representation(e: &Entity) -> Option<(Vec<u64>, Option<u64>)> {
    let p = if e.is_complex() {
        e.record("REPRESENTATION")
            .or_else(|| e.records.iter().find(|r| r.name.ends_with("REPRESENTATION") && r.params.len() >= 3).map(|r| r.params.as_slice()))?
    } else if e.name().ends_with("REPRESENTATION") {
        e.params()
    } else {
        return None;
    };
    let items = p.get(1)?.as_list()?.iter().filter_map(Param::as_ref_id).collect();
    Some((items, p.get(2).and_then(Param::as_ref_id)))
}

const SOLID_ITEMS: [&str; 4] = ["MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS", "SHELL_BASED_SURFACE_MODEL", "FACETED_BREP"];
/// The shells a file may hold outside any solid or surface model.
const SHELL_ITEMS: [&str; 4] = ["CLOSED_SHELL", "OPEN_SHELL", "ORIENTED_CLOSED_SHELL", "ORIENTED_OPEN_SHELL"];
/// The faces a file may hold outside any shell.
const FACE_ITEMS: [&str; 4] = ["ADVANCED_FACE", "FACE_SURFACE", "FACE", "ORIENTED_FACE"];

/// Whether an item is a solid or a surface model, read as a body wherever a representation lists
/// it.
pub fn is_solid_item(name: &str) -> bool {
    SOLID_ITEMS.contains(&name)
}

/// Whether an item of the file's unlisted topology ([`roots`]) is read as a body: a solid or
/// surface model, or a shell or face on its own. A representation's own shell or face items (a
/// presentation's, a tolerance's) are not bodies.
pub fn is_body_item(name: &str) -> bool {
    SOLID_ITEMS.contains(&name) || SHELL_ITEMS.contains(&name) || FACE_ITEMS.contains(&name)
}

/// The topology a file holds outside any representation, as bodies to read (a file of bare
/// geometry, or one whose topology no shape representation lists): every solid or surface model
/// no other entity refers to, then every shell no solid, model or other shell lists, then every
/// face no shell lists (each a one-face sheet), in id order within each. A presentation's reference
/// (a style, a layer, an invisibility) does not count: a styled loose shell is still unlisted. As
/// solidcore's
/// step-import read such files (#2583, topology first): what the file's topology holds is read
/// whether or not a product structure names it.
pub fn roots(ex: &Exchange) -> Vec<u64> {
    fn refer(p: &Param, out: &mut HashSet<u64>, depth: usize) {
        match p {
            Param::Ref(id) => {
                out.insert(*id);
            }
            Param::List(items) | Param::Typed(_, items) if depth < 64 => {
                for q in items {
                    refer(q, out, depth + 1);
                }
            }
            _ => {}
        }
    }
    let presentation = |name: &str| name.ends_with("STYLED_ITEM") || matches!(name, "PRESENTATION_LAYER_ASSIGNMENT" | "INVISIBILITY");
    let mut referenced = HashSet::new();
    for e in ex.entities.values() {
        for r in e.records.iter().filter(|r| !presentation(&r.name)) {
            for p in &r.params {
                refer(p, &mut referenced, 0);
            }
        }
    }
    let mut out = Vec::new();
    for kinds in [&SOLID_ITEMS[..], &SHELL_ITEMS[..], &FACE_ITEMS[..]] {
        let mut ids: Vec<u64> =
            ex.entities.iter().filter(|(id, e)| kinds.contains(&e.name()) && !referenced.contains(id)).map(|(id, _)| *id).collect();
        ids.sort_unstable();
        out.extend(ids);
    }
    out
}

/// Where each solid item sits: its representation's context, and the product that representation
/// (or one related to it) is the shape of.
struct Index {
    context: HashMap<u64, u64>,
    product: HashMap<u64, String>,
}

impl Index {
    fn new(ex: &Exchange) -> Index {
        let mut ids: Vec<u64> = ex.entities.keys().copied().collect();
        ids.sort_unstable();
        let mut context = HashMap::new();
        let mut rep_of: HashMap<u64, u64> = HashMap::new();
        let mut shape_of: HashMap<u64, u64> = HashMap::new(); // representation → PRODUCT_DEFINITION_SHAPE
        let mut links: HashMap<u64, Vec<u64>> = HashMap::new();
        for &id in &ids {
            let Some(e) = ex.get(id) else { continue };
            if let Some((items, ctx)) = representation(e) {
                for item in items {
                    if let Some(c) = ctx {
                        context.entry(item).or_insert(c);
                    }
                    rep_of.entry(item).or_insert(id);
                }
            }
            let p = e.params();
            let rf = |i: usize| p.get(i).and_then(Param::as_ref_id);
            match e.name() {
                "SHAPE_DEFINITION_REPRESENTATION" => {
                    if let (Some(d), Some(r)) = (rf(0), rf(1)) {
                        shape_of.entry(r).or_insert(d);
                    }
                }
                "SHAPE_REPRESENTATION_RELATIONSHIP" | "REPRESENTATION_RELATIONSHIP" if !e.is_complex() => {
                    if let (Some(a), Some(b)) = (rf(2), rf(3)) {
                        links.entry(a).or_default().push(b);
                        links.entry(b).or_default().push(a);
                    }
                }
                _ => {}
            }
        }
        let name_of = |pds: u64| -> Option<String> {
            let pd = ex.get(pds)?.params().get(2)?.as_ref_id()?;
            let pdf = ex.get(pd)?.params().get(2)?.as_ref_id()?;
            let product = ex.get(pdf)?.params().get(2)?.as_ref_id()?;
            let p = ex.get(product)?;
            (p.name() == "PRODUCT").then(|| p.params().get(1).or(p.params().first())).flatten()?.as_str().map(str::to_string)
        };
        let mut product = HashMap::new();
        for (&item, &rep) in &rep_of {
            if !ex.get(item).is_some_and(|e| SOLID_ITEMS.contains(&e.name())) {
                continue;
            }
            let direct = shape_of.get(&rep).copied();
            let linked = || links.get(&rep).into_iter().flatten().find_map(|r| shape_of.get(r).copied());
            if let Some(name) = direct.or_else(linked).and_then(name_of) {
                product.insert(item, name);
            }
        }
        Index { context, product }
    }
}

/// Read every solid of the file. A solid that cannot be read is listed in
/// [`Solids::failures`] with its reason; the others are still read. A face's use with no
/// closed-form pcurve is made by [`KernelTrims`] where its edge is an intersection curve (a
/// spline) on a cylinder, cone, sphere or torus; any other refuses its solid:
/// [`read_solids_with`] has a kernel make those.
pub fn read_solids(ex: &Exchange) -> Solids {
    read_solids_in(ex, Some(&IntersectionTrims), readers(), MAX_FILE_FACES)
}

/// The [`Trims`] of a read with none given: [`KernelTrims`], for the intersection curves a
/// boolean leaves on analytic curved faces.
struct IntersectionTrims;

impl Trims for IntersectionTrims {
    fn trims(&self, face: &TrimFace<'_>) -> Result<Vec<Vec<Curve2>>, String> {
        KernelTrims.trims(face)
    }

    fn takes(&self, surface: &BSurface, curve: &BCurve) -> bool {
        matches!(surface, BSurface::Cylinder { .. } | BSurface::Cone { .. } | BSurface::Sphere { .. } | BSurface::Torus { .. })
            && matches!(curve, BCurve::Spline { .. } | BCurve::RationalSpline { .. } | BCurve::SurfaceIntersection { .. })
    }
}

/// [`read_solids`], with `trims` making the pcurves of uses that have no closed form. [`KernelTrims`]
/// makes any of them, those on spline surfaces included, which [`read_solids`] refuses.
pub fn read_solids_with(ex: &Exchange, trims: &dyn Trims) -> Solids {
    read_solids_in(ex, Some(trims), readers(), MAX_FILE_FACES)
}

/// The threads a file's solids are read on: one where the calling thread's cancel token counts
/// its polls, which several threads would count in another order.
fn readers() -> usize {
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if solidcore_ops::cancel::current().is_some_and(|t| t.counts_polls()) {
            return 1;
        }
        std::thread::available_parallelism().map_or(1, |n| n.get().min(MOST_READERS))
    }
}

// Raw EDGE_CURVE endpoints are independent of the reader's units. Index
// them once, lazily, for all bodies in an exchange. Exact coincidence is
// still checked in each builder's own geometry context.
type EdgePartners = OnceLock<HashMap<u64, HashSet<u64>>>;

/// Every solid in the file's order, read on up to `threads` threads with at most `budget` faces
/// in all. A solid read on another thread is the one this thread would read: it depends on the
/// exchange, its units and `trims` alone.
fn read_solids_in(ex: &Exchange, trims: Option<&dyn Trims>, threads: usize, mut budget: usize) -> Solids {
    let edge_partners = EdgePartners::new();
    let mut solids: Vec<u64> = ex.entities.iter().filter(|(_, e)| SOLID_ITEMS.contains(&e.name())).map(|(id, _)| *id).collect();
    solids.sort_unstable();
    let mut index = Index::new(ex);
    // A surface model's closed shells read on their own sit where the model does.
    let mut items = Vec::with_capacity(solids.len());
    for solid in solids {
        for piece in self::items(ex, solid) {
            if piece != solid {
                if let Some(c) = index.context.get(&solid).copied() {
                    index.context.insert(piece, c);
                }
                if let Some(p) = index.product.get(&solid).cloned() {
                    index.product.insert(piece, p);
                }
            }
            items.push(piece);
        }
    }
    let mut out = Solids::default();
    let mut ahead = read_ahead(ex, &items, &index, trims, &edge_partners, threads, budget);
    let mut readers: HashMap<u64, (Reader<'_>, units::Context)> = HashMap::new();
    for (n, item) in items.into_iter().enumerate() {
        if n >= MAX_SOLIDS {
            out.failures.push(Failure { item, message: format!("more than {MAX_SOLIDS} solids in one file") });
            continue;
        }
        let ctx = index.context.get(&item).copied();
        let key = ctx.unwrap_or(0);
        let (reader, context) = readers.entry(key).or_insert_with(|| {
            let c = ctx.map(|c| units::context(ex, c)).unwrap_or_default();
            (Reader::new(ex, c.units), c)
        });
        let context = *context;
        let read = match ahead.remove(&item) {
            // (it had faces enough of its own: it is the same where what is left holds them)
            Some((read, faces)) if faces <= budget => {
                budget -= faces;
                read
            }
            _ => read_with(ex, reader, item, context, &mut budget, trims, &HashSet::new(), false, &edge_partners, None),
        };
        match read {
            Ok(mut s) => {
                s.product = index.product.get(&item).cloned();
                if s.name.is_empty()
                    && let Some(p) = &s.product
                {
                    s.name = p.clone();
                }
                out.solids.push(s);
            }
            Err(message) => out.failures.push(Failure { item, message }),
        }
    }
    out
}

/// [`solidcore_ops::vertex_meet::points_meet`] for two vertices joined into one, its margin over
/// their distance stopped at [`MAX_TOLERANCE`], as a vertex's over its gap is
/// ([`crate::assembly::vertex_cover`]).
fn joined_tolerance(a: [f64; 3], a_tol: f64, b: [f64; 3], b_tol: f64) -> Option<f64> {
    let apart = Vec3::from(a).dist(Vec3::from(b));
    solidcore_ops::vertex_meet::points_meet(a, a_tol, b, b_tol).map(|t| t.min(MAX_TOLERANCE.max(apart)))
}

/// The solids of `items` read on up to `threads` threads, each with the faces it took, the items
/// of most faces first so that a large one does not run alone at the end. Only the first items
/// whose faces `budget` holds together are read, each with its own faces as its budget, so no
/// more is made than the caller would make of them itself (shells the items share count each
/// time). An item is missing past those, where it took more faces than it lists, and where its read was
/// cancelled or panicked, and all are with one thread or one item: the caller reads those itself.
#[cfg(not(target_arch = "wasm32"))]
fn read_ahead(
    ex: &Exchange,
    items: &[u64],
    index: &Index,
    trims: Option<&dyn Trims>,
    edge_partners: &EdgePartners,
    threads: usize,
    budget: usize,
) -> HashMap<u64, (R<Solid>, usize)> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    if threads < 2 {
        return HashMap::new();
    }
    let faces = |item: u64| -> usize {
        let shells = item_shells(ex, item).map(|(shells, _)| shells).unwrap_or_default();
        shells.iter().filter_map(|&s| Some(shell_faces(ex, s).ok()?.0.len())).fold(0, usize::saturating_add)
    };
    let mut left = budget;
    let mut order: Vec<(usize, u64)> = Vec::new();
    for &item in items.iter().take(MAX_SOLIDS) {
        let faces = faces(item);
        let Some(rest) = left.checked_sub(faces) else { break };
        left = rest;
        order.push((faces, item));
    }
    let threads = threads.min(order.len());
    if threads < 2 {
        return HashMap::new();
    }
    order.sort_by(|a, b| b.cmp(a));
    // (a new thread starts with the defaults: each reads under the caller's token, fuel and
    // "Certify geometry", which the pcurves the kernel makes go by)
    let (token, fuel, certify) = (solidcore_ops::cancel::current(), solidcore_ops::fuel::current(), solidcore_ops::session::certifies());
    let next = AtomicUsize::new(0);
    let work = || {
        let mut made = Vec::new();
        let mut read = || {
            let mut readers: HashMap<u64, (Reader<'_>, units::Context)> = HashMap::new();
            while !solidcore_ops::cancel::is_cancelled() {
                let Some(&(faces, item)) = order.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
                let ctx = index.context.get(&item).copied();
                let (reader, context) = readers.entry(ctx.unwrap_or(0)).or_insert_with(|| {
                    let c = ctx.map(|c| units::context(ex, c)).unwrap_or_default();
                    (Reader::new(ex, c.units), c)
                });
                // (one more than it lists, so that only a count that fell short leaves none)
                let given = faces.saturating_add(1);
                let (context, mut left) = (*context, given);
                let solid = read_with(ex, reader, item, context, &mut left, trims, &HashSet::new(), false, edge_partners, None);
                // (a cancelled kernel call may have ended as another failure)
                if left > 0 && !solidcore_ops::cancel::is_cancelled() {
                    made.push((item, (solid, given.saturating_sub(left))));
                }
            }
        };
        // (the solids are beside each other already: their gap proofs do not share pieces of
        // tens of microseconds over the kept pool as well)
        solidcore::among_workers(|| {
            solidcore_ops::session::certifying(certify, || {
                solidcore_ops::fuel::within(fuel, || match &token {
                    Some(t) => solidcore_ops::cancel::within(t, read),
                    None => read(),
                });
            });
        });
        made
    };
    std::thread::scope(|scope| {
        let started: Vec<_> = (0..threads)
            .filter_map(|_| std::thread::Builder::new().name("step-solids".to_owned()).stack_size(READER_STACK).spawn_scoped(scope, work).ok())
            .collect();
        started.into_iter().filter_map(|h| h.join().ok()).flatten().collect()
    })
}

/// One thread reads every solid.
#[cfg(target_arch = "wasm32")]
fn read_ahead(_: &Exchange, _: &[u64], _: &Index, _: Option<&dyn Trims>, _: &EdgePartners, _: usize, _: usize) -> HashMap<u64, (R<Solid>, usize)> {
    HashMap::new()
}

/// Read one solid item in the given context.
pub fn read_solid(ex: &Exchange, item: u64, context: units::Context) -> R<Solid> {
    let mut reader = Reader::new(ex, context.units);
    let mut budget = MAX_FILE_FACES;
    read_with(ex, &mut reader, item, context, &mut budget, Some(&IntersectionTrims), &HashSet::new(), false, &EdgePartners::new(), None)
}

/// [`read_solid`], with `trims` making the pcurves of uses that have no closed form.
pub fn read_solid_with(ex: &Exchange, item: u64, context: units::Context, trims: &dyn Trims) -> R<Solid> {
    let mut reader = Reader::new(ex, context.units);
    let mut budget = MAX_FILE_FACES;
    read_with(ex, &mut reader, item, context, &mut budget, Some(trims), &HashSet::new(), false, &EdgePartners::new(), None)
}

/// [`read_solid_with`], a solid read again at its features' tolerance read together with the
/// read at the stated one, on the caller's `beside` ([`Beside`]): the same solid, in the time
/// of the longer read rather than of both.
pub fn read_solid_with_beside(ex: &Exchange, item: u64, context: units::Context, trims: &dyn Trims, beside: &dyn Beside) -> R<Solid> {
    let mut reader = Reader::new(ex, context.units);
    let mut budget = MAX_FILE_FACES;
    read_with(ex, &mut reader, item, context, &mut budget, Some(trims), &HashSet::new(), false, &EdgePartners::new(), Some(beside))
}

/// Work the caller of a read runs together with the read's own: this crate starts no threads
/// (solidcore AGENTS.md §4c), so a read that has a second one to make ([`read_solid_with_beside`])
/// hands it to its caller, which runs it on a thread it may start, under its own stop.
pub trait Beside: Sync {
    /// Runs `here` on the calling thread and `there` together with it, returning once both are
    /// done (where `there` cannot be run together, after `here`).
    fn join(&self, here: &mut dyn FnMut(), there: &mut (dyn FnMut() + Send));

    /// Runs `work` for each of `0..count`, together where it can, returning once all are done.
    fn each(&self, count: usize, work: &(dyn Fn(usize) + Sync)) {
        for i in 0..count {
            work(i);
        }
    }
}

/// [`read_solid_with`] with the faces `left_out` (file face entities: the ADVANCED_FACE or
/// FACE_SURFACE, or the ORIENTED_FACE a shell lists) left out of their shells: what is left of a
/// solid that cannot be read or made whole, its faces still sharing their edges. With any face
/// left out it is a surface model of open shells (`sheet`), none of them bounding a region.
pub fn read_solid_without(ex: &Exchange, item: u64, context: units::Context, trims: &dyn Trims, left_out: &HashSet<u64>) -> R<Solid> {
    let mut reader = Reader::new(ex, context.units);
    let mut budget = MAX_FILE_FACES;
    read_with(ex, &mut reader, item, context, &mut budget, Some(trims), left_out, false, &EdgePartners::new(), None)
}

/// [`read_solid_with`] as a surface model of open shells (`sheet`) with every face: what a solid
/// whose shell the file leaves open (an edge only one face uses) comes to, its faces sharing the
/// edges they do.
pub fn read_solid_as_sheets(ex: &Exchange, item: u64, context: units::Context, trims: &dyn Trims) -> R<Solid> {
    let mut reader = Reader::new(ex, context.units);
    let mut budget = MAX_FILE_FACES;
    read_with(ex, &mut reader, item, context, &mut budget, Some(trims), &HashSet::new(), true, &EdgePartners::new(), None)
}

/// The file face a refusal of the reader names first (its "face #id"), if it names one.
pub fn named_face(message: &str) -> Option<u64> {
    message.match_indices("face #").find_map(|(at, m)| {
        let rest = message.get(at + m.len()..)?;
        let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
        rest.get(..digits)?.parse().ok()
    })
}

/// The faces of solid `item` with more than `most` bounds, each with how many it has; nothing is
/// read but the lists of the faces and of their bounds.
pub fn faces_with_more_bounds(ex: &Exchange, item: u64, most: usize) -> Vec<(u64, usize)> {
    let bounds_of = |face: u64| {
        let e = ex.get(face)?;
        // An oriented face is the face it turns over.
        let (id, e) =
            if e.name() == "ORIENTED_FACE" { e.params().get(2).and_then(Param::as_ref_id).and_then(|f| Some((f, ex.get(f)?)))? } else { (face, e) };
        Some((id, e.params().get(1).and_then(Param::as_list)?.len()))
    };
    let Ok((shells, _)) = item_shells(ex, item) else { return Vec::new() };
    let faces = shells.into_iter().filter_map(|s| shell_faces(ex, s).ok()).flat_map(|(faces, _)| faces);
    faces.filter_map(bounds_of).filter(|(_, bounds)| *bounds > most).collect()
}

/// The base tolerance of a context.
pub fn tolerance(context: &units::Context) -> f64 {
    context.uncertainty.unwrap_or(DEFAULT_TOLERANCE).clamp(MIN_TOLERANCE, MAX_FIT_TOLERANCE)
}

/// A solid's tolerance over its shortest edge between two vertices, at most: SMLib takes an edge
/// shorter than half its tolerance for no edge at all, and two edges closer than it for one.
///
/// Those rules ask only for a factor below 1; a quarter is measured, not derived. In a file of
/// 96 solids, two with a shortest edge of 3.4 um fail the full check at a half (SmFace Test #34,
/// partially coincident edges, twice each) and at 0.9, and are valid at a quarter.
const FEATURE_MARGIN: f64 = 0.25;

/// The tolerance a solid read at `stated` should have been read at instead, when it has
/// features the stated one cannot tell apart: [`FEATURE_MARGIN`] of its smallest feature
/// ([`smallest_feature`]). `None` when `stated` already resolves every one.
///
/// A file's uncertainty is one number for everything in it, and exporters write a round one
/// (Fusion: 0.01 mm) beside geometry far finer (edges of 0.2 to 10 um in the same file). Taken
/// as the solid's tolerance, such edges read as zero-length edges, coincident edges and loops
/// that turn the wrong way, and the kernel refuses every operation on the solid.
///
/// An edge needs twice the stated tolerance, not once: each of its two vertices carries it,
/// and on a shorter edge their tolerance balls overlap. A union that merges one of them with a
/// vertex of the other operand then reaches the other one and refuses (#3212: a 0.01 mm round,
/// edges of 0.0141 mm, in a file stating 0.01 mm). A strip between two circles is held to the
/// same rule by its width at its widest ([`narrowest_strip`]): under twice the stated tolerance
/// there, each of its two sides lies within the other's tolerance tube from end to end.
fn feature_tolerance(brep: &Brep, stated: f64) -> Option<f64> {
    let (smallest, _) = smallest_feature(brep);
    resolving_tolerance(smallest, stated)
}

/// The tolerance that resolves a feature `smallest` mm across, when `stated` does not.
fn resolving_tolerance(smallest: f64, stated: f64) -> Option<f64> {
    // An edge of twice the stated tolerance or longer keeps its vertices' balls apart, and a strip
    // that wide at its widest keeps its sides' tubes apart there; the slack keeps a feature of
    // exactly twice it there when its size rounds just below.
    if smallest >= 2.0 * stated * (1.0 - 1e-9) {
        return None;
    }
    let fine = (FEATURE_MARGIN * smallest).max(MIN_TOLERANCE);
    (fine < stated).then_some(fine)
}

/// What a refusal of a face whose loop has no area in its own parameters says
/// (`solidcore_ops::record_check::Problem::Empty`).
const NO_AREA: &str = "loop encloses no (u, v) area";

/// What is wrong with the face `refusal` names, for the note, where a finer read than at `tried` mm
/// may put it right: a loop with no area in the face's own parameters, or a trim that misses its
/// edge by no more than `tried`. An edge whose ends lie that near each other is a point to that
/// read, and its trim may miss one of them (a rim of 5 degrees, 0.87 mm, in a file that states 8 mm,
/// #14207). An edge farther off its surface is so at any tolerance.
fn unresolved(refusal: &str, tried: f64) -> Option<&'static str> {
    if refusal.contains(NO_AREA) {
        return Some("encloses no area");
    }
    let (_, gap) = refusal.split_once("an edge lies ")?;
    let gap: f64 = gap.split_once(" mm off the face's surface")?.0.parse().ok()?;
    (gap <= tried).then_some("has an edge off its surface")
}

/// The most finer reads of a solid refused for a face the stated tolerance does not resolve
/// ([`unresolved`]), each at the tolerance of the face the refusal before names; a refusal names
/// one face, so a smaller one shows only then.
const MAX_FINER_FACE_READS: usize = 4;

/// The shortest distance between the two vertices of an edge of the file's face `face`, in mm;
/// `None` when no edge has two vertices apart.
fn shortest_face_edge(ex: &Exchange, reader: &Reader<'_>, face: u64) -> Option<f64> {
    let point = |vertex: &Param| {
        let vertex = ex.get(vertex.as_ref_id()?)?;
        reader.point(vertex.params().get(1)?.as_ref_id()?).ok()
    };
    face_edge_loops(ex, ex.get(face)?)
        .into_iter()
        .flatten()
        .filter_map(|edge| {
            let edge = ex.get(edge).filter(|e| e.name() == "EDGE_CURVE")?;
            let d = v3(point(edge.params().get(1)?)?).dist(v3(point(edge.params().get(2)?)?));
            (d > 0.0).then_some(d)
        })
        .min_by(f64::total_cmp)
}

/// A solid's smallest feature, and what it is for its notes: its shortest edge
/// ([`shortest_edge`]) or its narrowest strip ([`narrowest_strip`], [`narrowest_ruled_strip`]),
/// whichever is smaller.
fn smallest_feature(brep: &Brep) -> (f64, &'static str) {
    let (shortest, narrowest) = (shortest_edge(brep), narrowest_strip(brep).min(narrowest_ruled_strip(brep)));
    if narrowest < shortest { (narrowest, "faces as narrow as") } else { (shortest, "edges as short as") }
}

/// Whether a solid read at a finer tolerance than its file states still tells its smallest
/// feature apart: no edge's own tolerance may reach that feature's size. An edge that lies off its
/// faces' surfaces carries its gap as its tolerance, whatever the solid was read at; a gap as
/// large as the smallest feature makes the finer read no finer where it matters, and its tolerances
/// mixed four orders of magnitude apart (1.6e-6 mm beside 2.6e-4 mm on one face of an Inventor
/// plate) leave the next boolean on that face with coincident edges (issue #18848).
fn fine_read_holds(fine: &Brep, smallest: f64) -> bool {
    fine.edges.iter().all(|e| e.tolerance < smallest)
}

/// Whether a solid read as its file states takes in every edge's gap: no edge there is held
/// wider than the stated tolerance. Only then does going back to the stated read make its
/// tolerances one again; an edge whose gap is wider than the stated tolerance keeps that gap in
/// both reads, and the stated read only loses the edges shorter than it (issue #6591: gaps up to
/// 1.473e-2 mm in a file stating 0.01 mm, beside an edge of 2.671e-3 mm that the stated read
/// leaves with a loop SMLib's check calls wrongly oriented).
fn stated_read_takes_in_every_gap(stated_read: &Brep, stated: f64) -> bool {
    stated_read.edges.iter().all(|e| e.tolerance <= stated)
}

/// The shortest distance between the two vertices of an edge, infinite when there is none.
fn shortest_edge(brep: &Brep) -> f64 {
    let mut shortest = f64::INFINITY;
    for e in &brep.edges {
        let [a, b] = e.vertices;
        if a == b {
            continue;
        }
        let (Some(p), Some(q)) = (brep.vertices.get(a as usize), brep.vertices.get(b as usize)) else { continue };
        let d = v3(p.point).dist(v3(q.point));
        if d > 0.0 && d < shortest {
            shortest = d;
        }
    }
    shortest
}

/// The narrowest strip any face has between two circle edges, measured at its widest: the
/// smallest bound below over every pair of uses in a row of one loop, each on a circle, that leave
/// the vertex between them within 90 degrees of each other, so that the loop turns back there and
/// the two arcs run side by side (#25974: a plane face of a Fusion part between two coplanar
/// circles of radius 17.65 mm whose centres are 1.07 um apart). Infinite when no loop has such a
/// pair: two circles whose arcs lie in different loops (an annulus) or are joined by other edges
/// are not measured. Two circles are nowhere further apart than
/// `|c1 - c2| + |r1 - r2| + r * |n1 - n2|` (centres, radii, unit normals, `r` the larger radius,
/// `n2` turned to the side of `n1`): a point of one circle at angle t lies that far at most from
/// the other's point at t, its frame turned by the least rotation taking `n1` to `n2`, which
/// moves no unit vector further than `|n1 - n2|`. For coplanar circles the bound is their exact
/// distance, reached on the line through both centres. One circle written twice is no strip.
fn narrowest_strip(brep: &Brep) -> f64 {
    let circle = |u: &brep::OrientedEdge| match brep.edges.get(u.edge as usize) {
        Some(e @ brep::Edge { curve: BCurve::Circle { frame, radius }, .. }) if e.vertices[0] != e.vertices[1] => Some((e, frame, *radius)),
        _ => None,
    };
    let mut narrowest = f64::INFINITY;
    for f in &brep.faces {
        for l in &f.loops {
            let brep::Loop::Edges { edges: uses } = l else { continue };
            // Each use with the one after it, the last with the first.
            for (a, b) in uses.iter().zip(uses.iter().cycle().skip(1)) {
                let (Some((ea, fa, ra)), Some((eb, fb, rb))) = (circle(a), circle(b)) else { continue };
                // The vertex between them: where `a` ends and `b` starts.
                let at = if b.forward { eb.vertices[0] } else { eb.vertices[1] };
                let Some(v) = brep.vertices.get(at as usize) else { continue };
                if at != (if a.forward { ea.vertices[1] } else { ea.vertices[0] }) {
                    continue;
                }
                // The way an arc leaves that vertex: a circle's parameter runs counter-clockwise
                // about its normal, and an edge starts at its interval's min.
                let leaving = |e: &brep::Edge, frame: &Frame| {
                    let tangent = cross(cross(frame.x_axis, frame.y_axis), sub(v.point, frame.origin));
                    if e.vertices[0] == at { tangent } else { scale(tangent, -1.0) }
                };
                if dot(leaving(ea, fa), leaving(eb, fb)) <= 0.0 {
                    continue;
                }
                let (na, nb) = (cross(fa.x_axis, fa.y_axis), cross(fb.x_axis, fb.y_axis));
                let turn = norm(sub(na, nb)).min(norm(sub(na, scale(nb, -1.0))));
                let apart = norm(sub(fa.origin, fb.origin)) + (ra - rb).abs() + ra.max(rb) * turn;
                if apart > 0.0 && apart < narrowest {
                    narrowest = apart;
                }
            }
        }
    }
    narrowest
}

/// The narrowest strip any face has between two straight edges, measured at its widest: the
/// distance of one line from the other where they run side by side, over every two line edges with
/// one edge between them in a loop (a narrow round's two long sides and its end). The ends of such
/// a strip may be cut on a slant and be far longer than it is wide, so its edges do not tell its
/// width (issue #40245: a round 0.0105 mm wide whose shortest edge is 0.0844 mm). The two sides run
/// side by side over more than their distance, and the edge between them runs from one to the
/// other across the strip: its middle lies no further from either line than they lie apart, and
/// between its own ends along them, which the rim of a nearly whole cylinder or disc, its two
/// rulings or radii as near each other, does not. Infinite when
/// no loop has such a pair; one no wider than [`MIN_TOLERANCE`], which no read tells apart, is none.
fn narrowest_ruled_strip(brep: &Brep) -> f64 {
    // A line edge's ends.
    let line = |u: &brep::OrientedEdge| -> Option<(Vec3, Vec3)> {
        let e = brep.edges.get(u.edge as usize).filter(|e| matches!(e.curve, BCurve::Line { .. }))?;
        let [a, b] = e.vertices.map(|v| brep.vertices.get(v as usize).map(|v| v3(v.point)));
        Some((a?, b?))
    };
    let mut narrowest = f64::INFINITY;
    for f in &brep.faces {
        for l in &f.loops {
            let brep::Loop::Edges { edges: uses } = l else { continue };
            for ((a, end), b) in uses.iter().zip(uses.iter().cycle().skip(1)).zip(uses.iter().cycle().skip(2)) {
                // (a seam is one edge, used twice)
                if a.edge == b.edge {
                    continue;
                }
                let (Some((p, q)), Some((from, to))) = (line(a), line(b)) else { continue };
                let (Some(along), Some(own)) = ((to - from).normalized(), (q - p).normalized()) else { continue };
                // The stretch of `a` beside `b`, by their places along `b`.
                let (s, t) = ((p - from).dot(along), (q - from).dot(along));
                let (lo, hi) = (s.min(t).max(0.0), s.max(t).min((to - from).len()));
                if !(hi > lo) {
                    continue;
                }
                let off = |x: Vec3, on: Vec3, along: Vec3| (x - on).cross(along).len();
                let at = |x: f64| p + (q - p) * ((x - s) / (t - s));
                let apart = off(at(lo), from, along).max(off(at(hi), from, along));
                if !(apart > MIN_TOLERANCE && apart < narrowest && hi - lo > apart) {
                    continue;
                }
                let Some(end) = brep.edges.get(end.edge as usize) else { continue };
                // Square across the strip, its end is as long as the strip is wide: a short edge.
                let [Some(v), Some(z)] = end.vertices.map(|v| brep.vertices.get(v as usize)) else { continue };
                if !(apart < v3(v.point).dist(v3(z.point)) * (1.0 - 1e-9)) {
                    continue;
                }
                let middle =
                    CurveEval::new(end.nurbs.as_deref().unwrap_or(&end.curve)).ok().and_then(|c| c.point(0.5 * (end.interval[0] + end.interval[1])));
                let Some(m) = middle else { continue };
                let [v, m_at, z] = [v3(v.point), m, v3(z.point)].map(|x| (x - from).dot(along));
                let between = m_at >= v.min(z) - apart && m_at <= v.max(z) + apart;
                if between && off(m, from, along).max(off(m, p, own)) <= apart * (1.0 + 1e-6) {
                    narrowest = apart;
                }
            }
        }
    }
    narrowest
}

/// Whether `brep` already has an edge whose true 3D curve lies off one of its adjacent faces'
/// surfaces by at least `shortest` (independent of pcurve fitting tolerance), returning
/// `(widest_edge_tolerance, intrinsic_gap)` when proven.
fn unfixable_edge_gap(brep: &Brep, shortest: f64) -> Option<(f64, f64)> {
    const SAMPLES: usize = 8;
    let (widest_idx, widest) =
        brep.edges.iter().enumerate().map(|(i, e)| (i, e.tolerance)).fold((0usize, 0.0f64), |best, cur| if cur.1 > best.1 { cur } else { best });
    if !(widest >= shortest) {
        return None;
    }
    let edge = brep.edges.get(widest_idx)?;
    let curve = edge.nurbs.as_deref().unwrap_or(&edge.curve);
    let ce = CurveEval::new(curve).ok()?;
    let [t0, t1] = edge.interval;
    let mut max_gap = 0.0f64;
    for u in &edge.uses {
        let Some(face) = brep.faces.get(u.face as usize) else { continue };
        let Ok(se) = SurfaceEval::new(face.parameters()) else { continue };
        for k in 0..=SAMPLES {
            let t = if k == SAMPLES { t1 } else { t0 + (t1 - t0) * (k as f64 / SAMPLES as f64) };
            let Some(p) = ce.point(t) else { continue };
            let Some(q) = se.project(p, None, f64::INFINITY) else { continue };
            let Some(s) = se.point(q) else { continue };
            max_gap = max_gap.max(s.dist(p));
            if max_gap >= shortest {
                return Some((widest, max_gap));
            }
        }
    }
    None
}

fn read_with<'a>(
    ex: &'a Exchange,
    reader: &mut Reader<'a>,
    item: u64,
    context: units::Context,
    budget: &mut usize,
    trims: Option<&dyn Trims>,
    left_out: &HashSet<u64>,
    sheets: bool,
    edge_partners: &EdgePartners,
    beside: Option<&dyn Beside>,
) -> R<Solid> {
    let stated = tolerance(&context);
    let before = *budget;
    let (first, ahead) = first_and_fine_ahead(ex, reader, item, stated, budget, trims, left_out, sheets, edge_partners, beside);
    let first = match first {
        Ok(solid) => solid,
        Err(why) => {
            // The stated read makes no record to measure the part's features on, so the face it
            // refuses is measured in the file.
            let after = *budget;
            let mut refusal = why.clone();
            let mut tried = stated;
            for _ in 0..MAX_FINER_FACE_READS {
                if solidcore_ops::cancel::is_cancelled() {
                    break;
                }
                let Some(fault) = unresolved(&refusal, tried) else { break };
                let Some(size) = named_face(&refusal).and_then(|face| shortest_face_edge(ex, reader, face)) else { break };
                let Some(fine) = resolving_tolerance(size, stated).filter(|fine| *fine < tried) else { break };
                *budget = before;
                match read_at(ex, reader, item, fine, stated, budget, trims, left_out, sheets, edge_partners) {
                    Ok(mut solid) => {
                        let mut read = fine;
                        // Its other features set the tolerance as they do after any read.
                        if let Some(finer) = feature_tolerance(&solid.brep, fine) {
                            let (smallest, _) = smallest_feature(&solid.brep);
                            let spent = *budget;
                            *budget = before;
                            match read_at(ex, reader, item, finer, stated, budget, trims, left_out, sheets, edge_partners) {
                                Ok(again) if fine_read_holds(&again.brep, smallest) => (solid, read) = (again, finer),
                                Err(why) if solidcore_ops::cancel::is_cancelled() => return Err(why),
                                _ => *budget = spent,
                            }
                        }
                        solid.notes.push(format!(
                            "the file states a tolerance of {stated} mm, but at it a face with edges as short as {size:.3e} mm {fault}: read at {read:.3e} mm"
                        ));
                        return Ok(solid);
                    }
                    Err(next) => refusal = next,
                }
                tried = fine;
            }
            *budget = after;
            if solidcore_ops::cancel::is_cancelled() {
                return Err("STEP import cancelled".into());
            }
            return Err(why);
        }
    };
    let Some(fine) = feature_tolerance(&first.brep, stated) else { return Ok(first) };
    let (smallest, what) = smallest_feature(&first.brep);
    // If an edge's true 3D curve already lies off one of its adjacent faces' surfaces by at least
    // `smallest` (measured directly via 3D surface projection, independent of pcurve fitting
    // error), no finer pcurve tolerance can reduce its gap below `smallest`, so `fine_read_holds`
    // is guaranteed to fail. That decides for the stated read only where it takes in every gap.
    if stated_read_takes_in_every_gap(&first.brep, stated)
        && let Some((widest, intrinsic_gap)) = unfixable_edge_gap(&first.brep, smallest)
    {
        let mut solid = first;
        solid.notes.push(format!(
            "the file states a tolerance of {stated} mm, but the part has {what} {smallest:.3e} mm; skipping the finer read at {fine:.3e} mm because an edge lies {intrinsic_gap:.3e} mm off its face (stated-read edge tolerance {widest:.3e} mm, at least its smallest feature), so it is read as stated"
        ));
        return Ok(solid);
    }
    // Read again at the tolerance its own features set; the faces count against the budget once.
    let after = *budget;
    *budget = before;
    // The read worked out ahead is this very read where it was made at this tolerance and came
    // out whole; else it is made here.
    let second = match ahead {
        Some((at, Ok(solid), left)) if at.to_bits() == fine.to_bits() => {
            *budget = left;
            Ok(solid)
        }
        _ => read_at_joined(ex, reader, item, fine, stated, budget, trims, left_out, sheets, edge_partners, None, beside),
    };
    match second {
        // Its edges' own gaps undo the finer read: as the file states it, with a note why.
        Ok(solid) if !fine_read_holds(&solid.brep, smallest) && stated_read_takes_in_every_gap(&first.brep, stated) => {
            *budget = after;
            let widest = solid.brep.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
            let mut solid = first;
            solid.notes.push(format!(
                "the file states a tolerance of {stated} mm, but the part has {what} {smallest:.3e} mm; read at {fine:.3e} mm, edges off their faces keep gaps up to {widest:.3e} mm, at least its smallest feature, so it is read as stated"
            ));
            Ok(solid)
        }
        Ok(mut solid) => {
            solid.notes.push(format!("the file states a tolerance of {stated} mm, but the part has {what} {smallest:.3e} mm: read at {fine:.3e} mm"));
            Ok(solid)
        }
        Err(why) if solidcore_ops::cancel::is_cancelled() => Err(why),
        // What cannot be read finer stays as the file states it, and says why.
        Err(why) => {
            *budget = after;
            let mut solid = first;
            solid.notes.push(format!(
                "the file states a tolerance of {stated} mm, but the part has {what} {smallest:.3e} mm: reading it at {fine:.3e} mm failed ({why}), so it is read as stated"
            ));
            Ok(solid)
        }
    }
}

/// The read at the stated tolerance (`read_at`), and together with it, on the caller's
/// [`Beside`], the read at the finer tolerance the solid's shortest edge sets
/// (`feature_tolerance`), started as soon as the stated read has joined its vertices and so
/// knows that edge: `(tolerance, read, budget left)`, from `budget` as it was before the stated
/// read. [`read_with`] takes it only where the finer tolerance it then works out from the stated
/// read is that very one (a strip narrower than the shortest edge, or anything the read after
/// the joins changes, sets another) and the read came out whole; else it reads again as before.
/// A read is a function of its inputs (a reader's memo of curves and surfaces and the file's edge
/// partners hold what any reader reads), so the one taken is the one it would have made. `None`
/// where there is no such read: none needed, or no `beside`.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn first_and_fine_ahead<'a>(
    ex: &'a Exchange,
    reader: &mut Reader<'a>,
    item: u64,
    stated: f64,
    budget: &mut usize,
    trims: Option<&dyn Trims>,
    left_out: &HashSet<u64>,
    sheets: bool,
    edge_partners: &EdgePartners,
    beside: Option<&dyn Beside>,
) -> (R<Solid>, Option<(f64, R<Solid>, usize)>) {
    let (Some(beside), Some(shared)) = (beside, trims) else {
        return (read_at(ex, reader, item, stated, stated, budget, trims, left_out, sheets, edge_partners), None);
    };
    let before = *budget;
    let units = reader.units();
    let token = solidcore_ops::cancel::current();
    let (tx, rx) = std::sync::mpsc::channel::<f64>();
    let (mut tx, mut rx) = (Some(tx), Some(rx));
    let (mut first, mut ahead) = (None, None);
    let mut here = || {
        // (the sender goes with the stated read: a read that fails before its joins sends
        // nothing, and the read beside it then stops waiting)
        let sender = tx.take();
        let joined = |shortest: f64| {
            if let Some(sender) = &sender {
                let _ = sender.send(shortest);
            }
        };
        first = Some(read_at_joined(ex, reader, item, stated, stated, budget, trims, left_out, sheets, edge_partners, Some(&joined), Some(beside)));
    };
    let mut there = || {
        let Some(shortest) = rx.take().and_then(|rx| rx.recv().ok()) else { return };
        let Some(fine) = fine_for(shortest, stated) else { return };
        let read = || {
            let mut reader = Reader::new(ex, units);
            let mut left = before;
            let partners = EdgePartners::new();
            let read = read_at_joined(ex, &mut reader, item, fine, stated, &mut left, Some(shared), left_out, sheets, &partners, None, Some(beside));
            (fine, read, left)
        };
        ahead = Some(match &token {
            Some(token) => solidcore_ops::cancel::within(token, read),
            None => read(),
        });
    };
    beside.join(&mut here, &mut there);
    (first.unwrap_or_else(|| Err("the stated read did not run".into())), ahead)
}

/// [`feature_tolerance`] for a solid whose smallest feature is its shortest edge, `shortest`.
fn fine_for(shortest: f64, stated: f64) -> Option<f64> {
    if shortest >= 2.0 * stated * (1.0 - 1e-9) {
        return None;
    }
    let fine = (FEATURE_MARGIN * shortest).max(MIN_TOLERANCE);
    (fine < stated).then_some(fine)
}

/// The notes with the faces left out for one reason named together: a part with many narrow
/// faces says so once, not once for each, so the import's other warnings stay in sight.
fn one_note_per_reason(notes: Vec<String>) -> Vec<String> {
    /// Faces named by their number; the rest are counted.
    const NAMED: usize = 10;
    let mut out: Vec<(Option<String>, Vec<String>)> = Vec::new();
    for note in notes {
        let face = note.strip_prefix("face #").and_then(|rest| rest.split_once(" not imported: ")).map(|(id, why)| (id.to_owned(), why.to_owned()));
        let Some((id, why)) = face else {
            out.push((None, vec![note]));
            continue;
        };
        match out.iter_mut().find(|(reason, _)| reason.as_deref() == Some(why.as_str())) {
            Some((_, ids)) => ids.push(id),
            None => out.push((Some(why), vec![id])),
        }
    }
    out.into_iter()
        .map(|(why, ids)| match why {
            None => ids.concat(),
            Some(why) if ids.len() == 1 => format!("face #{} not imported: {why}", ids.concat()),
            Some(why) => {
                let named = ids.iter().take(NAMED).map(|id| format!("#{id}")).collect::<Vec<_>>().join(", ");
                let more = if ids.len() > NAMED { format!(" and {} more", ids.len() - NAMED) } else { String::new() };
                format!("{} faces not imported: {why} (faces {named}{more})", ids.len())
            }
        })
        .collect()
}

fn read_at<'a>(
    ex: &'a Exchange,
    reader: &mut Reader<'a>,
    item: u64,
    tol: f64,
    stated: f64,
    budget: &mut usize,
    trims: Option<&dyn Trims>,
    left_out: &HashSet<u64>,
    sheets: bool,
    edge_partners: &EdgePartners,
) -> R<Solid> {
    read_at_joined(ex, reader, item, tol, stated, budget, trims, left_out, sheets, edge_partners, None, None)
}

/// [`read_at`], telling `joined` the solid's shortest edge (as [`shortest_edge`] measures it)
/// once its vertices are joined.
#[allow(clippy::too_many_arguments)]
fn read_at_joined<'a>(
    ex: &'a Exchange,
    reader: &mut Reader<'a>,
    item: u64,
    tol: f64,
    stated: f64,
    budget: &mut usize,
    trims: Option<&dyn Trims>,
    left_out: &HashSet<u64>,
    sheets: bool,
    edge_partners: &EdgePartners,
    joined: Option<&dyn Fn(f64)>,
    beside: Option<&dyn Beside>,
) -> R<Solid> {
    let e = entity(ex, item)?;
    let name = e.params().first().and_then(Param::as_str).unwrap_or("").to_string();
    let mut b = Builder::new(ex, reader, tol, budget, trims, edge_partners);
    b.asm.stated = stated.max(tol);
    b.asm.beside = beside;
    // The file's faces, edges, vertices and their geometry read into the builder.
    let (ids, kind, links) = item_shell_links(ex, item, Some(left_out))?;
    b.chords = std::sync::Arc::new(b.item_chord_arcs(&ids));
    let mut skipped = false;
    let mut shells = Vec::new();
    let mut expected = Vec::new();
    for &s in &ids {
        let (faces, any) = b.shell(s, left_out)?;
        skipped |= any;
        shells.push(faces);
        if let Ok((listed, _)) = shell_faces(ex, s) {
            expected.extend(listed.into_iter().map(|f| (f, face_entity(ex, f, 0))));
        }
    }
    let mut listed = HashMap::new();
    if !links.is_empty() {
        // A zero-length line the reader left out cannot hold two shells together.
        let groups = shell_groups(shells.len(), links.into_iter().filter(|(e, _, _)| b.edge_ids.contains_key(e)))?;
        let mut joined_shells = Vec::new();
        for (i, (group, faces)) in groups.into_iter().zip(shells).enumerate() {
            if group == joined_shells.len() {
                joined_shells.push(Vec::new());
            }
            for &(f, _) in &faces {
                let origin = b.asm.faces.get(f as usize).ok_or("face reference")?.origin;
                listed.insert(origin, index(i)?);
            }
            joined_shells.get_mut(group).ok_or("shell reference")?.extend(faces);
        }
        shells = joined_shells;
    }
    if skipped && ids.len() > 1 && ids.iter().all(|&s| is_open_shell(ex, s)) {
        // Recovery can omit the only face of a listed open shell.
        shells.retain(|faces| !faces.is_empty());
    }
    // Check provenance after all cleanup, including faces deliberately left out by a
    // recovery read. A successful build must never hide a missing source face.
    let solid = b
        .finish(item, name, shells, if skipped || sheets { Kind::Open { voids: kind == Kind::Voids, outer: true } } else { kind }, joined)
        .and_then(|mut solid| {
            // not doubled facets kept as open surfaces ([`Assembly::finish_exterior_facets`]):
            // each is a shell of its own there, and none encloses the others
            if kind == Kind::Voids && !skipped && !sheets && !solid.sheet {
                leave_outside_voids(&mut solid)?;
            }
            // Components can interleave in the file. Keep the original numbering even
            // after assembly has reordered or dropped faces.
            if !listed.is_empty() {
                let order = solid.face_origin.iter().map(|f| listed.get(f).copied().ok_or("face reference")).collect::<Result<Vec<_>, _>>()?;
                if !order.is_sorted() || !solid.shell_as_listed.is_empty() {
                    solid.shell_as_listed = order;
                }
            }
            let imported: HashSet<u64> = solid.face_origin.iter().copied().collect();
            for (listed, resolved) in expected {
                let (source, reason) = match resolved {
                    Ok(source) if imported.contains(&source) => continue,
                    Ok(source) => {
                        let reason = if left_out.contains(&listed) || left_out.contains(&source) {
                            "excluded while recovering the remaining faces"
                        } else {
                            "not retained by shell assembly"
                        };
                        (source, reason.to_string())
                    }
                    Err(error) => (listed, format!("could not resolve listed face: {error}")),
                };
                let prefix = format!("face #{source} not imported:");
                if !solid.notes.iter().any(|note| note.starts_with(&prefix)) {
                    solid.notes.push(format!("{prefix} {reason}"));
                }
            }
            solid.notes = one_note_per_reason(std::mem::take(&mut solid.notes));
            Ok(solid)
        });
    if solidcore_ops::cancel::is_cancelled() {
        return Err("STEP import cancelled".into());
    }
    solid
}

/// A proved exterior void bounds no cavity. Keep the remaining regions and renumber their
/// topology together with its provenance. Inconclusive containment leaves the record alone.
fn leave_outside_voids(solid: &mut Solid) -> R<()> {
    let outside: HashSet<usize> = crate::kernel::outside_voids(&solid.brep).into_iter().collect();
    if outside.is_empty() {
        return Ok(());
    }
    let mut kept = solid.brep.clone();
    for region in &mut kept.regions {
        region.shells.retain(|s| !outside.contains(&(*s as usize)));
    }
    // The infinite region is always retained. Only the discarded cavities become empty.
    let mut region = 0;
    kept.regions.retain(|r| {
        let keep = region == 0 || !r.shells.is_empty();
        region += 1;
        keep
    });
    let part = kept.canonical().map_err(|e| e.to_string())?;
    let retained: HashSet<u32> = part.faces.iter().copied().collect();
    for (face, origin) in solid.face_origin.iter().enumerate() {
        if !retained.contains(&index(face)?) {
            solid.notes.push(format!("face #{origin} not imported: its void shell lies wholly outside the outer shell and bounds no cavity"));
        }
    }
    solid.face_origin = part.faces.iter().map(|&f| solid.face_origin.get(f as usize).copied().ok_or("face reference")).collect::<Result<_, _>>()?;
    if !solid.edge_origin.is_empty() {
        solid.edge_origin =
            part.edges.iter().map(|&e| solid.edge_origin.get(e as usize).copied().ok_or("edge reference")).collect::<Result<_, _>>()?;
    }
    solid.turned = part.faces.iter().enumerate().filter(|(_, f)| solid.turned.contains(f)).map(|(f, _)| index(f)).collect::<R<_>>()?;
    solid.brep = part.brep;
    solid.enclosing_shell_first &= solid.brep.shells.len() > 1;
    Ok(())
}

/// A face of a solid read on its own ([`read_faces_with`]).
#[derive(Clone, Debug)]
pub struct FaceRead {
    /// The face's entity in the file (the ADVANCED_FACE or FACE_SURFACE, or the ORIENTED_FACE
    /// the shell lists when it could not be read).
    pub face: u64,
    /// The face as a one-face surface body, facing as its shell uses it; else why it could not
    /// be read (naming the face).
    pub record: R<Brep>,
    /// The face's edges whose splines were carried on to their vertices, each its EDGE_CURVE and
    /// the gap closed (mm), for [`carried_note`].
    pub carried: Vec<(u64, f64)>,
    /// The face's edges the file writes as an arc's chord, read as the arc, each its EDGE_CURVE,
    /// for [`chords_note`].
    pub chords: Vec<u64>,
    /// How many more times the solid's shells list the face (a shell listed again lists its
    /// faces again): it is read once.
    pub again: usize,
}

/// Each face of a solid item read on its own, as a one-face surface body: what can still be
/// shown of a solid that cannot be read whole, or whose body the kernel refuses. A face is read
/// as [`read_solid_with`] reads it, with its own edges and vertices (so its tolerances cover its
/// own gaps only) but the curves its item has for them ([`Builder::item_chord_arcs`]); a face that
/// cannot be read on its own says why and the others are still read. A face the shells list more
/// than once is read once, at its first use ([`FaceRead::again`]), so the work follows the faces the
/// file has, not how often they are listed.
pub fn read_faces_with(ex: &Exchange, item: u64, context: units::Context, trims: &dyn Trims) -> R<Vec<FaceRead>> {
    let (shells, _) = item_shells(ex, item)?;
    let mut reader = Reader::new(ex, context.units);
    let mut budget = MAX_FILE_FACES;
    let mut out = Vec::new();
    let edge_partners = EdgePartners::new();
    let arcs = Builder::new(ex, &mut reader, tolerance(&context), &mut budget, Some(trims), &edge_partners).item_chord_arcs(&shells);
    let arcs = std::sync::Arc::new(arcs);
    let mut read_at: HashMap<u64, usize> = HashMap::new();
    let mut listed = 0usize;
    for s in shells {
        if solidcore_ops::cancel::is_cancelled() {
            return Err("STEP import cancelled".into());
        }
        let (faces, flip) = shell_faces(ex, s)?;
        listed = listed.saturating_add(faces.len());
        if listed > MAX_FILE_FACES {
            return Err(format!("shells that list more than {MAX_FILE_FACES} faces"));
        }
        for f in faces {
            let entity = face_entity(ex, f, 0).unwrap_or(f);
            if let Some(first) = read_at.get(&entity).and_then(|&at| out.get_mut(at)) {
                let first: &mut FaceRead = first;
                first.again += 1;
                continue;
            }
            if out.len() >= MAX_FACES {
                return Err(format!("more than {MAX_FACES} faces"));
            }
            read_at.insert(entity, out.len());
            let mut b = Builder::new(ex, &mut reader, tolerance(&context), &mut budget, Some(trims), &edge_partners);
            b.chords = std::sync::Arc::clone(&arcs);
            let made = b.face(f, 0);
            let (carried, chords) = (b.asm.carried.clone(), b.asm.chords_rounded.clone());
            let read = made.and_then(|(face, forward)| b.finish_alone(item, (face, forward != flip)));
            let named = |m: String| if m.starts_with(&format!("face #{f}")) { m } else { format!("face #{f}: {m}") };
            out.push(match read {
                Ok(s) => FaceRead { face: s.face_origin.first().copied().unwrap_or(f), record: Ok(s.brep), carried, chords, again: 0 },
                Err(m) => FaceRead { face: f, record: Err(named(m)), carried: Vec::new(), chords: Vec::new(), again: 0 },
            });
        }
    }
    Ok(out)
}

/// A surface model's shells the file calls closed and the others, in its order.
fn model_shells(ex: &Exchange, shells: &[u64]) -> (Vec<u64>, Vec<u64>) {
    shells.iter().partition(|s| ex.get(**s).is_some_and(|e| matches!(e.name(), "CLOSED_SHELL" | "ORIENTED_CLOSED_SHELL")))
}

/// The items a solid item is read as, each one body: the item itself, but for a surface model
/// with both closed and open shells (a part with a sheet beside a solid) each closed shell is a
/// solid body of its own and each open shell a surface body of its own, so each sheet keeps its
/// own body count. A model of open shells only keeps the model as its one body, and so does a model of
/// closed shells only.
pub fn items(ex: &Exchange, item: u64) -> Vec<u64> {
    let shells = match ex.get(item) {
        Some(e) if e.name() == "SHELL_BASED_SURFACE_MODEL" => {
            e.params().get(1).and_then(Param::as_list).unwrap_or(&[]).iter().filter_map(Param::as_ref_id).collect()
        }
        _ => Vec::new(),
    };
    let (closed, open) = model_shells(ex, &shells);
    if closed.is_empty() || open.is_empty() {
        // A model of open shells only (even one whose shell is geometrically closed) is the
        // model's one body, as before; so is a model of closed shells only.
        return vec![item];
    }
    // A closed shell beside open ones: each closed shell is a solid body and each open shell a
    // surface body of its own. One open shell stays the model item,
    // which carries the model's name and colour.
    closed.into_iter().chain(if open.len() == 1 { vec![item] } else { open }).collect()
}

/// Whether SolidCraft wrote the file, by its FILE_NAME preprocessor version.
fn own_file(ex: &Exchange) -> bool {
    ex.preprocessor.trim() == crate::write::product::PREPROCESSOR
}

/// The shells of a solid item (the outer shell first, then its voids), and what kind it is.
fn item_shells(ex: &Exchange, item: u64) -> R<(Vec<u64>, Kind)> {
    let (ids, kind, _) = item_shell_links(ex, item, None)?;
    Ok((ids, kind))
}

/// A shared EDGE_CURVE and the two listed shells that use it.
type ShellLink = (u64, usize, usize);

/// A whole-body read needs the links between shells that remain. Other callers
/// only need them to check a model that lists more shells than a record can hold.
fn item_shell_links(ex: &Exchange, item: u64, left_out: Option<&HashSet<u64>>) -> R<(Vec<u64>, Kind, Vec<ShellLink>)> {
    let e = entity(ex, item)?;
    let p = e.params();
    let mut links = Vec::new();
    let (ids, kind) = match e.name() {
        // A FACETED_BREP is a manifold solid whose faces are planar polygons (POLY_LOOPs).
        "MANIFOLD_SOLID_BREP" | "FACETED_BREP" => Ok((vec![rid(p.get(1), "outer shell")?], Kind::Solid)),
        "BREP_WITH_VOIDS" => {
            let mut shells = vec![rid(p.get(1), "outer shell")?];
            let voids = refs(p.get(2), "voids")?;
            if voids.len() >= brep::MAX_SHELLS {
                return Err(format!("{} voids", voids.len()));
            }
            shells.extend(voids);
            Ok((shells, Kind::Voids))
        }
        "SHELL_BASED_SURFACE_MODEL" => {
            // Each listed shell needs at least one face. Bound the raw list before
            // allocating anything for it, even when all its faces might connect.
            let count = p.get(1).and_then(Param::as_list).ok_or("surface model shells: expected a list")?.len();
            if count == 0 || count > MAX_FACES {
                return Err(format!("a surface model with {count} shells"));
            }
            let ids = refs(p.get(1), "surface model shells")?;
            // Its closed shells, where it has open ones too, are items of their own ([`items`]).
            // A model of closed shells only, in a file SolidCraft wrote, is a closed surface so
            // our own export round-trips; in another system's file it stays the solid it encloses.
            let (closed, open) = model_shells(ex, &ids);
            if count > 1 && (left_out.is_some() || count > brep::MAX_SHELLS) && closed.is_empty() && ids.iter().all(|&s| is_open_shell(ex, s)) {
                links = shared_edges(ex, &ids, left_out)?;
            }
            // Refuse independent shells before reading geometry, also on the
            // face-at-a-time recovery path.
            if count > brep::MAX_SHELLS {
                if links.is_empty() {
                    return Err(format!("a surface model with {count} shells"));
                }
                shell_groups(count, links.iter().copied())?;
            }
            match (closed.is_empty(), open.is_empty()) {
                (false, true) if own_file(ex) => Ok((ids, Kind::Surface)),
                (_, true) | (true, _) => Ok((ids, Kind::Model)),
                (false, false) => Ok((open, Kind::Model)),
            }
        }
        // A closed shell of a surface model that has open shells too ([`items`]), or a shell or
        // face no solid or model lists ([`roots`]): a model of that one shell, or of the one face.
        "CLOSED_SHELL" | "ORIENTED_CLOSED_SHELL" | "OPEN_SHELL" | "ORIENTED_OPEN_SHELL" => Ok((vec![item], Kind::Model)),
        n if FACE_ITEMS.contains(&n) => Ok((vec![item], Kind::Model)),
        n => Err(unsupported(n)),
    }?;
    Ok((ids, kind, links))
}

fn is_open_shell(ex: &Exchange, id: u64) -> bool {
    let Some(shell) = ex.get(id) else { return false };
    match shell.name() {
        "OPEN_SHELL" => true,
        "ORIENTED_OPEN_SHELL" => shell.params().get(2).and_then(Param::as_ref_id).and_then(|s| ex.get(s)).is_some_and(|s| s.name() == "OPEN_SHELL"),
        _ => false,
    }
}

/// A seam, or an edge used three or more times, picks no pair of neighbours.
/// Bound work on repeated lists before expanding them, as for chord recovery.
fn shared_edges(ex: &Exchange, ids: &[u64], left_out: Option<&HashSet<u64>>) -> R<Vec<ShellLink>> {
    enum Uses {
        One(usize),
        Pair(usize, usize),
        Many,
    }
    let mut edges = HashMap::new();
    let mut seen = HashSet::new();
    let mut faces_left = MAX_FACES;
    let mut left = ex.entities.len().saturating_mul(2).min(brep::item_limit(ex.source_bytes as u64));
    for (i, &id) in ids.iter().enumerate() {
        let (faces, _) = shell_faces(ex, id)?;
        faces_left = faces_left.checked_sub(faces.len()).ok_or_else(|| format!("more than {MAX_FACES} faces"))?;
        for f in faces {
            if solidcore_ops::cancel::is_cancelled() {
                return Err("STEP import cancelled".into());
            }
            if left_out.is_some_and(|omit| omit.contains(&f)) {
                continue;
            }
            let source = face_entity(ex, f, 0)?;
            if left_out.is_some_and(|omit| omit.contains(&source)) {
                continue;
            }
            if !seen.insert(source) {
                return Err(format!("face #{source} is used twice"));
            }
            let face = entity(ex, source)?;
            let bounds = face.params().get(1).and_then(Param::as_list).unwrap_or_default();
            if bounds.len() > MAX_BOUNDS {
                return Err(format!("face #{source} with {} bounds", bounds.len()));
            }
            // Charge the bounds before following them, then the uses before
            // resolving them. Beyond this budget keep the shells as listed.
            let Some(rest) = left.checked_sub(bounds.len()) else { return Ok(Vec::new()) };
            let Some(rest) = rest.checked_sub(face_use_count(ex, face)) else { return Ok(Vec::new()) };
            left = rest;
            let Some(uses) = face_edge_uses(ex, face) else { return Ok(Vec::new()) };
            for (edge, _) in uses {
                if ex.get(edge).is_none_or(|e| e.name() != "EDGE_CURVE") {
                    continue;
                }
                edges
                    .entry(edge)
                    .and_modify(|uses| {
                        *uses = match *uses {
                            Uses::One(a) if a != i => Uses::Pair(a, i),
                            _ => Uses::Many,
                        };
                    })
                    .or_insert(Uses::One(i));
            }
        }
    }
    Ok(edges
        .into_iter()
        .filter_map(|(e, uses)| match uses {
            Uses::Pair(a, b) => Some((e, a, b)),
            _ => None,
        })
        .collect())
}

/// Connected components in order of first appearance, irrespective of edge order.
fn shell_groups(count: usize, links: impl Iterator<Item = ShellLink>) -> R<Vec<usize>> {
    let mut neighbours = vec![Vec::new(); count];
    for (_, a, b) in links {
        neighbours.get_mut(a).ok_or("shell reference")?.push(b);
        neighbours.get_mut(b).ok_or("shell reference")?.push(a);
    }
    let mut groups = vec![usize::MAX; count];
    let mut next = 0;
    let mut pending = Vec::new();
    for seed in 0..count {
        let group = groups.get_mut(seed).ok_or("shell reference")?;
        if *group != usize::MAX {
            continue;
        }
        *group = next;
        pending.push(seed);
        while let Some(i) = pending.pop() {
            for &j in neighbours.get(i).ok_or("shell reference")? {
                let group = groups.get_mut(j).ok_or("shell reference")?;
                if *group == usize::MAX {
                    *group = next;
                    pending.push(j);
                }
            }
        }
        next += 1;
    }
    if next > brep::MAX_SHELLS {
        return Err(format!("a surface model with {next} shells"));
    }
    Ok(groups)
}

/// The faces a shell lists, and whether the shell turns them over (an oriented shell used
/// against its faces).
fn shell_faces(ex: &Exchange, id: u64) -> R<(Vec<u64>, bool)> {
    let e = entity(ex, id)?;
    let p = e.params();
    let (faces, flip) = match e.name() {
        "CLOSED_SHELL" | "OPEN_SHELL" => (refs(p.get(1), "shell faces")?, false),
        // A face read on its own ([`roots`]) is a shell of that face.
        n if FACE_ITEMS.contains(&n) => (vec![id], false),
        "ORIENTED_CLOSED_SHELL" | "ORIENTED_OPEN_SHELL" => {
            let inner = rid(p.get(2), "oriented shell element")?;
            let inner_e = entity(ex, inner)?;
            if !matches!(inner_e.name(), "CLOSED_SHELL" | "OPEN_SHELL") {
                return Err(format!("#{inner}: {}", unsupported(format!("shell {}", inner_e.name()))));
            }
            (refs(inner_e.params().get(1), "shell faces")?, !flag(p.get(3), "oriented shell orientation")?)
        }
        n => return Err(format!("#{id}: {}", unsupported(format!("shell {n}")))),
    };
    if faces.is_empty() {
        return Err(format!("shell #{id} has no faces"));
    }
    if faces.len() > MAX_FACES {
        return Err(format!("shell #{id} with {} faces", faces.len()));
    }
    Ok((faces, flip))
}

/// The STEP side of reading a solid: the file, and which of its entities are already read into
/// the [`Assembly`] that makes the record.
struct Builder<'b, 'a> {
    ex: &'a Exchange,
    reader: &'b mut Reader<'a>,
    budget: &'b mut usize,
    asm: Assembly<'b>,
    vertex_ids: HashMap<u64, u32>,
    /// STEP edge → schema edge, and whether the schema edge runs with the STEP edge.
    edge_ids: HashMap<u64, (u32, bool)>,
    face_ids: HashSet<u64>,
    /// The line edges of POLY_LOOPs, by their two CARTESIAN_POINTs (lower id first): faces that
    /// share a side share its edge, as a faceted B-rep's do.
    poly_edges: HashMap<(u64, u64), u32>,
    /// Vertices joined at one point ([`Builder::meet`]) as a union-find: each vertex's parent,
    /// a vertex past its end its own root. Edges and vertex loops are put through it once, when
    /// the file is read ([`Builder::join_vertices`]); until then a vertex is resolved at use.
    vertex_parent: Vec<u32>,
    /// The VERTEX_POINTs of each joined set, by its root (a vertex not listed: its own one).
    vertex_members: HashMap<u32, Vec<u64>>,
    /// Each vertex's VERTEX_POINT.
    vertex_step: HashMap<u32, u64>,
    /// The file's raw EDGE_CURVE partners, shared by all builders of this read.
    edge_partners: &'b EdgePartners,
    #[cfg(test)]
    edge_partner_probes: usize,
    /// How many faces [`Builder::chord_arcs`] has looked through.
    #[cfg(test)]
    chord_faces: usize,
    /// How many control points it has gone through for the heights a spline lies between.
    #[cfg(test)]
    chord_points: usize,
    /// The faces that use each EDGE_CURVE the file gives no curve, read at the first such edge
    /// ([`Builder::faces_using`]).
    curveless_edge_faces: Option<HashMap<u64, Vec<u64>>>,
    /// The edges the file writes as the chord of the arc they are ([`Builder::item_chord_arcs`]).
    chords: std::sync::Arc<HashMap<u64, chords::ChordArc>>,
}

impl<'b, 'a> Builder<'b, 'a> {
    fn new(
        ex: &'a Exchange,
        reader: &'b mut Reader<'a>,
        tol: f64,
        budget: &'b mut usize,
        trims: Option<&'b dyn Trims>,
        edge_partners: &'b EdgePartners,
    ) -> Self {
        Builder {
            ex,
            reader,
            budget,
            asm: Assembly::new(tol, trims),
            vertex_ids: HashMap::new(),
            edge_ids: HashMap::new(),
            face_ids: HashSet::new(),
            poly_edges: HashMap::new(),
            vertex_parent: Vec::new(),
            vertex_members: HashMap::new(),
            vertex_step: HashMap::new(),
            edge_partners,
            #[cfg(test)]
            edge_partner_probes: 0,
            #[cfg(test)]
            chord_faces: 0,
            #[cfg(test)]
            chord_points: 0,
            curveless_edge_faces: None,
            chords: std::sync::Arc::default(),
        }
    }

    fn vertex(&mut self, id: u64) -> R<u32> {
        if let Some(&v) = self.vertex_ids.get(&id) {
            return Ok(self.find(v));
        }
        let e = entity(self.ex, id)?;
        if e.name() != "VERTEX_POINT" {
            return Err(format!("#{id}: {}", unsupported(format!("vertex {}", e.name()))));
        }
        let point = self.reader.point(rid(e.params().get(1), "vertex point")?)?;
        let i = index(self.asm.vertices.len())?;
        self.asm.vertices.push(Vertex { point, tolerance: self.asm.tol });
        self.vertex_ids.insert(id, i);
        self.vertex_step.insert(i, id);
        Ok(i)
    }

    /// The schema edge of an EDGE_CURVE, and whether it runs with the STEP edge.
    fn edge(&mut self, id: u64) -> R<(u32, bool)> {
        if let Some(e) = self.edge_ids.get(&id) {
            return Ok(*e);
        }
        let e = entity(self.ex, id)?;
        if e.name() != "EDGE_CURVE" {
            return Err(format!("#{id}: {}", unsupported(format!("edge {}", e.name()))));
        }
        let p = e.params();
        let (vs_id, ve_id) = (rid(p.get(1), "edge start")?, rid(p.get(2), "edge end")?);
        let (mut vs, mut ve) = (self.vertex(vs_id)?, self.vertex(ve_id)?);
        // Two VERTEX_POINTs written at one point are the one vertex of a closed edge, as when the
        // file writes that vertex once: joined here, the edge is read as that edge on any curve.
        // The join is `meet`'s, which still keeps apart the two ends of any other EDGE_CURVE.
        if vs != ve && self.at_one_point(vs_id, ve_id) && self.meet(vs, ve)? {
            vs = self.find(vs);
            ve = vs;
        }
        let same_sense = flag(p.get(4), "edge same_sense")?;
        let (ps, pe) = (self.asm.point(vs)?, self.asm.point(ve)?);
        let closed = vs == ve;
        // A full turn when the edge has one vertex, or two at one point. Two vertices apart bound
        // the arc between them, however short: a 20.4 um arc between vertices a 20.5 um uncertainty
        // does not tell apart is that arc, not a turn around its face.
        let full = closed || ps == pe;
        let (mut mapped, from_spline) = if matches!(p.get(3), Some(Param::Null)) {
            // Some exporters leave an edge between two faces without its curve (`$`): it is
            // where the two faces' surfaces meet.
            if full {
                return Err(format!("edge #{id}: an edge with no curve that closes on one vertex"));
            }
            (self.curve_from_faces(id, vs, ve)?, false)
        } else if let Some(arc) = self.chords.get(&id).filter(|_| !full) {
            self.asm.chords_rounded.push(id);
            (arc.mapped(), false)
        } else {
            let curve = self.edge_geometry(rid(p.get(3), "edge geometry")?, 0)?;
            let mapped = map_edge(&curve, ps, pe, same_sense, closed, full, self.asm.tol).map_err(|m| format!("edge #{id}: {m}"))?;
            (mapped, matches!(curve, Curve::BSpline(_)))
        };
        // A control polygon that turns back on itself within the tolerance is a wiggle of the
        // file's, taken out before anything is measured on the curve.
        if let Some((unfolded, moved)) = unfolded_curve(&mapped.curve, self.asm.tol) {
            self.asm.points_unfolded += moved;
            mapped.curve = unfolded;
        }
        if mapped.sense_mismatch {
            self.asm.sense_mismatches += 1;
        }
        let vertices = if mapped.with_step { [vs, ve] } else { [ve, vs] };
        // A spline that stops short of a vertex the file puts straight ahead of it is carried on.
        if !closed && ps != pe {
            let [a, z] = vertices;
            let ends = [v3(self.asm.point(a)?), v3(self.asm.point(z)?)];
            let stated = self.asm.stated.max(self.asm.tol);
            if let Some(longer) = carried_to_vertices(&mapped.curve, mapped.interval, ends, stated) {
                mapped.curve = longer.curve;
                mapped.interval = longer.interval;
                self.asm.carried.push((id, longer.gap));
            }
        }
        // The gaps as the record will be read: its curve at its interval's ends.
        let eval = CurveEval::new(&mapped.curve).map_err(|m| format!("edge #{id}: {m}"))?;
        let mut gaps = [0.0; 2];
        for ((t, v), g) in mapped.interval.into_iter().zip(vertices).zip(gaps.iter_mut()) {
            let at = eval.point(t).ok_or_else(|| format!("edge #{id}: no point at {t}"))?;
            *g = at.dist(v3(self.asm.point(v)?));
        }
        let (mut curve, mut interval) = (mapped.curve, mapped.interval);
        // Topology first: a straight edge whose vertices lie off its LINE (a direction or a
        // magnitude written wrong) is the segment between its vertices, which the faces it
        // bounds share. So is a B-spline whose control points all lie on one line within the
        // tolerance: that is a LINE written as a spline. Any other curve is the edge's shape:
        // the vertex's tolerance covers the gap, and one no tolerance covers is refused
        // (`raise_vertex`).
        // A straight B-spline that turns back on its line is that segment too (#12805).
        let far = gaps.iter().any(|g| !(VERTEX_GAP_MARGIN * g <= MAX_TOLERANCE));
        let turns_back = straight_spline_turns_back(&curve, interval, self.asm.tol);
        if (far || turns_back) && !closed && ps != pe {
            let line = matches!(curve, BCurve::Line { .. });
            if line || straight_spline(&curve, self.asm.tol) {
                let [a, z] = vertices;
                curve = BCurve::Line { start: self.asm.point(a)?, end: self.asm.point(z)? };
                interval = [0.0, 1.0];
                gaps = [0.0; 2];
                if line && !from_spline {
                    self.asm.lines_between_vertices += 1;
                } else if turns_back {
                    self.asm.straight_splines_turned_back += 1;
                } else {
                    self.asm.straight_splines_between_vertices += 1;
                }
            }
        }
        for (v, gap) in vertices.into_iter().zip(gaps) {
            self.asm.raise_vertex(v, gap, id)?;
        }
        let i = index(self.asm.edges.len())?;
        self.asm.edges.push(EdgeB {
            curve,
            interval,
            vertices,
            tolerance: self.asm.tol,
            pcurve_tolerance: self.asm.pcurve_tolerance(),
            form: None,
            origin: Some(id),
        });
        self.edge_ids.insert(id, (i, mapped.with_step));
        Ok((i, mapped.with_step))
    }

    /// The curve of EDGE_CURVE `id`, which the file gives none (`$`), from vertex `vs` to `ve`:
    /// the intersection of the surfaces of the two faces whose loops use it. A two-edge loop
    /// can establish the missing arc of a closed conic. Other intersections are traced by the
    /// kernel from one vertex to the other ([`crate::kernel::intersection_between`], at the solid's
    /// tolerance; the vertices may lie off the surfaces by their own tolerance and by the
    /// file's). Refused, with the cause, where other than two faces use the edge, where a face
    /// has no surface, and where the two surfaces do not meet along the way within the tolerance.
    fn curve_from_faces(&mut self, id: u64, vs: u32, ve: u32) -> R<Mapped> {
        let faces = self.faces_using(id);
        let [fa, fb] = faces.as_slice() else {
            return Err(match faces.len() {
                0 => format!("edge #{id}: an edge with no curve that no face uses"),
                1 => format!("edge #{id}: an edge with no curve that only one face uses, so no curve can be found from its faces"),
                n => format!("edge #{id}: an edge with no curve that {n} faces use"),
            });
        };
        let (ps, pe) = (self.asm.point(vs)?, self.asm.point(ve)?);
        let extent = swept::Extent { points: vec![v3(ps), v3(pe)], ..Default::default() };
        let mut surfaces = Vec::new();
        for &f in [fa, fb] {
            let e = entity(self.ex, f)?;
            if !matches!(e.name(), "ADVANCED_FACE" | "FACE_SURFACE") {
                return Err(format!("edge #{id}: an edge with no curve on face #{f}, which has no surface to find it from"));
            }
            let s = self.reader.surface(rid(e.params().get(2), "face geometry")?).map_err(|m| format!("edge #{id}: face #{f}: {m}"))?;
            let (surface, _) =
                swept::map_surface(&s, &extent, self.asm.tol, self.asm.cone_simplification).map_err(|m| format!("edge #{id}: face #{f}: {m}"))?;
            surfaces.push(surface);
        }
        let [sa, sb] = surfaces.as_slice() else {
            return Err(format!("edge #{id}: its faces' surfaces"));
        };
        let tol = self.asm.tol;
        let reach = self.asm.stated.max(tol).max(self.vertex_tolerance(vs)?).max(self.vertex_tolerance(ve)?);
        let across = |why| format!("edge #{id}: an edge with no curve whose faces do not meet along it (faces #{fa} and #{fb}: {why})");
        let (curve, interval) = match self.conic_left_by_loops(id, [*fa, *fb], [sa, sb], [ps, pe], reach) {
            Ok(Some(arc)) => arc,
            // Not proved: the kernel trace decides, as before.
            Ok(None) | Err(_) => {
                crate::kernel::intersection_between(sa, sb, v3(ps), v3(pe), tol, reach).map_err(|m| format!("edge #{id}: {m}"))?.map_err(across)?
            }
        };
        let eval = CurveEval::new(&curve).map_err(|m| format!("edge #{id}: {m}"))?;
        let start = eval.point(interval[0]).ok_or_else(|| format!("edge #{id}: no point at {}", interval[0]))?;
        // The recovered curve runs from the edge's start or from its end.
        let with_step = start.dist(v3(ps)) <= start.dist(v3(pe));
        self.asm.curves_rebuilt += 1;
        Ok(Mapped { curve, interval, with_step, sense_mismatch: false })
    }

    /// A plane section of a cone, cylinder or sphere with a two-edge loop can identify the
    /// missing arc from the other edge's conic. Once the support is proved on both faces, that
    /// edge occupies its interval exactly. Its complement on the same turn shares only the
    /// endpoints. No trace order or sample on the conic chooses between them.
    fn conic_left_by_loops(
        &mut self,
        id: u64,
        faces: [u64; 2],
        surfaces: [&BSurface; 2],
        points: [P3; 2],
        reach: f64,
    ) -> R<Option<(BCurve, [f64; 2])>> {
        let plane = |s: &BSurface| matches!(s, BSurface::Plane { .. } | BSurface::PlaneThrough { .. });
        let round = |s: &BSurface| matches!(s, BSurface::Cone { .. } | BSurface::Cylinder { .. } | BSurface::Sphere { .. });
        let [a, b] = surfaces;
        if !(plane(a) && round(b) || plane(b) && round(a)) {
            return Ok(None);
        }
        let ends = |p: &[Param]| -> Option<[u64; 2]> { Some([p.get(1)?.as_ref_id()?, p.get(2)?.as_ref_id()?]) };
        let vertices = ends(entity(self.ex, id)?.params()).ok_or("missing edge vertices")?;
        let mut peers: Vec<_> = faces
            .into_iter()
            .filter_map(|face| self.ex.get(face))
            .flat_map(|face| face_edge_loops(self.ex, face))
            .filter_map(|lp| match lp.as_slice() {
                [a, b] if *a == id && *b != id => Some(*b),
                [a, b] if *b == id && *a != id => Some(*a),
                _ => None,
            })
            .collect();
        peers.sort_unstable();
        peers.dedup();
        let unresolved = |id| format!("coverage of the closed intersection by loop edge #{id} could not be proved");
        let mut selected: Option<(BCurve, [f64; 2])> = None;
        for peer in peers {
            let e = entity(self.ex, peer)?;
            let Some(order) = ends(e.params()) else {
                continue;
            };
            let order_is_forward = order == vertices;
            let [first, last] = order;
            if !order_is_forward && [last, first] != vertices {
                continue;
            }
            let Some(curve_id) = e.params().get(3).and_then(Param::as_ref_id) else {
                return Err(unresolved(peer));
            };
            let why = |cause| format!("{}: {cause}", unresolved(peer));
            let curve = self.edge_geometry(curve_id, 0).map_err(why)?;
            if !matches!(curve, Curve::Circle { .. } | Curve::Ellipse { .. } | Curve::BSpline(_)) {
                continue;
            }
            let [p, q] = points;
            let (p, q) = if order_is_forward { (p, q) } else { (q, p) };
            let same_sense = flag(e.params().get(4), "edge same_sense").map_err(why)?;
            let mapped = map_edge(&curve, p, q, same_sense, false, false, self.asm.tol).map_err(why)?;
            if !matches!(mapped.curve, BCurve::Circle { .. } | BCurve::Ellipse { .. }) {
                continue;
            }
            let [lo, hi] = mapped.interval;
            let end = lo + TAU;
            if !(lo < hi && hi < end) {
                return Err(unresolved(peer));
            }
            let eval = CurveEval::new(&mapped.curve).map_err(why)?;
            let ends = if mapped.with_step { [p, q] } else { [q, p] };
            if !mapped.interval.into_iter().zip(ends).all(|(t, p)| eval.point(t).is_some_and(|q| q.dist(v3(p)) <= reach))
                || !crate::kernel::closed_conic_on_surfaces(&mapped.curve, [lo, end], surfaces, points.map(v3), reach).map_err(why)?
            {
                return Err(unresolved(peer));
            }
            let free = [hi, end];
            if let Some((curve, interval)) = &selected {
                if !matches!(crate::kernel::curves_within(&mapped.curve, free, curve, *interval, self.asm.tol).map_err(why)?, Some(true)) {
                    return Err(unresolved(peer));
                }
            } else {
                selected = Some((mapped.curve, free));
            }
        }
        Ok(selected)
    }

    /// Vertex `v`'s tolerance as read so far.
    fn vertex_tolerance(&self, v: u32) -> R<f64> {
        Ok(self.asm.vertices.get(v as usize).ok_or("vertex reference")?.tolerance)
    }

    /// The ADVANCED_FACEs and FACE_SURFACEs whose loops use EDGE_CURVE `id` (through their
    /// bounds, EDGE_LOOPs and ORIENTED_EDGEs), each once, in id order. The file's faces are
    /// indexed at the first call, for the edges the file gives no curve.
    fn faces_using(&mut self, id: u64) -> Vec<u64> {
        if self.curveless_edge_faces.is_none() {
            let ex = self.ex;
            let curveless: HashSet<u64> = ex
                .entities
                .iter()
                .filter(|(_, e)| e.name() == "EDGE_CURVE" && matches!(e.params().get(3), Some(Param::Null)))
                .map(|(id, _)| *id)
                .collect();
            let mut index: HashMap<u64, Vec<u64>> = HashMap::new();
            for (&face, e) in &ex.entities {
                if !matches!(e.name(), "ADVANCED_FACE" | "FACE_SURFACE") {
                    continue;
                }
                for edge in face_edge_loops(ex, e).into_iter().flatten() {
                    if curveless.contains(&edge) {
                        index.entry(edge).or_default().push(face);
                    }
                }
            }
            for faces in index.values_mut() {
                faces.sort_unstable();
                faces.dedup();
            }
            self.curveless_edge_faces = Some(index);
        }
        self.curveless_edge_faces.as_ref().and_then(|m| m.get(&id)).cloned().unwrap_or_default()
    }

    /// An edge's curve: SURFACE_CURVE and its subtypes by their 3D curve, TRIMMED_CURVE by its
    /// basis (the edge's vertices bound it).
    fn edge_geometry(&mut self, id: u64, depth: usize) -> R<Curve> {
        if depth > MAX_NESTING {
            return Err("edge geometry nested too deeply".into());
        }
        let e = entity(self.ex, id)?;
        if !e.is_complex() {
            match e.name() {
                "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" => {
                    return self.edge_geometry(rid(e.params().get(1), "surface curve 3D curve")?, depth + 1);
                }
                "TRIMMED_CURVE" => return self.edge_geometry(rid(e.params().get(1), "trimmed curve basis")?, depth + 1),
                _ => {}
            }
        }
        let c = self.reader.curve(id)?;
        let mut c: &Curve = &c;
        // Already read as part of something else: unwrap the same way.
        for _ in 0..=MAX_NESTING {
            match c {
                Curve::SurfaceCurve { curve_3d, .. } => c = curve_3d,
                Curve::Trimmed { basis, .. } => c = basis,
                Curve::Replica { parent, transform } => return replicate(parent, transform, 0),
                _ => return Ok(c.clone()),
            }
        }
        Err("edge geometry nested too deeply".into())
    }

    /// An ORIENTED_EDGE (or a bare EDGE_CURVE) as a loop uses it: its schema edge and whether
    /// the loop runs along it. A SEAM_EDGE (ISO 10303-42, an oriented edge with one more
    /// attribute, the PCURVE of its use) reads the same: its pcurve, like every PCURVE of the
    /// file, is not used.
    fn oriented_edge(&mut self, id: u64, depth: usize) -> R<(u32, bool)> {
        if depth > MAX_NESTING {
            return Err("oriented edges nested too deeply".into());
        }
        let e = entity(self.ex, id)?;
        if matches!(e.name(), "ORIENTED_EDGE" | "SEAM_EDGE") {
            let p = e.params();
            let (edge, along) = self.oriented_edge(rid(p.get(3), "oriented edge element")?, depth + 1)?;
            let orientation = flag(p.get(4), "oriented edge orientation")?;
            return Ok((edge, along == orientation));
        }
        let (edge, with_step) = self.edge(id)?;
        Ok((edge, with_step))
    }

    /// The root of vertex `v`'s joined set ([`Builder::meet`]), halving the path to it.
    fn find(&mut self, v: u32) -> u32 {
        let mut v = v;
        while let Some(&p) = self.vertex_parent.get(v as usize) {
            if p == v {
                break;
            }
            let up = self.vertex_parent.get(p as usize).copied().unwrap_or(p);
            if let Some(x) = self.vertex_parent.get_mut(v as usize) {
                *x = up;
            }
            v = up;
        }
        v
    }

    /// The VERTEX_POINTs of the joined set whose root is `root`.
    fn member_ids(&self, root: u32) -> Vec<u64> {
        self.vertex_members.get(&root).cloned().unwrap_or_else(|| self.vertex_step.get(&root).copied().into_iter().collect())
    }

    /// [`Builder::member_ids`], taken out of the table.
    fn take_members(&mut self, root: u32) -> Vec<u64> {
        self.vertex_members.remove(&root).unwrap_or_else(|| self.vertex_step.get(&root).copied().into_iter().collect())
    }

    fn members(&self, root: u32) -> usize {
        self.vertex_members.get(&root).map_or(1, Vec::len)
    }

    /// The two VERTEX_POINTs of the EDGE_CURVE that oriented edge `id` uses (through ORIENTED_EDGEs
    /// nested to [`MAX_NESTING`]), where that edge lies on a LINE and its two vertices are
    /// different records written at one point ([`Builder::at_one_point`]): an edge of no length.
    /// `None` for any other edge.
    fn line_of_no_length(&self, id: u64) -> Option<(u64, u64)> {
        let mut e = entity(self.ex, id).ok()?;
        for _ in 0..=MAX_NESTING {
            if e.name() != "ORIENTED_EDGE" {
                break;
            }
            e = entity(self.ex, rid(e.params().get(3), "oriented edge element").ok()?).ok()?;
        }
        if e.name() != "EDGE_CURVE" {
            return None;
        }
        let p = e.params();
        let (a, z) = (rid(p.get(1), "edge start").ok()?, rid(p.get(2), "edge end").ok()?);
        let mut curve = entity(self.ex, rid(p.get(3), "edge curve").ok()?).ok()?;
        // Wrapped as `edge_geometry` unwraps it: a surface curve by its 3D curve, a trimmed one by
        // its basis.
        for _ in 0..=MAX_NESTING {
            if curve.is_complex()
                || !matches!(curve.name(), "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" | "TRIMMED_CURVE")
            {
                break;
            }
            curve = entity(self.ex, rid(curve.params().get(1), "wrapped curve").ok()?).ok()?;
        }
        (a != z && !curve.is_complex() && curve.name() == "LINE" && self.at_one_point(a, z)).then_some((a, z))
    }

    /// Whether VERTEX_POINTs `a` and `z` of the file are written at one point (their
    /// CARTESIAN_POINTs' coordinates equal). An EDGE_CURVE between two such vertices is a closed
    /// edge written with two vertices: [`Builder::edge`] reads it as the edge with one.
    fn at_one_point(&self, a: u64, z: u64) -> bool {
        let at = |v: u64| entity(self.ex, v).ok().and_then(|e| rid(e.params().get(1), "vertex point").ok()).and_then(|p| self.reader.point(p).ok());
        matches!((at(a), at(z)), (Some(pa), Some(pz)) if pa == pz)
    }

    /// Whether an EDGE_CURVE of the file, read yet or not, runs from a VERTEX_POINT of `small`'s
    /// set to one of `other`'s (both roots). An EDGE_CURVE whose two ends are at one point
    /// ([`Builder::at_one_point`]) does not count: its ends are one vertex, not apart.
    fn edge_between(&mut self, small: u32, other: u32) -> bool {
        let index = self.edge_partners;
        let partners = index.get_or_init(|| {
            let ex = self.ex;
            let mut partners: HashMap<u64, HashSet<u64>> = HashMap::new();
            for e in ex.entities.values() {
                if e.name() != "EDGE_CURVE" {
                    continue;
                }
                let p = e.params();
                if let (Some(a), Some(z)) = (p.get(1).and_then(Param::as_ref_id), p.get(2).and_then(Param::as_ref_id))
                    && a != z
                {
                    partners.entry(a).or_default().insert(z);
                    partners.entry(z).or_default().insert(a);
                }
            }
            partners
        });
        // Intersect the raw partners with the other joined set, walking
        // whichever is smaller. A STEP vertex shared by many bodies can
        // have many foreign partners, but a local corner still needs only
        // its own member count in membership probes. For large joined sets
        // with low-degree vertices, retain the cheaper partner walk.
        let mut other_ids = None;
        for id in self.member_ids(small) {
            let Some(neighbours) = partners.get(&id) else { continue };
            if neighbours.len() <= self.members(other) {
                for p in neighbours {
                    #[cfg(test)]
                    {
                        self.edge_partner_probes += 1;
                    }
                    if let Some(&v) = self.vertex_ids.get(p)
                        && self.find(v) == other
                        && !self.at_one_point(id, *p)
                    {
                        return true;
                    }
                }
            } else {
                let members = other_ids.get_or_insert_with(|| self.member_ids(other));
                for p in members {
                    #[cfg(test)]
                    {
                        self.edge_partner_probes += 1;
                    }
                    if neighbours.contains(p) && !self.at_one_point(id, *p) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Whether vertices `a` and `b` are one: the same vertex, or two whose points coincide
    /// within their own tolerances (the kernel's [`solidcore_ops::vertex_meet::points_meet`]; a
    /// file may write one corner as two VERTEX_POINTs at one point). Coincident ones are joined
    /// into one set, its root's tolerance covering both, so the faces and the edges they share
    /// meet at one vertex. Two vertices that are the two ends of one EDGE_CURVE of the file are
    /// never joined, whether that edge is read yet or not: its own ends are apart. The exception is
    /// an edge whose two VERTEX_POINTs are at one point ([`Builder::edge_between`]).
    fn meet(&mut self, a: u32, b: u32) -> R<bool> {
        let (a, b) = (self.find(a), self.find(b));
        if a == b {
            return Ok(true);
        }
        let (keep, drop) = if self.members(a) >= self.members(b) { (a, b) } else { (b, a) };
        let (k, d) =
            (self.asm.vertices.get(keep as usize).ok_or("vertex reference")?, self.asm.vertices.get(drop as usize).ok_or("vertex reference")?);
        let Some(tolerance) = joined_tolerance(k.point, k.tolerance, d.point, d.tolerance) else {
            return Ok(false);
        };
        if self.edge_between(drop, keep) {
            return Ok(false);
        }
        while self.vertex_parent.len() < self.asm.vertices.len() {
            let i = index(self.vertex_parent.len())?;
            self.vertex_parent.push(i);
        }
        *self.vertex_parent.get_mut(drop as usize).ok_or("vertex reference")? = keep;
        let moved = self.take_members(drop);
        let mut kept = self.take_members(keep);
        kept.extend(moved);
        self.vertex_members.insert(keep, kept);
        if let Some(x) = self.asm.vertices.get_mut(keep as usize) {
            x.tolerance = tolerance;
        }
        Ok(true)
    }

    /// Edges and vertex loops on the roots of their vertices' joined sets ([`Builder::meet`]),
    /// once the file is read; each root's tolerance covers every vertex joined into it, as
    /// each one's has grown since.
    fn join_vertices(&mut self) -> R<()> {
        if self.vertex_members.is_empty() {
            return Ok(());
        }
        for i in 0..self.asm.vertices.len() {
            let v = index(i)?;
            let r = self.find(v);
            if r == v {
                continue;
            }
            let (x, y) = (self.asm.vertices.get(r as usize).ok_or("vertex reference")?, self.asm.vertices.get(i).ok_or("vertex reference")?);
            let tolerance = joined_tolerance(x.point, x.tolerance, y.point, y.tolerance).ok_or("joined vertices apart")?;
            if let Some(x) = self.asm.vertices.get_mut(r as usize) {
                x.tolerance = tolerance;
            }
        }
        for i in 0..self.asm.edges.len() {
            let [a, z] = self.asm.edges.get(i).ok_or("edge reference")?.vertices;
            let ends = [self.find(a), self.find(z)];
            if let Some(e) = self.asm.edges.get_mut(i) {
                e.vertices = ends;
            }
        }
        for f in 0..self.asm.faces.len() {
            for l in 0..self.asm.faces.get(f).map_or(0, |x| x.loops.len()) {
                if let Some(&Bound::Vertex(v)) = self.asm.faces.get(f).and_then(|x| x.loops.get(l)) {
                    let r = self.find(v);
                    if let Some(Bound::Vertex(v)) = self.asm.faces.get_mut(f).and_then(|x| x.loops.get_mut(l)) {
                        *v = r;
                    }
                }
            }
        }
        Ok(())
    }

    /// The finished record ([`Assembly::finish`]), its edges and vertex loops first put on the
    /// roots of their vertices' joined sets ([`Builder::join_vertices`]).
    fn finish(mut self, item: u64, name: String, shells: Vec<Vec<(u32, bool)>>, kind: Kind, joined: Option<&dyn Fn(f64)>) -> R<Solid> {
        self.join_vertices()?;
        if let Some(joined) = joined {
            let mut shortest = f64::INFINITY;
            for e in &self.asm.edges {
                let [a, b] = e.vertices;
                if a == b {
                    continue;
                }
                let (Some(p), Some(q)) = (self.asm.vertices.get(a as usize), self.asm.vertices.get(b as usize)) else { continue };
                let d = v3(p.point).dist(v3(q.point));
                if d > 0.0 && d < shortest {
                    shortest = d;
                }
            }
            joined(shortest);
        }
        self.asm.source_bytes = self.ex.source_bytes as u64;
        if kind == Kind::Voids
            && let Some(facets) = self.asm.exterior_void_facets(&shells)
        {
            return self.asm.finish_exterior_facets(item, name, facets);
        }
        self.asm.finish(item, name, shells, kind)
    }

    /// [`Self::finish`] for one face read on its own: refused where its spline surface, closed as
    /// far as it meets itself, is ([`Assembly::finish`]).
    fn finish_alone(mut self, item: u64, face: (u32, bool)) -> R<Solid> {
        self.join_vertices()?;
        self.asm.source_bytes = self.ex.source_bytes as u64;
        self.asm.finish_as_closed(item, String::new(), vec![vec![face]], Kind::Model)
    }

    /// A use's start and end vertices, each its joined set's root ([`Builder::meet`]).
    fn ends(&mut self, (edge, forward): (u32, bool)) -> R<[u32; 2]> {
        let e = self.asm.edges.get(edge as usize).ok_or("edge reference")?;
        let [a, z] = e.vertices;
        let [a, z] = [self.find(a), self.find(z)];
        Ok(if forward { [a, z] } else { [z, a] })
    }

    /// A face bound: its loop as the face uses it (bound orientation applied), and whether it
    /// is the FACE_OUTER_BOUND.
    fn bound(&mut self, id: u64, edges_so_far: &mut usize) -> R<(Bound, bool)> {
        let b = entity(self.ex, id)?;
        let outer = match b.name() {
            "FACE_OUTER_BOUND" => true,
            "FACE_BOUND" => false,
            n => return Err(format!("#{id}: {}", unsupported(format!("face bound {n}")))),
        };
        let p = b.params();
        let lp_id = rid(p.get(1), "face bound loop")?;
        let orientation = flag(p.get(2), "face bound orientation")?;
        let lp = entity(self.ex, lp_id)?;
        match lp.name() {
            "EDGE_LOOP" => {
                let ids = refs(lp.params().get(1), "edge loop")?;
                *edges_so_far = edges_so_far.saturating_add(ids.len());
                if ids.is_empty() || *edges_so_far > MAX_LOOP {
                    return Err(format!("edge loop #{lp_id} with {} edges", ids.len()));
                }
                let mut uses = Vec::with_capacity(ids.len());
                for oe in ids {
                    // An edge on a LINE between two vertices at one point has no length: the
                    // loop runs on without it, its two vertices joined, and so does every other
                    // loop that has it (#31758). Read as an edge it is refused ([`map_line`]).
                    if let Some((a, z)) = self.line_of_no_length(oe) {
                        let (va, vz) = (self.vertex(a)?, self.vertex(z)?);
                        if self.meet(va, vz)? {
                            continue;
                        }
                    }
                    uses.push(self.oriented_edge(oe, 0)?);
                }
                if uses.is_empty() {
                    return Err(format!("edge loop #{lp_id} has only edges of no length"));
                }
                // Connected and closed, as the loop is written.
                let mut last = None;
                for u in &uses {
                    let [s, e] = self.ends(*u)?;
                    if let Some(l) = last
                        && !self.meet(l, s)?
                    {
                        return Err(format!("edge loop #{lp_id} is not connected"));
                    }
                    last = Some(e);
                }
                let first_start = match uses.first() {
                    Some(&first) => Some(self.ends(first)?[0]),
                    None => None,
                };
                if let (Some(start), Some(last)) = (first_start, last)
                    && !self.meet(last, start)?
                {
                    return Err(format!("edge loop #{lp_id} is not closed"));
                }
                if !orientation {
                    reverse(&mut uses);
                }
                Ok((Bound::Edges(uses), outer))
            }
            "VERTEX_LOOP" => Ok((Bound::Vertex(self.vertex(rid(lp.params().get(1), "vertex loop")?)?), outer)),
            "POLY_LOOP" => {
                let mut uses = self.poly_loop(lp_id, edges_so_far)?;
                if !orientation {
                    reverse(&mut uses);
                }
                Ok((Bound::Edges(uses), outer))
            }
            n => Err(format!("#{lp_id}: {}", unsupported(format!("loop {n}")))),
        }
    }

    /// A POLY_LOOP (ISO 10303-42: a closed polygon of points) as edge uses: a line from each
    /// point to the next and from the last back to the first, a point written twice in a row
    /// skipped. Each point is a vertex and each side an edge, shared with every other loop that
    /// has the same two points, as the faces of a FACETED_BREP share them. A side shorter than the
    /// tolerance is an edge too, as a short EDGE_CURVE is: [`feature_tolerance`] then has the solid
    /// read at a tolerance that tells its ends apart. Two points closer than any edge the kernel
    /// keeps ([`SHORTEST_EDGE`]) are one corner: joined, and the loop runs on without that side, as
    /// an EDGE_LOOP does without a line of no length.
    fn poly_loop(&mut self, lp_id: u64, edges_so_far: &mut usize) -> R<Vec<(u32, bool)>> {
        let lp = entity(self.ex, lp_id)?;
        let mut pts = refs(lp.params().get(1), "poly loop")?;
        pts.dedup();
        if pts.len() > 1 && pts.first() == pts.last() {
            pts.pop();
        }
        *edges_so_far = edges_so_far.saturating_add(pts.len());
        if pts.len() < 3 || *edges_so_far > MAX_LOOP {
            return Err(format!("poly loop #{lp_id} with {} points", pts.len()));
        }
        let mut uses = Vec::with_capacity(pts.len());
        for (k, &a) in pts.iter().enumerate() {
            let b = *pts.get((k + 1) % pts.len()).ok_or("poly loop point")?;
            let key = (a.min(b), a.max(b));
            let forward = a < b;
            if let Some(&e) = self.poly_edges.get(&key) {
                uses.push((e, forward));
                continue;
            }
            let (va, vb) = (self.point_vertex(key.0)?, self.point_vertex(key.1)?);
            let (pa, pb) = (self.asm.point(va)?, self.asm.point(vb)?);
            if v3(pa).dist(v3(pb)) < SHORTEST_EDGE && self.meet(va, vb)? {
                continue;
            }
            let e = index(self.asm.edges.len())?;
            self.asm.edges.push(EdgeB {
                curve: BCurve::Line { start: pa, end: pb },
                interval: [0.0, 1.0],
                vertices: [va, vb],
                tolerance: self.asm.tol,
                pcurve_tolerance: self.asm.pcurve_tolerance(),
                form: None,
                origin: None,
            });
            self.poly_edges.insert(key, e);
            uses.push((e, forward));
        }
        if uses.is_empty() {
            return Err(format!("poly loop #{lp_id} has only sides of no length"));
        }
        Ok(uses)
    }

    /// The vertex at CARTESIAN_POINT `id` (a POLY_LOOP's corner), one per point.
    fn point_vertex(&mut self, id: u64) -> R<u32> {
        if let Some(v) = self.vertex_ids.get(&id) {
            return Ok(*v);
        }
        let point = self.reader.point(id)?;
        let i = index(self.asm.vertices.len())?;
        self.asm.vertices.push(Vertex { point, tolerance: self.asm.tol });
        self.vertex_ids.insert(id, i);
        Ok(i)
    }

    /// A face as a shell uses it: its index and whether its normal there is its surface's
    /// natural normal.
    fn face(&mut self, id: u64, depth: usize) -> R<(u32, bool)> {
        if depth > MAX_NESTING {
            return Err("oriented faces nested too deeply".into());
        }
        let e = entity(self.ex, id)?;
        let p = e.params();
        if e.name() == "ORIENTED_FACE" {
            let (f, forward) = self.face(rid(p.get(2), "oriented face element")?, depth + 1)?;
            return Ok((f, forward == flag(p.get(3), "oriented face orientation")?));
        }
        // A plain FACE carries no surface: it is the plane its loops lie in.
        let implicit = e.name() == "FACE";
        if !matches!(e.name(), "ADVANCED_FACE" | "FACE_SURFACE" | "FACE") {
            return Err(format!("#{id}: {}", unsupported(format!("face {}", e.name()))));
        }
        if !self.face_ids.insert(id) {
            return Err(format!("face #{id} is used twice"));
        }
        *self.budget = self.budget.checked_sub(1).ok_or_else(|| format!("more than {MAX_FILE_FACES} faces in one file"))?;
        if self.asm.faces.len() >= MAX_FACES {
            return Err(format!("more than {MAX_FACES} faces"));
        }
        let bounds = refs(p.get(1), "face bounds")?;
        if bounds.len() > MAX_BOUNDS {
            return Err(format!("face #{id} with {} bounds", bounds.len()));
        }
        let mut loops = Vec::with_capacity(bounds.len());
        let mut outer = None;
        let mut edges = 0;
        for b in bounds {
            let (l, is_outer) = self.bound(b, &mut edges).map_err(|m| format!("face #{id}: {m}"))?;
            if is_outer && outer.is_none() {
                outer = Some(loops.len());
            }
            loops.push(l);
        }
        let (step_surface, same_sense) = if implicit {
            if !loops.iter().any(|l| matches!(l, Bound::Edges(_))) {
                return Err(format!("face #{id}: {}", unsupported("a face without an edge loop")));
            }
            (std::sync::Arc::new(self.loop_plane(&loops).map_err(|m| format!("face #{id}: {m}"))?), true)
        } else {
            let s = self.reader.surface(rid(p.get(2), "face geometry")?).map_err(|m| format!("face #{id}: {m}"))?;
            (s, flag(p.get(3), "face same_sense")?)
        };
        // A spline torus, with no bounds or bounded by its two circles alone, takes its own seams
        // and their pcurves (#45099): circles have no closed form on a closed spline.
        if let crate::geom::Surface::BSpline(b) = &*step_surface
            && (loops.is_empty() || is_circle_seams(&loops, &self.asm))
        {
            let surface = map_bspline_surface(b)?;
            if let Some((seams, pcurves)) = self.asm.ring_spline(&surface)? {
                let i = self.asm.add_face_with_pcurves(id, surface, seams, None, same_sense, pcurves)?;
                return Ok((i, same_sense));
            }
        }
        let has_edge_loop = loops.iter().any(|l| matches!(l, Bound::Edges(_)));
        let repaired = if has_edge_loop {
            None
        } else {
            let (bounds, repaired) = self.whole_surface(&step_surface, &loops).map_err(|m| format!("face #{id}: {m}"))?;
            loops = bounds;
            repaired
        };
        let extent = self.asm.extent(&loops)?;
        let (surface, reversed) = if let Some(surface) = repaired {
            (surface, false)
        } else if let Some(ball) = swept::turned_ball(&step_surface, &extent, self.asm.tol) {
            ball
        } else {
            swept::map_surface(&step_surface, &extent, self.asm.tol, self.asm.cone_simplification).map_err(|m| format!("face #{id}: {m}"))?
        };
        // Loops relative to the record's natural normal: the face's normal is STEP's surface
        // normal when same_sense, and the record's is STEP's unless `reversed`.
        let sense = same_sense != reversed;
        // Manufactured seams already follow the natural normal, including on a cavity face.
        if has_edge_loop && !sense {
            for l in &mut loops {
                if let Bound::Edges(uses) = l {
                    reverse(uses);
                }
            }
        }
        let i = self.asm.add_face(id, surface, loops, outer, sense)?;
        Ok((i, sense))
    }

    /// An untrimmed ring torus needs both periodic seams. A sphere can also have vertex
    /// bounds at its poles, and so can a spline closed on itself with a pole at each side
    /// ([`Assembly::whole_spline`]). Other surfaces need an edge loop to determine their extent.
    fn whole_surface(&mut self, surface: &crate::geom::Surface, loops: &[Bound]) -> R<(Vec<Bound>, Option<BSurface>)> {
        if loops.is_empty()
            && let crate::geom::Surface::Torus { position, major_radius, minor_radius } = surface
            && major_radius > minor_radius
            && *minor_radius > 0.0
        {
            return Ok((vec![self.asm.torus_seams(&frame(position), *major_radius, *minor_radius, 0.0, 0.0)?], None));
        }
        // Each pole vertex as its joined set's root ([`Builder::meet`]).
        let loops: Vec<Bound> = loops.iter().map(|l| if let &Bound::Vertex(v) = l { Bound::Vertex(self.find(v)) } else { l.clone() }).collect();
        match surface {
            crate::geom::Surface::Sphere { position, radius } => {
                Ok((self.asm.whole_sphere(position.origin, position.axis, position.ref_direction, *radius, &loops)?, None))
            }
            crate::geom::Surface::BSpline(b) => self.asm.whole_spline(&map_bspline_surface(b)?, &loops),
            _ => Err(unsupported("a face without an edge loop")),
        }
    }

    /// The plane a plain FACE's loops lie in (ISO 10303-42: a FACE with no face geometry is
    /// bounded by loops in one plane): its normal by Newell's method over the first edge loop's
    /// points (each edge at nine points), so its outer loop runs counter-clockwise about it; its
    /// origin the loop's first point. Refused where the points span no plane or leave it by more
    /// than the tolerance.
    fn loop_plane(&self, loops: &[Bound]) -> R<crate::geom::Surface> {
        let Some(Bound::Edges(es)) = loops.iter().find(|l| matches!(l, Bound::Edges(_))) else { return Err("no edge loop".into()) };
        let mut pts: Vec<Vec3> = Vec::new();
        for &(e, forward) in es {
            let edge = self.asm.edges.get(e as usize).ok_or("edge reference")?;
            let c = CurveEval::new(&edge.curve).map_err(|m| m.to_string())?;
            let [lo, hi] = edge.interval;
            for k in 0..8 {
                let f = f64::from(k) / 8.0;
                pts.push(c.point(if forward { lo + (hi - lo) * f } else { hi - (hi - lo) * f }).ok_or("edge point")?);
            }
        }
        let first = *pts.first().ok_or("an empty loop")?;
        let mut normal = Vec3::new(0.0, 0.0, 0.0);
        for (a, b) in pts.iter().zip(pts.iter().cycle().skip(1)) {
            normal += (*a - first).cross(*b - first);
        }
        let z = normal.normalized().ok_or_else(|| unsupported("a face with no surface whose loop spans no plane"))?;
        if pts.iter().any(|p| (*p - first).dot(z).abs() > self.asm.tol) {
            return Err(unsupported("a face with no surface whose loop leaves its plane"));
        }
        let far = pts.iter().copied().max_by(|a, b| (*a - first).len().total_cmp(&(*b - first).len())).ok_or("an empty loop")?;
        let d = far - first;
        let x = (d - z * d.dot(z)).normalized().ok_or("a degenerate loop")?;
        Ok(crate::geom::Surface::Plane {
            position: Placement { origin: [first.x, first.y, first.z], axis: [z.x, z.y, z.z], ref_direction: [x.x, x.y, x.z] },
        })
    }

    /// The faces of shell `id` but those `left_out`, and whether any was left out.
    fn shell(&mut self, id: u64, left_out: &HashSet<u64>) -> R<(Vec<(u32, bool)>, bool)> {
        let (faces, flip) = shell_faces(self.ex, id)?;
        let mut out = Vec::with_capacity(faces.len());
        let mut skipped = false;
        for f in faces {
            if !left_out.is_empty() && (left_out.contains(&f) || left_out.contains(&face_entity(self.ex, f, 0)?)) {
                skipped = true;
                continue;
            }
            let (face, forward) = self.face(f, 0)?;
            out.push((face, forward != flip));
        }
        Ok((out, skipped))
    }
}

/// The ADVANCED_FACE or FACE_SURFACE a shell's face `id` is (through its ORIENTED_FACEs).
fn face_entity(ex: &Exchange, id: u64, depth: usize) -> R<u64> {
    if depth > MAX_NESTING {
        return Err("oriented faces nested too deeply".into());
    }
    let e = entity(ex, id)?;
    if e.name() == "ORIENTED_FACE" {
        return face_entity(ex, rid(e.params().get(2), "oriented face element")?, depth + 1);
    }
    Ok(id)
}

fn frame(p: &Placement) -> Frame {
    Frame { origin: p.origin, x_axis: p.ref_direction, y_axis: p.y() }
}

/// Knots repeated by their multiplicities, for a spline of `count` points and `degree`.
fn full_knots(knots: &[f64], mults: &[usize], count: usize, degree: usize) -> R<Vec<f64>> {
    if !(1..=MAX_SPLINE_DEGREE).contains(&degree) {
        return Err(unsupported(format!("a B-spline of degree {degree}")));
    }
    if !(2..=MAX_SPLINE_POINTS).contains(&count) {
        return Err(unsupported(format!("a B-spline with {count} control points")));
    }
    if knots.len() != mults.len() {
        return Err("B-spline knots and multiplicities differ in number".into());
    }
    let total = mults.iter().try_fold(0usize, |a, m| a.checked_add(*m)).ok_or("B-spline knot count")?;
    if total != count + degree + 1 {
        return Err(format!("B-spline with {total} knots for {count} points of degree {degree}"));
    }
    let mut v = Vec::with_capacity(total);
    for (k, m) in knots.iter().zip(mults) {
        v.extend(std::iter::repeat_n(*k, *m));
    }
    Ok(v)
}

/// A B-spline curve as the record holds it: clamped ([`spline_curve`]), its parameter rescaled
/// where the file's cannot resolve its edges ([`resolvable`]).
fn map_bspline_curve(b: &BSplineCurve) -> R<BCurve> {
    let knots = full_knots(&b.knots, &b.multiplicities, b.points.len(), b.degree)?;
    resolvable(spline_curve(b.degree, knots, &b.points, b.weights.as_deref())?)
}

/// The kernel's knot resolution, `SM_EFF_ZERO` (absolute): two knots no farther apart than it
/// are one knot (`nurbs::nurbs_crv::get_knots`, the B-spline check's knot count).
const KNOT_RESOLUTION: f64 = 1e-12;

/// The shortest edge the kernel keeps: it takes an edge shorter than half its tolerance for no
/// edge, and no record's tolerance is below [`MIN_TOLERANCE`].
const SHORTEST_EDGE: f64 = 0.5 * MIN_TOLERANCE;

/// The resolution of [`project`]'s parameters at `t`: its search stops once its bracket is no
/// wider than `1e-15 (1 + |t|)`, and gives the bracket's middle.
fn projection_resolution(t: f64) -> f64 {
    0.5e-15 * (1.0 + t.abs())
}

/// A product of nonnegative factors divided by positive factors, with powers of two
/// carried separately. In particular, a short span times a tiny common weight must
/// not underflow before the common weight has cancelled.
fn positive_product_ratio(numerator: [f64; 3], denominator: [f64; 2]) -> f64 {
    fn split(mut x: f64) -> (f64, i32) {
        let mut adjustment = 0;
        if x < f64::MIN_POSITIVE {
            x *= 18_014_398_509_481_984.0; // 2^54, exact even for subnormals
            adjustment = -54;
        }
        let bits = x.to_bits();
        let exponent = ((bits >> 52) & 0x7ff) as i32 - 1023 + adjustment;
        (f64::from_bits((bits & ((1_u64 << 52) - 1)) | (1023_u64 << 52)), exponent)
    }
    if numerator.contains(&0.0) {
        return 0.0;
    }
    if numerator.iter().chain(denominator.iter()).any(|x| !x.is_finite() || *x <= 0.0) {
        return f64::INFINITY;
    }
    let (mut m, mut e) = (1.0, 0);
    for x in numerator {
        let (part, exponent) = split(x);
        m *= part;
        e += exponent;
    }
    for x in denominator {
        let (part, exponent) = split(x);
        m /= part;
        e -= exponent;
    }
    while m >= 2.0 {
        m *= 0.5;
        e += 1;
    }
    while m < 1.0 {
        m *= 2.0;
        e -= 1;
    }
    if e > 1023 {
        f64::INFINITY
    } else if e < -1074 {
        f64::from_bits(1)
    } else if e < -1022 {
        m * f64::from_bits(1_u64 << (e + 1074))
    } else {
        m * f64::from_bits(((e + 1023) as u64) << 52)
    }
}

/// Spline `curve` on a parameter that resolves every edge the kernel keeps on it, the same curve
/// point for point.
///
/// An edge on the curve at least [`SHORTEST_EDGE`] long spans at least that length over the
/// curve's greatest speed, `S`, in parameter; the reader finds its ends to
/// [`projection_resolution`] each. The file's parameter is kept when that interval, so found,
/// is longer than the kernel's [`KNOT_RESOLUTION`] for every such edge:
/// `SHORTEST_EDGE / S - 2 projection_resolution(max |knot|) > KNOT_RESOLUTION`. Otherwise (Siemens
/// NX writes cubic Béziers on knots spanning 1.02e-7 for edges 20 mm long, `S` about 2e8, so an
/// edge of 1.3e-6 mm spans 6.5e-15) the trims of a short edge on it have their end knots taken
/// for one, the kernel's check fails the solid, and its mass properties have no trim to
/// integrate. Its knots are then mapped `t ↦ (t − c) 2^k`, with `2^k` the least power of two at or
/// above `S`, so that the curve runs no faster than one unit of length per unit of parameter
/// (as a line's edge runs over `[0, length]`): `c` is the first knot when every `t − c` is exact
/// (always when the first knot is 0, the usual case), else 0. Both steps are exact, so the knots
/// keep their order and multiplicities and the curve is the file's point for point. The new
/// domain is shorter than `2 S (b − a)`, `[a, b]` the file's domain: twice the length the curve
/// would have at its bound speed throughout. That is about twice the curve's length where the
/// bound is tight (a cubic whose control points are evenly spaced along a line, as NX's are,
/// runs at exactly `S`) and within the bound's own factor otherwise. With `c = 0` the knots also
/// reach no further from 0 than twice that (a `t − c` is inexact only where the first knot is
/// smaller than the domain's length).
///
/// `S` is bounded from the derivative's control points (Piegl and Tiller, The NURBS Book,
/// eqs. 3.4 and 4.8): a spline's derivative is `Σ N_{i,p-1} p (P_{i+1} − P_i) / Δ_i` with
/// `Δ_i = t_{i+p+1} − t_{i+1}` (terms with `Δ_i = 0` vanish), so `|C'| ≤ max p |P_{i+1} − P_i| / Δ_i`;
/// a rational one's is `Σ N_{i,p-1} p (w_{i+1} (P_{i+1} − P_i) + (w_{i+1} − w_i) (P_i − C)) / (Δ_i W)`. For increasing
/// weights, rewrite the numerator as `w_i (P_{i+1} − P_i) + (w_{i+1} − w_i) (P_{i+1} − C)`; for
/// decreasing weights the displayed form already uses the lighter end. Term `i`
/// is nonzero only on the knot spans `j = i + 1 ..= i + p`, where `C` lies in the hull of
/// `P_{j-p} ..= P_j` and `W ≥ min w_{j-p ..= j}` (positive weights); both index ranges lie in
/// `i + 1 − p ..= i + p`, so `|C'| ≤ max p (min(w_i,w_{i+1}) |P_{i+1} − P_i| + |w_{i+1} − w_i| D_i) / (Δ_i m_i)`, with `D_i` the
/// diagonal of the box of `P_{i+1-p} ..= P_{i+p}` and `m_i` their least weight (local, so a long
/// rational curve's bound is not its whole extent over each span). Homogeneous coordinates are
/// enclosed in a local frame before measuring distances, including division rounding. The bound
/// is raised by 64 ε to cover rounding in the weights and each term. A curve whose bound is not finite is refused (only a file whose spans are far
/// below any rounding of its points gets one).
fn resolvable(curve: BCurve) -> R<BCurve> {
    use solidcore_nurbs::next_up;
    use solidcore_nurbs::plan::uv::{seam_displacement_upper, seam_norm_upper, seam_point_bounds};

    let (knots, points, homogeneous): (&[f64], Vec<Vec3>, Option<&[[f64; 4]]>) = match &curve {
        BCurve::Spline { knots, points } => (knots, points.iter().map(|p| v3(*p)).collect(), None),
        BCurve::RationalSpline { knots, homogeneous } => {
            (knots, homogeneous.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect(), Some(homogeneous))
        }
        _ => return Ok(curve),
    };
    let n = points.len();
    let Some(degree) = knots.len().checked_sub(n + 1) else { return Ok(curve) };
    let p = degree as f64;
    // The rational bound's `D_i` and `min w` over the points `i + 1 − p ..= i + p` (weights
    // are positive, `check_values`).
    let spread = |h: &[[f64; 4]], i: usize| -> Option<(f64, f64)> {
        let (from, to) = ((i + 1).saturating_sub(degree), (i + degree).min(n.saturating_sub(1)));
        let (near, origin) = (h.get(from..=to)?, points.get(from)?);
        let origin = [origin.x, origin.y, origin.z];
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for &q in near {
            for (k, [a, b]) in seam_point_bounds(q, origin)?.into_iter().enumerate() {
                if let (Some(l), Some(h)) = (lo.get_mut(k), hi.get_mut(k)) {
                    (*l, *h) = (l.min(a), h.max(b));
                }
            }
        }
        let least = near.iter().map(|q| q[3]).fold(f64::INFINITY, f64::min);
        Some((seam_norm_upper(hi.into_iter().zip(lo).map(|(h, l)| next_up(h - l))), least))
    };
    let mut speed: f64 = 0.0;
    for (i, pair) in points.windows(2).enumerate() {
        let (Some(t0), Some(t1)) = (knots.get(i + 1), knots.get(i + degree + 1)) else { continue };
        let span = t1 - t0;
        if !(span > 0.0) {
            continue;
        }
        let (Some(a), Some(b)) = (pair.first(), pair.last()) else { continue };
        let term = match homogeneous {
            None => p * b.dist(*a) / span,
            Some(h) => {
                let (Some(&ha), Some(&hb), Some((d, least))) = (h.get(i), h.get(i + 1), spread(h, i)) else {
                    return Err("a rational B-spline has unbounded control coordinates".into());
                };
                let Some(distance) = seam_displacement_upper(ha, hb, [a.x, a.y, a.z]) else {
                    return Err("a rational B-spline has unbounded control coordinates".into());
                };
                positive_product_ratio([p, ha[3].min(hb[3]), distance], [least, span])
                    + positive_product_ratio([p, (hb[3] - ha[3]).abs(), d], [least, span])
            }
        };
        speed = speed.max(term);
    }
    let speed = speed * (1.0 + 64.0 * f64::EPSILON);
    if !speed.is_finite() {
        return Err("a B-spline curve too fast in its own parameter to rescale".into());
    }
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else { return Ok(curve) };
    let largest = first.abs().max(last.abs());
    if SHORTEST_EDGE / speed - 2.0 * projection_resolution(largest) > KNOT_RESOLUTION {
        return Ok(curve);
    }
    // The least power of two at or above the speed (at least 2^16 here, as the test above failed).
    let mut scale = 1.0_f64;
    while scale < speed {
        scale *= 2.0;
    }
    // `t − c` exact for every knot (Knuth's two-sum: its rounding error is exactly zero).
    let exact = |t: f64| {
        let d = t - first;
        let back = d - t;
        (t - (d - back)) + (-first - back) == 0.0
    };
    let c = if knots.iter().all(|t| exact(*t)) { first } else { 0.0 };
    let knots: Vec<f64> = knots.iter().map(|t| (t - c) * scale).collect();
    if knots.iter().any(|t| !t.is_finite()) {
        return Err("a B-spline curve too fast in its own parameter to rescale".into());
    }
    Ok(match curve {
        BCurve::Spline { points, .. } => BCurve::Spline { knots, points },
        BCurve::RationalSpline { homogeneous, .. } => BCurve::RationalSpline { knots, homogeneous },
        other => other,
    })
}

fn map_bspline_surface(b: &BSplineSurface) -> R<BSurface> {
    let nu = b.points.len();
    let nv = b.points.first().map_or(0, Vec::len);
    let u_knots = full_knots(&b.u_knots, &b.u_multiplicities, nu, b.u_degree)?;
    let v_knots = full_knots(&b.v_knots, &b.v_multiplicities, nv, b.v_degree)?;
    spline_surface([b.u_degree, b.v_degree], [u_knots, v_knots], &b.points, b.weights.as_deref())
}

/// A spline surface whose first and last control lines along one parameter are the same to
/// within `tol` (mm) but not exactly (a file that closes a surface on itself to its own
/// uncertainty, not to the last digit), with those two lines made one. The
/// outward-rounded displacement bound includes the control points and weights. A face on
/// the repaired surface reads as on any
/// closed surface (a seam where its loops wind round it, its pcurves on one side of where the
/// surface starts). A ring meets itself along both, and each is closed so (#38635). Only where
/// the knots are clamped at both ends of that parameter (elsewhere the end lines are not the
/// surface's ends), and only where the surface moves by at most `tol` in all, weights included.
/// Along a parameter the surface is no wider than a few `tol` across it is left as it is; `None`
/// where that leaves nothing to close. Ends no farther apart than rounding ([`EFF_ZERO`]) are one
/// for every reader of the surface. Between that and a billionth of its size only some take it as
/// closed (`SurfaceEval` does, the kernel's trims do not, and a trim across the seam came out
/// running back round the ring), so those are made one as well.
pub(crate) fn closed_within(s: &BSurface, tol: f64) -> Option<BSurface> {
    let u = close_spline_in(s, tol, 0, None, EFF_ZERO);
    let v = close_spline_in(s, tol, 1, None, EFF_ZERO);
    match (u, v) {
        (Some((first, by_u)), Some(_)) => {
            // The four corners change twice. Bound the second repair on the
            // actual intermediate surface and charge both to one tolerance.
            let (both, by_v) = close_spline_in(&first, tol, 1, None, EFF_ZERO)?;
            (solidcore_nurbs::next_up(by_u + by_v) <= tol).then_some(both)
        }
        (Some((one, _)), None) | (None, Some((one, _))) => Some(one),
        _ => None,
    }
}

/// The single-direction repair for a surface the evaluator does not already wrap.
pub(crate) fn closed_one_way(s: &BSurface, tol: f64) -> Option<BSurface> {
    let (d, repaired) = match (close_spline_in(s, tol, 0, None, 0.), close_spline_in(s, tol, 1, None, 0.)) {
        (Some((one, _)), None) => (0, one),
        (None, Some((one, _))) => (1, one),
        _ => return None,
    };
    SurfaceEval::new(s).ok()?.domain().period.get(d)?.is_none().then_some(repaired)
}

/// A known seam may also use the weight-ratio check when its repair exceeds file tolerance.
pub(crate) fn close_spline_within(s: &BSurface, tol: f64, seam: (usize, bool)) -> Option<(BSurface, f64)> {
    close_spline_in(s, tol, seam.0, Some(seam.1), 0.)
}

/// Return the repaired patch and a conservative bound on its displacement in millimetres.
fn close_spline_in(s: &BSurface, tol: f64, d: usize, known: Option<bool>, apart: f64) -> Option<(BSurface, f64)> {
    use solidcore_nurbs::next_up;
    use solidcore_nurbs::plan::uv::{seam_displacement_upper, seam_norm_upper, seam_point_bounds};

    let (u_knots, v_knots, rows, rational): (&Vec<f64>, &Vec<f64>, Vec<Vec<[f64; 4]>>, bool) = match s {
        BSurface::Spline { u_knots, v_knots, points } => {
            (u_knots, v_knots, points.iter().map(|r| r.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()).collect(), false)
        }
        BSurface::RationalSpline { u_knots, v_knots, homogeneous } => (u_knots, v_knots, homogeneous.clone(), true),
        _ => return None,
    };
    let point = |h: &[f64; 4]| (h[3] > 0.0).then(|| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]));
    // The end control lines are the surface's ends only where its knots are clamped there
    // (each end knot repeated degree + 1 times).
    let clamped = |knots: &[f64], count: usize| -> bool {
        let Some(p) = knots.len().checked_sub(count + 1) else { return false };
        let (Some(head), Some(tail)) = (knots.get(..=p), knots.get(knots.len() - 1 - p..)) else { return false };
        head.windows(2).all(|w| w.first() == w.last()) && tail.windows(2).all(|w| w.first() == w.last())
    };
    let counts = [rows.len(), rows.first().map_or(0, Vec::len)];
    let ends_clamped = [clamped(u_knots, counts[0]), clamped(v_knots, counts[1])];
    // The diagonal encloses the net's diameter. Use a local origin so a far-away placement
    // does not inflate the rounding of the box widths.
    let origin = point(rows.iter().flatten().next()?)?;
    let origin = [origin.x, origin.y, origin.z];
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for &p in rows.iter().flatten() {
        for ((l, h), [a, b]) in lo.iter_mut().zip(&mut hi).zip(seam_point_bounds(p, origin)?) {
            *l = l.min(a);
            *h = h.max(b);
        }
    }
    let size = seam_norm_upper(hi.into_iter().zip(lo).map(|(high, low)| next_up(high - low)));
    let least_weight = rows.iter().flatten().map(|h| h[3]).fold(f64::INFINITY, f64::min);
    let columns;
    let net = if d == 0 {
        &rows
    } else {
        columns = transposed(&rows);
        &columns
    };
    let (a, mid, b) = (net.first()?, net.get(net.len() / 2)?, net.last()?);
    let compatible = known == Some(true);
    let mean = |x: &[f64; 4], y: &[f64; 4]| [0.5 * (x[0] + y[0]), 0.5 * (x[1] + y[1]), 0.5 * (x[2] + y[2]), 0.5 * (x[3] + y[3])];
    if a.len() != b.len() || a.is_empty() || !ends_clamped.get(d).copied().unwrap_or(false) {
        return None;
    }
    // For a known seam, average at a common homogeneous scale, then put each row
    // back at its own scale. A row's scale matters to the surface away from the seam.
    // On a pole-to-pole seam with compatible weights, use the interior controls
    // for the scale. A rounding error in a pole weight must not rescale the
    // entire meridian. A line with no interior controls cannot span a whole face.
    let weight_scale = |line: &[[f64; 4]]| line.iter().map(|h| h[3]).fold(0.0_f64, f64::max);
    let pole_seam = compatible && a.len() > 2;
    let scale = if pole_seam {
        weight_scale(b.get(1..b.len() - 1)?) / weight_scale(a.get(1..a.len() - 1)?)
    } else if known.is_some() {
        weight_scale(b) / weight_scale(a)
    } else {
        1.0
    };
    if !(scale > 0.0 && scale.is_finite()) {
        return None;
    }
    // A product of two rational curves has proportional weight rows.
    // Preserve a matching meridian at its original homogeneous scale when
    // the two scales agree to the reader's weight tolerance. A distinct
    // scale belongs to the surface and must survive closing the seam.
    let interior = || net.iter().skip(1).take(net.len().saturating_sub(2));
    let proportional = |line: &[[f64; 4]], other: &[[f64; 4]]| {
        let (w, v) = (weight_scale(line), weight_scale(other));
        line.iter().zip(other).all(|(p, q)| {
            let (x, y) = (p[3] / w, q[3] / v);
            x > 0.0 && y > 0.0 && (x - y).abs() <= 4.0 * f64::EPSILON * x.max(y)
        })
    };
    let matches_profile = |line: &[[f64; 4]]| interior().all(|other| proportional(line, other));
    // A translated meridian also moves its poles. Compare both with the
    // collapsed sides so reversing the parameter keeps the same meridian.
    let pole_gap = |line: &[[f64; 4]]| -> Option<f64> {
        let mut gap = 0.0_f64;
        for other in interior() {
            gap = gap.max(point(line.first()?)?.dist(point(other.first()?)?)).max(point(line.last()?)?.dist(point(other.last()?)?));
        }
        Some(gap)
    };
    // Disjoint weight errors can spoil both profiles. Only combine controls
    // at coincident positions, using a shared weight to set the scale.
    let combined = || {
        let k = a.iter().zip(b).position(|(x, y)| x[3] == y[3])?;
        let factor = a.get(k)?[3] / mid.get(k)?[3];
        let mut line = Vec::new();
        for ((x, y), m) in a.iter().zip(b).zip(mid) {
            let (p, q) = (point(x)?, point(y)?);
            if p.dist(q) > 4.0 * f64::EPSILON * p.len().max(q.len()) {
                return None;
            }
            let target = m[3] * factor;
            line.push(if (y[3] - target).abs() < (x[3] - target).abs() { *y } else { *x });
        }
        matches_profile(&line).then_some(line)
    };
    let displacement = |moved: f64, weights: f64| next_up(moved + if weights == 0.0 { 0.0 } else { next_up(weights * size) });
    // One line for both ends, with the weights of `scaled`. Where the ends lie apart, a surface
    // smooth across its seam has the seam's control in line with the two beside it: that end is
    // kept if it is so and the other is not, else both move half way.
    let joined = |scaled: &[[f64; 4]]| -> Option<Vec<[f64; 4]>> {
        let (after, before) = (net.get(1)?, net.get(net.len().checked_sub(2)?)?);
        let line = a.iter().zip(b).zip(scaled).zip(after.iter().zip(before)).map(|(((x, y), own), (u, v))| {
            let (p, q, w) = (point(x)?, point(y)?, own[3]);
            let gap = p.dist(q);
            if gap <= 4.0 * f64::EPSILON * p.len().max(q.len()) {
                return Some(*own);
            }
            let (u, along) = (point(u)?, point(v)? - point(u)?);
            let in_line = |p: Vec3| (p - u).cross(along).len() <= 0.1 * gap * along.len();
            let to = match (in_line(p), in_line(q)) {
                (true, false) => p,
                (false, true) => q,
                _ => (p + q) * 0.5,
            };
            Some([to.x * w, to.y * w, to.z * w, w])
        });
        line.collect()
    };
    // A straight seam has no interior control to anchor its weight scale.
    // Keep the weights of the end whose ratio matches a strict majority of the
    // interior rows, so one noisy interior row cannot veto the clean end.
    // If both ends are noisy, require a common interior ratio and a unique
    // pair of interior weights bracketed by the two ends, or none bracketed:
    // then that ratio at the ends' mean scale.
    let straight = || {
        let supported = |line: &[[f64; 4]]| interior().filter(|row| proportional(line, row)).count() > interior().len() / 2;
        let line = match (supported(a), supported(b)) {
            (true, false) => joined(a)?,
            (false, true) => joined(b)?,
            (false, false) if matches_profile(mid) => {
                let mut candidates =
                    interior().filter(|row| a.iter().zip(b).zip(*row).all(|((x, y), w)| x[3].min(y[3]) <= w[3] && w[3] <= x[3].max(y[3])));
                let first = candidates.next();
                if first.is_some_and(|profile| candidates.any(|row| row.iter().zip(profile).any(|(p, q)| p[3] != q[3]))) {
                    return None;
                }
                let factor = match first {
                    Some(_) => 1.0,
                    None => a.iter().zip(b).zip(mid).map(|((x, y), m)| 0.5 * (x[3] + y[3]) / m[3]).sum::<f64>() / a.len() as f64,
                };
                let mut line = Vec::new();
                for ((x, y), w) in a.iter().zip(b).zip(first.unwrap_or(mid)) {
                    let (p, w) = (point(&mean(x, y))?, w[3] * factor);
                    line.push([p.x * w, p.y * w, p.z * w, w]);
                }
                line
            }
            _ => return None,
        };
        let (mut moved, mut weights) = (0.0_f64, 0.0_f64);
        for (old, new) in a.iter().zip(&line).chain(b.iter().zip(&line)) {
            let p = point(old)?;
            moved = moved.max(seam_displacement_upper(*old, *new, [p.x, p.y, p.z])?);
            weights = weights.max(next_up(next_up((old[3] - new[3]).abs()) / new[3]));
        }
        (displacement(moved, weights) <= tol).then_some(line)
    };
    // Even a small common factor is evidence of a distinct row scale.
    let copy = if a.len() == 2 && !proportional(a, b) {
        straight()
    } else if pole_seam && (scale == 1. || ((scale - 1.).abs() <= 1e-9 && !proportional(a, b))) {
        match (matches_profile(a), matches_profile(b)) {
            (true, true) if pole_gap(b)? < pole_gap(a)? => Some(b.clone()),
            (true, _) => Some(a.clone()),
            (false, true) => Some(b.clone()),
            (false, false) => combined(),
        }
    } else {
        None
    };
    let (mut gap, mut moved, mut width, mut weights) = (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
    let mut positions_differ = false;
    let mut first = Vec::new();
    let mut last = Vec::new();
    for (i, ((x, y), m)) in a.iter().zip(b).zip(mid).enumerate() {
        let (p, q, r) = (point(x)?, point(y)?, point(m)?);
        let pole = pole_seam && (i == 0 || i + 1 == a.len());
        let (left, right) = match &copy {
            Some(line) => (*line.get(i)?, *line.get(i)?),
            None => {
                let left = if pole { *x } else { mean(x, &y.map(|v| v / scale)) };
                (left, left.map(|v| v * scale))
            }
        };
        if !left.iter().chain(&right).all(|v| v.is_finite()) {
            return None;
        }
        // Outward rounding can give a positive bound even for identical
        // Cartesian controls. It limits a repair, never requests one.
        positions_differ |= p.dist(q) > apart;
        // Unit weights need no projection. Keep the inclusive comparison
        // for Cartesian gaps exactly equal to the file uncertainty.
        gap = gap.max(if x[3] == 1. && y[3] == 1. { p.dist(q) } else { seam_displacement_upper(*x, *y, [p.x, p.y, p.z])? });
        moved = moved.max(seam_displacement_upper(*x, left, [p.x, p.y, p.z])?).max(seam_displacement_upper(*y, right, [q.x, q.y, q.z])?);
        width = width.max(p.dist(r));
        for (old, new) in [(x[3], left[3]), (y[3], right[3])] {
            let change = (old - new).abs();
            if change > 0.0 {
                // Bound each changed weight against its own denominator:
                // sum N_i |dw_i| / sum N_i w'_i <= max_i |dw_i| / w'_i.
                let denominator = if copy.is_some() { new } else { least_weight.min(new) };
                weights = weights.max(next_up(next_up(change) / denominator));
            }
        }
        first.push(left);
        last.push(right);
    }
    // Keeping the old points, changing the weights shifts their convex blend by at
    // most the relative weight change times the net's diameter. Then moving the
    // points contributes at most the largest point displacement. The stored minimum
    // is exact, while the weight differences and the arithmetic round outward here.
    let movement = displacement(moved, weights);
    // Even at identical Cartesian controls, nonproportional weights change
    // the boundary curve. An explicit seam edge needs the two curves to agree.
    let weights_differ = weights > 0.0 && (known.is_some() || !proportional(a, b));
    let bounded = (positions_differ || weights_differ) && width > 10.0 * tol && movement <= tol;
    if !(gap <= tol && movement.is_finite() && (bounded || compatible)) {
        return None;
    }
    let mut rows = rows;
    if d == 0 {
        *rows.first_mut()? = first;
        *rows.last_mut()? = last;
    } else {
        for ((row, a), b) in rows.iter_mut().zip(first).zip(last) {
            *row.first_mut()? = a;
            *row.last_mut()? = b;
        }
    }
    let (u_knots, v_knots) = (u_knots.clone(), v_knots.clone());
    let surface = if rational {
        BSurface::RationalSpline { u_knots, v_knots, homogeneous: rows }
    } else {
        BSurface::Spline { u_knots, v_knots, points: rows.iter().map(|r| r.iter().map(|h| [h[0], h[1], h[2]]).collect()).collect() }
    };
    Some((surface, movement))
}

/// The angle (degrees) past which the kernel's check takes a control polygon's step as turning
/// back on the one before it (its B-spline surface test 5, "NonMonotonic CPts").
const TURNS_BACK_DEGREES: f64 = 170.0;

/// A step no longer than this times its two points' magnitudes is within their rounding, as the
/// kernel's check bounds it: `2u + gamma_3`, `u` half the machine epsilon, `gamma_3 = 3u / (1 - 3u)`.
const ROUNDING: f64 = f64::EPSILON + 3.0 * (0.5 * f64::EPSILON) / (1.0 - 3.0 * (0.5 * f64::EPSILON));

/// Whether `step` (with cached length `step_len`) turns back more than `cos_back` against the
/// preceding non-rounding step `prev`.
fn turns_back(prev: Vec3, step: Vec3, step_len: f64, cos_back: f64) -> bool {
    let origin = Vec3::new(0.0, 0.0, 0.0);
    (prev.x * step.x + prev.y * step.y + prev.z * step.z) < cos_back * prev.dist(origin) * step_len
}

/// Index pair `(from, k)` of the first step `k..=k + 1` with `k >= min_k` that turns back
/// against the preceding non-rounding step ending at `from`, plus `(prev_len, step_len,
/// has_prior_step)` describing whether a non-rounding step preceded that segment.
fn step_turns_back_from(line: &[[f64; 4]], min_k: usize) -> Option<(usize, usize, f64, f64, bool)> {
    let point = |h: &[f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    let cos_back = det::cos(TURNS_BACK_DEGREES.to_radians());
    let origin = Vec3::new(0.0, 0.0, 0.0);
    let last = line.len().saturating_sub(1);
    let mut before: Option<(Vec3, usize)> = None;
    let mut prior_steps = 0usize;
    for k in 0..last {
        let (Some(a), Some(b)) = (line.get(k).map(point), line.get(k + 1).map(point)) else {
            break;
        };
        let step = Vec3::new(b.x - a.x, b.y - a.y, b.z - a.z);
        let length = step.dist(origin);
        if length <= ROUNDING * (a.dist(origin) + b.dist(origin)) {
            continue;
        }
        if k >= min_k
            && let Some((d, from)) = before.filter(|(d, _)| turns_back(*d, step, length, cos_back))
        {
            return Some((from, k, d.dist(origin), length, prior_steps > 1));
        }
        before = Some((step, k + 1));
        prior_steps += 1;
    }
    None
}

/// A line of homogeneous control points with its steps that turn back on themselves by no more
/// than `tol` (mm) taken out, `original` being the line as the file wrote it. A step turns back
/// when it points more than [`TURNS_BACK_DEGREES`] away from the last step before it that has a
/// length (more than the rounding of its points). Such a step no longer than `tol`, and shorter
/// than the step it turns back on, is a wiggle of the file's, not a shape:
///
/// - inside the line, its inner end is moved onto its start;
/// - where it reaches the line's last point (which the curve or surface passes through, as it
///   does its first), the end is kept and the run back to it is the wiggle: every point from the
///   end of the last forward step to the one before the last is moved onto the last.
///
/// At the line's first point the wiggle is the step before: a run out of the first point, no
/// longer than `tol`, that the step after it turns back on and carries past the first point by
/// more than the run. The first point is kept and the run is turned the way the line goes, each
/// of its points moved to its mirror image through the first point. The steps keep their lengths,
/// so the curve or surface keeps its speed at its start and leaves it the way it goes on, without
/// turning. Moved onto the first point, the run would stop it there: a zero-speed end, which the
/// kernel's check takes as a vanishing radius of curvature (its tests 13 and 14) wherever the
/// faces at that end are not tangent. A point of the run moves by twice its distance from the
/// first point.
///
/// Each point keeps its weight, and a move is made only when it leaves the point within `tol` of
/// where `original` has it. With positive weights every point of the curve or surface is a convex
/// combination of its control points, so it moves by at most `tol`, however many passes moved
/// its points. A line with a weight that is not positive, or not the length of `original`, is left
/// as it is.
fn unfold_line(line: &mut [[f64; 4]], original: &[[f64; 4]], tol: f64) {
    if line.len() != original.len() || !line.iter().chain(original).all(|h| h[3] > 0.0 && h.iter().all(|x| x.is_finite())) {
        return;
    }
    let point = |h: &[f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    let within = |i: usize, p: Vec3| original.get(i).map(point).is_some_and(|o| o.dist(p) <= tol);
    let cos_back = det::cos(TURNS_BACK_DEGREES.to_radians());
    let origin = Vec3::new(0.0, 0.0, 0.0);
    let last = line.len().saturating_sub(1);
    // The last step that had a direction, and the point it ended at.
    let mut before: Option<(Vec3, usize)> = None;
    // No step with a direction has turned back yet: the line is on its run out of its first point.
    let mut running_out = true;
    for k in 0..last {
        let (Some(a), Some(b)) = (line.get(k).map(point), line.get(k + 1).map(point)) else { break };
        let step = Vec3::new(b.x - a.x, b.y - a.y, b.z - a.z);
        let length = step.dist(origin);
        // A step within the rounding of its two points carries no direction, as the check takes
        // it (`step_within_rounding`: 2u and gamma_3 of their magnitudes): a pole row one ulp
        // apart, or a rational form's points divided by their weights, is no step.
        if length <= ROUNDING * (a.dist(origin) + b.dist(origin)) {
            continue;
        }
        let back = before.filter(|(d, _)| turns_back(*d, step, length, cos_back));
        // Back on the step before it, and shorter than that step: a wiggle on the way, not the
        // polygon running back (a curve that turns round, or one written back and forth).
        let turn = back.filter(|(d, _)| length <= tol && length < d.dist(origin));
        if let Some((_, from)) = turn {
            // The points that move, and where to.
            let (run, onto) = if k + 1 < last { (k + 1..=k + 1, a) } else { (from..=k, b) };
            if run.clone().all(|i| within(i, onto)) {
                for i in run {
                    if let Some(h) = line.get_mut(i) {
                        let w = h[3];
                        *h = [onto.x * w, onto.y * w, onto.z * w, w];
                    }
                }
                continue;
            }
        }
        // Back past the first point, farther than the run out of it went: the run is the
        // wiggle, and is turned the way the line goes.
        if let (true, Some(_), Some(first)) = (running_out, back, line.first().map(point)) {
            let run = first.dist(a);
            let mirror = |p: Vec3| Vec3::new(2.0 * first.x - p.x, 2.0 * first.y - p.y, 2.0 * first.z - p.z);
            let run_points: Vec<Vec3> = (1..=k).filter_map(|i| line.get(i).map(point)).collect();
            if run <= tol && first.dist(b) > run && run_points.len() == k && run_points.iter().zip(1..).all(|(&p, i)| within(i, mirror(p))) {
                for (p, i) in run_points.into_iter().zip(1..) {
                    if let Some(h) = line.get_mut(i) {
                        let (m, w) = (mirror(p), h[3]);
                        *h = [m.x * w, m.y * w, m.z * w, w];
                    }
                }
                let tip = mirror(a);
                before = Some((Vec3::new(b.x - tip.x, b.y - tip.y, b.z - tip.z), k + 1));
                running_out = false;
                continue;
            }
        }
        running_out &= back.is_none();
        before = Some((step, k + 1));
    }

    // Any remaining local spike or zigzag within `tol` (such as an equal-length out-and-back or
    // multi-point oscillation whose returning step exceeds the prior step) is straightened along
    // the shortest bracket `[lo, hi]` whose chord keeps every moved point within `tol` of
    // `original` while keeping both endpoints of the bracket fixed.
    const MAX_BRACKET_WIDTH: usize = 32;
    const MAX_BRACKET_CHECKS: usize = 512;
    let mut patch: Vec<[f64; 4]> = Vec::new();
    let mut checks = 0usize;
    let mut min_k = 0;
    while checks < MAX_BRACKET_CHECKS
        && let Some((from, k, prev_len, step_len, has_prior)) = step_turns_back_from(line, min_k)
    {
        // Preserve the first-step run-out policy when the very first non-zero step runs out of
        // the start point and the next step turns back past it by no more than that run.
        if !has_prior && step_len > prev_len {
            min_k = k + 1;
            continue;
        }
        let mut solved = false;
        let lo_init = from.saturating_sub(1);
        let hi_init = k + 1;
        let min_w = hi_init - lo_init;
        let max_w = last.min(MAX_BRACKET_WIDTH);
        for w in min_w..=max_w {
            let lo_min = (k + 1).saturating_sub(w);
            let lo_max = lo_init.min(last.saturating_sub(w));
            for lo in (lo_min..=lo_max).rev() {
                if checks >= MAX_BRACKET_CHECKS {
                    break;
                }
                checks += 1;
                let hi = lo + w;
                let (Some(p_lo), Some(p_hi)) = (line.get(lo).map(point), line.get(hi).map(point)) else {
                    continue;
                };
                let span_round = w as f64 * 4.0 * ROUNDING * (p_lo.dist(origin) + p_hi.dist(origin));
                let collapsed = p_lo.dist(p_hi) <= span_round;
                patch.clear();
                let mut ok = true;
                for i in (lo + 1)..hi {
                    let q = if collapsed {
                        p_lo
                    } else {
                        let t = (i - lo) as f64 / w as f64;
                        Vec3::new(p_lo.x + t * (p_hi.x - p_lo.x), p_lo.y + t * (p_hi.y - p_lo.y), p_lo.z + t * (p_hi.z - p_lo.z))
                    };
                    if !within(i, q) {
                        ok = false;
                        break;
                    }
                    let Some(w_h) = line.get(i).map(|h| h[3]) else {
                        ok = false;
                        break;
                    };
                    let hx = q.x * w_h;
                    let hy = q.y * w_h;
                    let hz = q.z * w_h;
                    if !(hx.is_finite() && hy.is_finite() && hz.is_finite()) {
                        ok = false;
                        break;
                    }
                    patch.push([hx, hy, hz, w_h]);
                }
                if !ok {
                    continue;
                }
                let pt_at =
                    |idx: usize| -> Option<Vec3> { if idx > lo && idx < hi { patch.get(idx - lo - 1).map(point) } else { line.get(idx).map(point) } };
                // Find the last non-rounding step ending at or before `lo` without rescanning the full line.
                let mut prev_dir: Option<Vec3> = None;
                for idx in (0..lo).rev() {
                    let (Some(a), Some(b)) = (line.get(idx).map(point), line.get(idx + 1).map(point)) else {
                        break;
                    };
                    let step = Vec3::new(b.x - a.x, b.y - a.y, b.z - a.z);
                    let length = step.dist(origin);
                    if length > ROUNDING * (a.dist(origin) + b.dist(origin)) {
                        prev_dir = Some(step);
                        break;
                    }
                }
                let mut clears_bracket = true;
                let end_k = hi.min(last.saturating_sub(1));
                for idx in lo..=end_k {
                    let (Some(a), Some(b)) = (pt_at(idx), pt_at(idx + 1)) else {
                        clears_bracket = false;
                        break;
                    };
                    let step = Vec3::new(b.x - a.x, b.y - a.y, b.z - a.z);
                    let length = step.dist(origin);
                    if length <= ROUNDING * (a.dist(origin) + b.dist(origin)) {
                        continue;
                    }
                    if idx >= min_k
                        && let Some(d) = prev_dir
                        && turns_back(d, step, length, cos_back)
                    {
                        clears_bracket = false;
                        break;
                    }
                    prev_dir = Some(step);
                }
                if clears_bracket {
                    if let Some(dst) = line.get_mut((lo + 1)..hi) {
                        for (d, s) in dst.iter_mut().zip(&patch) {
                            *d = *s;
                        }
                    }
                    solved = true;
                    break;
                }
            }
            if solved || checks >= MAX_BRACKET_CHECKS {
                break;
            }
        }
        if !solved {
            min_k = k + 1;
        }
    }
}

/// How many of `line`'s points differ from `original`'s.
fn moved_points(line: &[[f64; 4]], original: &[[f64; 4]]) -> usize {
    line.iter().zip(original).filter(|(a, b)| a != b).count()
}

/// A spline surface whose control lines (each row and each column) turn back on themselves by
/// no more than `tol`, with those steps taken out ([`unfold_line`]), and how many control points
/// were moved; `None` when none was. Every move is bounded against the net as the file wrote it,
/// so a point a row and its column both move stays within `tol` of where it was.
pub(crate) fn unfolded_surface(s: &BSurface, tol: f64) -> Option<(BSurface, usize)> {
    let (u_knots, v_knots, original, rational): (&Vec<f64>, &Vec<f64>, Vec<Vec<[f64; 4]>>, bool) = match s {
        BSurface::Spline { u_knots, v_knots, points } => {
            (u_knots, v_knots, points.iter().map(|r| r.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()).collect(), false)
        }
        BSurface::RationalSpline { u_knots, v_knots, homogeneous } => (u_knots, v_knots, homogeneous.clone(), true),
        _ => return None,
    };
    let nv = original.first().map_or(0, Vec::len);
    if original.iter().any(|r| r.len() != nv) {
        return None;
    }
    let mut rows = original.clone();
    for (row, was) in rows.iter_mut().zip(&original) {
        unfold_line(row, was, tol);
    }
    for j in 0..nv {
        let mut column: Vec<[f64; 4]> = rows.iter().filter_map(|r| r.get(j).copied()).collect();
        let was: Vec<[f64; 4]> = original.iter().filter_map(|r| r.get(j).copied()).collect();
        unfold_line(&mut column, &was, tol);
        for (r, h) in rows.iter_mut().zip(column) {
            if let Some(slot) = r.get_mut(j) {
                *slot = h;
            }
        }
    }
    let moved: usize = rows.iter().zip(&original).map(|(r, o)| moved_points(r, o)).sum();
    if moved == 0 {
        return None;
    }
    let (u_knots, v_knots) = (u_knots.clone(), v_knots.clone());
    Some((
        if rational {
            BSurface::RationalSpline { u_knots, v_knots, homogeneous: rows }
        } else {
            BSurface::Spline { u_knots, v_knots, points: rows.iter().map(|r| r.iter().map(|h| [h[0], h[1], h[2]]).collect()).collect() }
        },
        moved,
    ))
}

/// Whether `c` is a B-spline (plain, or rational with positive weights) whose control points
/// all lie within `tol` (mm) of the line through its first and last, which lie more than `tol`
/// apart. Every point of such a curve is a convex combination of its control points, so the
/// curve lies within `tol` of that line: it is a straight line written as a spline.
pub(crate) fn straight_spline(c: &BCurve, tol: f64) -> bool {
    let Some(points) = control_points(c) else { return false };
    let (Some(&a), Some(&z)) = (points.first(), points.last()) else { return false };
    if !points.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return false;
    }
    let span = Vec3::new(z.x - a.x, z.y - a.y, z.z - a.z);
    let length = span.len();
    if !(length > tol) {
        return false;
    }
    points.iter().all(|p| {
        let off = Vec3::new(p.x - a.x, p.y - a.y, p.z - a.z).cross(span).len() / length;
        off <= tol
    })
}

/// The control points of a B-spline (plain, or rational with positive weights).
fn control_points(c: &BCurve) -> Option<Vec<Vec3>> {
    match c {
        BCurve::Spline { points, .. } => Some(points.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect()),
        BCurve::RationalSpline { homogeneous, .. } if homogeneous.iter().all(|h| h[3] > 0.0) => {
            Some(homogeneous.iter().map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])).collect())
        }
        _ => None,
    }
}

/// Whether `c` is a [`straight_spline`] whose piece on `interval`, the part the edge uses, steps back
/// along its line by more than `tol` (mm). The edge can then run past an end or over itself, and has
/// a point where it stops and turns round, which nothing can be cut along.
fn straight_spline_turns_back(c: &BCurve, interval: [f64; 2], tol: f64) -> bool {
    use solidcore_nurbs::spline::{HPoint, piece_steps_back};
    let (knots, ctrl): (_, Vec<HPoint>) = match c {
        BCurve::Spline { knots, points, .. } => (knots, points.iter().map(|&[x, y, z]| HPoint { x, y, z, w: 1.0 }).collect()),
        BCurve::RationalSpline { knots, homogeneous, .. } => (knots, homogeneous.iter().map(|&[x, y, z, w]| HPoint { x, y, z, w }).collect()),
        _ => return false,
    };
    let Some(degree) = knots.len().checked_sub(ctrl.len() + 1) else { return false };
    straight_spline(c, tol) && piece_steps_back(degree, knots, &ctrl, interval, tol)
}

/// A spline curve whose control polygon turns back on itself by no more than `tol`, with those
/// steps taken out ([`unfold_line`]), and how many control points were moved; `None` when none
/// was. Its ends stay where they are.
pub(crate) fn unfolded_curve(c: &BCurve, tol: f64) -> Option<(BCurve, usize)> {
    let (knots, original): (&Vec<f64>, Vec<[f64; 4]>) = match c {
        BCurve::Spline { knots, points } => (knots, points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()),
        BCurve::RationalSpline { knots, homogeneous } => (knots, homogeneous.clone()),
        _ => return None,
    };
    let mut line = original.clone();
    unfold_line(&mut line, &original, tol);
    let moved = moved_points(&line, &original);
    (moved > 0).then(|| {
        let knots = knots.clone();
        let curve = match c {
            BCurve::RationalSpline { .. } => BCurve::RationalSpline { knots, homogeneous: line },
            _ => BCurve::Spline { knots, points: line.iter().map(|h| [h[0], h[1], h[2]]).collect() },
        };
        (curve, moved)
    })
}

/// A spline surface with sides that collapse to a point to within `tol` (mm) but not exactly,
/// each such side made an exact pole, and how many sides were. A side is the control line at a
/// clamped end of the knots (elsewhere the end line is not the surface's boundary). It collapses
/// within `tol` of a point when every one of its control points does. That point, the pole,
/// is the vertex among `vertices` (the face's own) that lies nearest the farthest of them, when
/// it is within `tol` of all of them: the face's loop then reaches its pole at its vertex
/// exactly. Otherwise it is their centroid. The pole becomes every point of that line, each
/// keeping its weight. With positive weights every point of the surface is a convex combination
/// of its control points, so it moves by at most the farthest any of them moved: `tol` at most.
/// The side is then one point exactly, a pole the kernel takes as one, not a boundary only close
/// to singular.
///
/// A side is made a pole only where the surface narrows to it: some control line parallel to
/// the side has a point more than `10 tol` from that line's centroid. A surface no wider than
/// that anywhere (a sliver) is thin, not collapsed, and stays as it is. So does a side the
/// kernel already takes as a pole when every one of its points lies within `EFF_ZERO` of its
/// first point (the check's exact pole bound is at least `EFF_ZERO`), and a surface with a
/// weight that is not positive. `None` when no side is made a pole.
pub(crate) fn poles_within(s: &BSurface, tol: f64, vertices: &[Vec3]) -> Option<(BSurface, usize)> {
    let (u_knots, v_knots, mut rows, rational): (&Vec<f64>, &Vec<f64>, Vec<Vec<[f64; 4]>>, bool) = match s {
        BSurface::Spline { u_knots, v_knots, points } => {
            (u_knots, v_knots, points.iter().map(|r| r.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect()).collect(), false)
        }
        BSurface::RationalSpline { u_knots, v_knots, homogeneous } => (u_knots, v_knots, homogeneous.clone(), true),
        _ => return None,
    };
    if !(tol > 0.0 && tol.is_finite()) || !rows.iter().flatten().all(|h| h[3] > 0.0 && h.iter().all(|x| x.is_finite())) {
        return None;
    }
    let nu = rows.len();
    let nv = rows.first().map_or(0, Vec::len);
    if nu < 2 || nv < 2 || rows.iter().any(|r| r.len() != nv) {
        return None;
    }
    // Whether each end of `knots` (for `count` control points) is clamped: its knot repeated
    // degree + 1 times.
    let clamped = |knots: &[f64], count: usize| -> [bool; 2] {
        let Some(p) = knots.len().checked_sub(count + 1) else { return [false; 2] };
        let (Some(head), Some(tail)) = (knots.get(..=p), knots.len().checked_sub(p + 1).and_then(|at| knots.get(at..))) else {
            return [false; 2];
        };
        [head.windows(2).all(|w| w.first() == w.last()), tail.windows(2).all(|w| w.first() == w.last())]
    };
    let ends = [clamped(u_knots, nu), clamped(v_knots, nv)];
    let point = |h: &[f64; 4]| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    // The (row, column) of the `k`-th control point of a line: along v at row `i` (d = 0, a
    // side at an end of u), or along u at column `i` (d = 1).
    let at = |d: usize, i: usize, k: usize| if d == 0 { (i, k) } else { (k, i) };
    let line = |rows: &Vec<Vec<[f64; 4]>>, d: usize, i: usize| -> Vec<[f64; 4]> {
        let n = if d == 0 { nv } else { nu };
        (0..n)
            .filter_map(|k| {
                let (r, c) = at(d, i, k);
                rows.get(r).and_then(|row| row.get(c)).copied()
            })
            .collect()
    };
    // A line's centroid and the farthest of its points from it.
    let spread = |l: &[[f64; 4]]| -> (Vec3, f64) {
        let n = l.len().max(1) as f64;
        let sum = l.iter().map(point).fold(Vec3::new(0.0, 0.0, 0.0), |a, p| Vec3::new(a.x + p.x, a.y + p.y, a.z + p.z));
        let c = Vec3::new(sum.x / n, sum.y / n, sum.z / n);
        (c, l.iter().map(|h| point(h).dist(c)).fold(0.0, f64::max))
    };
    // The kernel's pole classifier, at no reach: whether a side is a pole already, its points
    // one to their rounding (as a sphere's rational pole rows are, read back from a file).
    let eval = SurfaceEval::new(s).ok()?;
    let range = eval.domain().range;
    let is_pole = |d: usize, end: usize| -> bool {
        let (Some(Some(across)), Some(Some(along))) = (range.get(d), range.get(1 - d)) else { return false };
        let at = if end == 0 { across.0 } else { across.1 };
        let mid = 0.5 * (along.0 + along.1);
        let uv = if d == 0 { [at, mid] } else { [mid, at] };
        eval.pole_within(uv, 0.0).is_ok_and(|flags| flags.get(1 - d).copied().unwrap_or(false))
    };
    let mut made = 0;
    for d in 0..2 {
        let n = if d == 0 { nu } else { nv };
        let width = (0..n).map(|i| spread(&line(&rows, d, i)).1).fold(0.0, f64::max);
        if width <= 10.0 * tol {
            continue;
        }
        for (end, i) in [(0, 0), (1, n - 1)] {
            if !ends.get(d).and_then(|e| e.get(end)).copied().unwrap_or(false) {
                continue;
            }
            let side = line(&rows, d, i);
            let Some(first) = side.first() else { continue };
            let first = point(first);
            // A side the kernel already takes as a pole stays where every point is within rounding
            // (`EFF_ZERO`) of the first point: the check's exact pole tolerance is at least this,
            // either through its clamped boundary check or its boundary length. Any side collapsed
            // further but not exactly is snapped below, which is the "tightened to exactly singular"
            // the check asks of it.
            if is_pole(d, end) && side.iter().all(|h| point(h).dist(first) <= EFF_ZERO) {
                continue;
            }
            let (centroid, _) = spread(&side);
            // The farthest of the side's control points from `p`.
            let farthest = |p: Vec3| side.iter().map(|h| point(h).dist(p)).fold(0.0, f64::max);
            let at_vertex = vertices.iter().map(|&v| (v, farthest(v))).min_by(|a, b| a.1.total_cmp(&b.1));
            let (c, far) = match at_vertex {
                Some((v, far)) if far <= tol => (v, far),
                _ => (centroid, farthest(centroid)),
            };
            if far > tol {
                continue;
            }
            for k in 0..side.len() {
                let (r, col) = at(d, i, k);
                if let Some(h) = rows.get_mut(r).and_then(|row| row.get_mut(col)) {
                    let w = h[3];
                    *h = if rational { [c.x * w, c.y * w, c.z * w, w] } else { [c.x, c.y, c.z, 1.0] };
                }
            }
            made += 1;
        }
    }
    if made == 0 {
        return None;
    }
    let (u_knots, v_knots) = (u_knots.clone(), v_knots.clone());
    let surface = if rational {
        BSurface::RationalSpline { u_knots, v_knots, homogeneous: rows }
    } else {
        BSurface::Spline { u_knots, v_knots, points: rows.iter().map(|r| r.iter().map(|h| [h[0], h[1], h[2]]).collect()).collect() }
    };
    Some((surface, made))
}

/// A CURVE_REPLICA's curve: the parent (under its SURFACE_CURVE and TRIMMED_CURVE wrappers)
/// moved by `t`, as the same kind of curve, with the parent's parameter. A mirroring operator
/// would turn a conic over, so it is not supported.
pub(crate) fn replicate(parent: &Curve, t: &Transform, depth: usize) -> R<Curve> {
    if depth > MAX_NESTING {
        return Err("curve replicas nested too deeply".into());
    }
    if !t.is_proper() {
        return Err(unsupported("a CURVE_REPLICA that mirrors"));
    }
    let place = |p: &Placement| Placement { origin: t.point(p.origin), axis: t.direction(p.axis), ref_direction: t.direction(p.ref_direction) };
    let k = t.scale;
    Ok(match parent {
        Curve::Line { origin, direction, magnitude } => {
            Curve::Line { origin: t.point(*origin), direction: t.direction(*direction), magnitude: magnitude * k }
        }
        Curve::Circle { position, radius } => Curve::Circle { position: place(position), radius: radius * k },
        Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => {
            Curve::Ellipse { position: place(position), semi_axis_1: semi_axis_1 * k, semi_axis_2: semi_axis_2 * k }
        }
        Curve::Hyperbola { position, semi_axis, semi_imag_axis } => {
            Curve::Hyperbola { position: place(position), semi_axis: semi_axis * k, semi_imag_axis: semi_imag_axis * k }
        }
        Curve::Parabola { position, focal_dist } => Curve::Parabola { position: place(position), focal_dist: focal_dist * k },
        Curve::BSpline(b) => {
            let mut moved = (**b).clone();
            moved.points = b.points.iter().map(|p| t.point(*p)).collect();
            Curve::BSpline(Box::new(moved))
        }
        Curve::Polyline(points) => Curve::Polyline(points.iter().map(|p| t.point(*p)).collect()),
        Curve::SurfaceCurve { curve_3d: inner, .. } | Curve::Trimmed { basis: inner, .. } => replicate(inner, t, depth + 1)?,
        Curve::Replica { parent, transform } => replicate(&replicate(parent, transform, depth + 1)?, t, depth + 1)?,
        Curve::OffsetCurve3d { .. } => return Err(unsupported("a CURVE_REPLICA of an OFFSET_CURVE_3D")),
    })
}

/// The EDGE_LOOPs of face entity `face` (an ADVANCED_FACE or FACE_SURFACE), bound by bound: the
/// loop, the uses it lists, and whether the bound keeps their direction.
fn face_loops<'a>(ex: &'a Exchange, face: &'a Entity) -> impl Iterator<Item = (u64, &'a [Param], bool)> {
    let bounds = face.params().get(1).and_then(Param::as_list).unwrap_or_default();
    bounds.iter().filter_map(Param::as_ref_id).filter_map(|bound| {
        let p = ex.get(bound)?.params();
        let id = p.get(1)?.as_ref_id()?;
        let uses = ex.get(id).filter(|l| l.name() == "EDGE_LOOP")?.params().get(1).and_then(Param::as_list);
        Some((id, uses.unwrap_or_default(), p.get(2).and_then(Param::as_bool).unwrap_or(true)))
    })
}

/// The entity a loop's use `item` is of, through nested ORIENTED_EDGEs and SEAM_EDGEs to the
/// EDGE_CURVE, and whether a loop that keeps its uses' direction where `forward` runs from its
/// start to its end.
fn edge_used(ex: &Exchange, item: u64, forward: bool) -> (u64, bool) {
    let (mut edge, mut along) = (item, forward);
    for _ in 0..=MAX_NESTING {
        let Some(o) = ex.get(edge).filter(|o| matches!(o.name(), "ORIENTED_EDGE" | "SEAM_EDGE")) else { break };
        let Some(inner) = o.params().get(3).and_then(Param::as_ref_id) else { break };
        edge = inner;
        along = along == o.params().get(4).and_then(Param::as_bool).unwrap_or(true);
    }
    (edge, along)
}

/// The entities each EDGE_LOOP of face entity `face` uses ([`edge_used`]), in loop order. A loop
/// that several bounds name is there once: a bound is a few bytes, and its loop may be long.
fn face_edge_loops(ex: &Exchange, face: &Entity) -> Vec<Vec<u64>> {
    let mut seen = HashSet::new();
    let loops = face_loops(ex, face).filter(|(id, ..)| seen.insert(*id));
    loops.map(|(_, uses, _)| uses.iter().filter_map(Param::as_ref_id).map(|u| edge_used(ex, u, true).0).collect()).collect()
}

/// How many uses the EDGE_LOOPs of `face` make of an edge, bound by bound, with none looked at.
fn face_use_count(ex: &Exchange, face: &Entity) -> usize {
    face_loops(ex, face).map(|(_, uses, _)| uses.len()).fold(0, usize::saturating_add)
}

/// Every use the EDGE_LOOPs of `face` make of an edge ([`edge_used`]). `None` past [`MAX_LOOP`],
/// counted before a loop is collected: [`Builder::bound`] refuses such a face as well.
fn face_edge_uses(ex: &Exchange, face: &Entity) -> Option<Vec<(u64, bool)>> {
    let mut out = Vec::new();
    for (_, uses, forward) in face_loops(ex, face) {
        if uses.len() > MAX_LOOP - out.len() {
            return None;
        }
        out.extend(uses.iter().filter_map(Param::as_ref_id).map(|u| edge_used(ex, u, forward)));
    }
    Some(out)
}

/// An edge on its schema curve.
#[derive(Debug)]
struct Mapped {
    curve: BCurve,
    interval: [f64; 2],
    /// The schema edge (interval min → max) runs from the STEP edge's start to its end.
    with_step: bool,
    /// The file's same_sense disagrees with the vertices' order on an open curve.
    sense_mismatch: bool,
}

fn angle_of(a: f64, b: f64) -> f64 {
    let t = det::atan2(b, a);
    if t < 0.0 { t + TAU } else { t }
}

/// The angle in [0, 2π) of the point of the ellipse `(r0 cos t, r1 sin t)` nearest the point
/// `(x, y)` of its plane: a vertex's parameter on it. On a circle that is the point's own angle.
/// On an ellipse the angle of the point scaled onto the circle (`atan2(y / r1, x / r0)`) is that
/// only for a point exactly on it: a point a file's rounding off a flat ellipse (radii 1000.95 and
/// 0.31 mm) is off it across its minor radius by a large part of that radius, and that angle put
/// such a vertex 5 to 8 mm along the curve from where it is. So the angle starts from the best of
/// the point's angle on the circle and the angles its two coordinates give alone (`acos(x / r0)`,
/// `asin(y / r1)`, either way round), and Newton's method on the distance's derivative finds the
/// nearest point, every step taken only where it brings the curve nearer.
fn ellipse_angle(x: f64, y: f64, [r0, r1]: [f64; 2]) -> f64 {
    let scaled = angle_of(x / r0, y / r1);
    if r0 == r1 || !(r0 > 0.0 && r1 > 0.0) || !x.is_finite() || !y.is_finite() {
        return scaled;
    }
    // Half the squared distance from the point at `t`, and its first and second derivatives.
    let dist = |t: f64| 0.5 * (det::powi(r0 * det::cos(t) - x, 2) + det::powi(r1 * det::sin(t) - y, 2));
    let slope = |t: f64| (r1 * r1 - r0 * r0) * det::sin(t) * det::cos(t) + r0 * x * det::sin(t) - r1 * y * det::cos(t);
    let bend = |t: f64| (r1 * r1 - r0 * r0) * det::cos(2.0 * t) + r0 * x * det::cos(t) + r1 * y * det::sin(t);
    // A point on the ellipse to rounding: its angle on the circle is the nearest point's.
    if (2.0 * dist(scaled)).sqrt() <= 1e-12 * r0.max(r1) {
        return scaled;
    }
    let (c, s) = (det::acos((x / r0).clamp(-1.0, 1.0)), det::asin((y / r1).clamp(-1.0, 1.0)));
    let starts = [scaled, if y < 0.0 { -c } else { c }, s, std::f64::consts::PI - s];
    let Some(mut t) = starts.into_iter().min_by(|a, b| dist(*a).total_cmp(&dist(*b))) else { return scaled };
    let mut d = dist(t);
    for _ in 0..64 {
        let (g, h) = (slope(t), bend(t));
        if !(h > 0.0) || g == 0.0 {
            break;
        }
        let mut step = g / h;
        // A step that does not bring the curve nearer is halved, a few times at most.
        let mut moved = false;
        for _ in 0..16 {
            let next = t - step;
            let e = dist(next);
            if e < d {
                (t, d, moved) = (next, e, true);
                break;
            }
            step *= 0.5;
        }
        if !moved || step.abs() <= 1e-16 * (1.0 + t.abs()) {
            break;
        }
    }
    angle_of(det::cos(t), det::sin(t))
}

/// `x` reduced to [0, 2π).
fn turn(x: f64) -> f64 {
    let r = x.rem_euclid(TAU);
    if r >= TAU { 0.0 } else { r }
}

/// Place the vertices on the support line and retain the segment between their projections.
fn map_line(origin: P3, direction: P3, magnitude: f64, ps: P3, pe: P3, same_sense: bool, closed: bool) -> R<Mapped> {
    if closed {
        return Err("a closed edge on a line".into());
    }
    let m = magnitude;
    let param = |p: P3| dot(sub(p, origin), direction) / m;
    let (ts, te) = (param(ps), param(pe));
    if !((te - ts).abs() * m > 1e-12 * (1.0 + ts.abs().max(te.abs()) * m)) {
        return Err("a degenerate edge on a line".into());
    }
    let with_step = ts < te;
    let (lo, hi) = if with_step { (ts, te) } else { (te, ts) };
    let start = crate::geom::add(origin, scale(direction, lo * m));
    let end = crate::geom::add(start, scale(direction, m));
    Ok(Mapped { curve: BCurve::Line { start, end }, interval: [0.0, hi - lo], with_step, sense_mismatch: with_step != same_sense })
}

/// The edge from `ps` to `pe` on `curve`: its schema curve and interval (min → max) and which
/// way it runs. `closed`: the same vertex at both ends; `full`: the ends are one point (a full
/// turn on a periodic curve).
fn map_edge(curve: &Curve, ps: P3, pe: P3, same_sense: bool, closed: bool, full: bool, tol: f64) -> R<Mapped> {
    match curve {
        Curve::Line { origin, direction, magnitude } => map_line(*origin, *direction, *magnitude, ps, pe, same_sense, closed),
        Curve::Circle { position, radius } => {
            conic(BCurve::Circle { frame: frame(position), radius: *radius }, position, [*radius; 2], ps, pe, same_sense, full)
        }
        Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => {
            let radii = [*semi_axis_1, *semi_axis_2];
            conic(BCurve::Ellipse { frame: frame(position), radii }, position, radii, ps, pe, same_sense, full)
        }
        // A rational spline that is exactly a circular arc of at most a turn (an exporter's NURBS
        // circle) is that circle where the edge is an arc of the spline, so its pcurves on a
        // round face are in closed form.
        Curve::BSpline(b) => match circle_edge(b, ps, pe, same_sense, full) {
            Some(m) => Ok(m),
            None => open_or_closed(map_bspline_curve(b)?, ps, pe, same_sense, closed, tol),
        },
        Curve::Polyline(points) => {
            if points.windows(2).any(|w| w.first() == w.get(1)) {
                return Err("a polyline with a repeated point".into());
            }
            // The ceiling a polyline had when a spline held 4096 points. The spline cap does not raise it.
            const MAX_POLYLINE_POINTS: usize = 65_536;
            if !(2..=MAX_POLYLINE_POINTS).contains(&points.len()) {
                return Err(unsupported(format!("a polyline of {} points", points.len())));
            }
            open_or_closed(BCurve::Polyline { points: points.clone() }, ps, pe, same_sense, closed, tol)
        }
        Curve::Hyperbola { position, semi_axis, semi_imag_axis } => {
            open_conic(curve, ps, pe, same_sense, closed, |lo, hi| swept::hyperbola_spline(position, *semi_axis, *semi_imag_axis, lo, hi))
        }
        Curve::Parabola { position, focal_dist } => {
            open_conic(curve, ps, pe, same_sense, closed, |lo, hi| swept::parabola_spline(position, *focal_dist, lo, hi))
        }
        Curve::OffsetCurve3d { .. } => Err(unsupported("OFFSET_CURVE_3D")),
        Curve::Replica { parent, transform } => map_edge(&replicate(parent, transform, 0)?, ps, pe, same_sense, closed, full, tol),
        Curve::Trimmed { .. } | Curve::SurfaceCurve { .. } => Err(unsupported("nested trimmed or surface curves")),
    }
}

/// A parabola as the record holds an edge on it: the exact spline over `[t0, t1]`, its
/// parameter the parabola's (`origin + f t² x + 2 f t y`, STEP `PARABOLA`).
pub(crate) fn parabola_curve(position: &Placement, focal: f64, [t0, t1]: [f64; 2]) -> BCurve {
    swept::parabola_spline(position, focal, t0, t1)
}

/// A hyperbola as the record holds an edge on it: the exact spline over `[t0, t1]` of
/// `origin + a cosh t x + b sinh t y` (STEP `HYPERBOLA`). Its knots, the ends of its rational
/// quadratic pieces, are at the hyperbola's own parameters, so the edge's interval is the
/// hyperbola's; between knots its parameter is not the hyperbola's `t` (no rational quadratic
/// follows cosh and sinh), so an interior `t` is not mapped through it.
pub(crate) fn hyperbola_curve(position: &Placement, a: f64, b: f64, [t0, t1]: [f64; 2]) -> BCurve {
    swept::hyperbola_spline(position, a, b, t0, t1)
}

/// An edge from `ps` to `pe` on a record curve whose producer gives no interval (cadmpeg's
/// neutral model read from a STEP file bounds an edge by its vertices alone): the curve as the
/// record takes it, the interval (min → max) between the vertices, and whether the edge runs
/// from `ps` to `pe` along it, found as [`map_edge`] finds a STEP edge's, its sense along the
/// curve. `closed`: the same vertex at both ends; `full`: the ends are one point.
pub(crate) fn record_edge(curve: BCurve, ps: P3, pe: P3, closed: bool, full: bool, tol: f64) -> R<(BCurve, [f64; 2], bool)> {
    let mapped = match curve {
        BCurve::Line { start, end } => {
            if closed {
                return Err("a closed edge on a line".into());
            }
            let d = sub(end, start);
            let m2 = dot(d, d);
            if !(m2 > 0.0) {
                return Err("a line of no length".into());
            }
            let param = |p: P3| dot(sub(p, start), d) / m2;
            let (ts, te) = (param(ps), param(pe));
            // Its length, whatever the line's own parameter scale, as `map_edge` measures it.
            let m = m2.sqrt();
            if !((te - ts).abs() * m > 1e-12 * (1.0 + ts.abs().max(te.abs()) * m)) {
                return Err("a degenerate edge on a line".into());
            }
            let with = ts < te;
            let interval = if with { [ts, te] } else { [te, ts] };
            Mapped { curve: BCurve::Line { start, end }, interval, with_step: with, sense_mismatch: false }
        }
        BCurve::Circle { ref frame, radius } => {
            let position = placement(frame);
            conic(curve.clone(), &position, [radius; 2], ps, pe, true, full)?
        }
        BCurve::Ellipse { ref frame, radii } => {
            let position = placement(frame);
            conic(curve.clone(), &position, radii, ps, pe, true, full)?
        }
        // Ends at one point, one vertex or two: the whole closed curve, as for a conic.
        BCurve::Spline { .. } | BCurve::RationalSpline { .. } | BCurve::Polyline { .. } => open_or_closed(curve, ps, pe, true, full, tol)?,
        BCurve::SurfaceIntersection { .. } => return Err(unsupported("an intersection curve without an interval")),
    };
    Ok((mapped.curve, mapped.interval, mapped.with_step))
}

/// A spline is carried on to a vertex only across a gap over this many times the file's
/// tolerance. A smaller gap is the file's ordinary looseness, which the vertex's tolerance holds.
const CARRIED_GAP_OVER_TOLERANCE: f64 = 10.0;

/// The most of an edge's length, vertex to vertex, its spline is carried on across. A curve that
/// misses more of its edge than this says too little about the shape of what is missing.
const CARRIED_SHARE_OF_EDGE: f64 = 1.0 / 32.0;

/// A spline carried on to its vertices ([`carried_to_vertices`]), and the widest gap it closed.
struct Carried {
    curve: BCurve,
    interval: [f64; 2],
    gap: f64,
}

/// `curve` over `interval` carried on to the vertex points `ends` (in the curve's order) it stops
/// short of: from an end of its knot range, a straight piece tangent to it, run at the speed the
/// curve ends with. Only where the vertex lies ahead on that tangent within the `stated`
/// tolerance, so the piece stays as near the faces as the file's own data does, and the gap is
/// over [`CARRIED_GAP_OVER_TOLERANCE`] times that tolerance, under [`CARRIED_SHARE_OF_EDGE`] of
/// the edge and one a vertex's tolerance could hold. `None` when neither end asks for it.
fn carried_to_vertices(curve: &BCurve, interval: [f64; 2], ends: [Vec3; 2], stated: f64) -> Option<Carried> {
    let Natural::Range(a, b) = curve.natural() else { return None };
    let eval = CurveEval::new(curve).ok()?;
    let [first, last] = ends;
    let longest = CARRIED_SHARE_OF_EDGE * first.dist(last);
    // How far in parameter the straight piece to `vertex` runs past the knot at `t`, and the gap.
    let reach = |t: f64, knot: f64, vertex: Vec3, outward: f64| -> Option<(f64, f64, Vec3)> {
        if (t - knot).abs() > 1e-9 * (b - a) {
            return None;
        }
        let (end, d) = eval.derivs(knot)?;
        let gap = end.dist(vertex);
        if !(gap > CARRIED_GAP_OVER_TOLERANCE * stated && gap <= longest && VERTEX_GAP_MARGIN * gap <= MAX_TOLERANCE) {
            return None;
        }
        let speed = d.len();
        if !(speed > 0.0 && speed.is_finite()) {
            return None;
        }
        let ahead = d * (outward / speed);
        let to = vertex - end;
        let along = to.dot(ahead);
        if !(along > 0.0 && (to - ahead * along).len() <= stated) {
            return None;
        }
        let span = gap / speed;
        span.is_finite().then_some((span, gap, vertex))
    };
    let [t0, t1] = interval;
    let head = reach(t0, a, first, -1.0);
    let tail = reach(t1, b, last, 1.0);
    if head.is_none() && tail.is_none() {
        return None;
    }
    let (knots, points, rational) = match curve {
        BCurve::Spline { knots, points } => (knots, points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect::<Vec<_>>(), false),
        BCurve::RationalSpline { knots, homogeneous } => (knots, homogeneous.clone(), true),
        BCurve::Line { .. } | BCurve::Circle { .. } | BCurve::Ellipse { .. } | BCurve::Polyline { .. } | BCurve::SurfaceIntersection { .. } => {
            return None;
        }
    };
    let piece = |end: Option<(f64, f64, Vec3)>| end.map(|(span, _, vertex)| (vertex, span));
    let (knots, points) = solidcore_nurbs::carry::carried_straight(knots, &points, piece(head), piece(tail))?;
    if points.len() > MAX_SPLINE_POINTS {
        return None;
    }
    let mut interval = interval;
    let mut widest = 0.0f64;
    if let Some((span, gap, _)) = tail {
        interval = [interval[0], b + span];
        widest = widest.max(gap);
    }
    if let Some((span, gap, _)) = head {
        interval = [a - span, interval[1]];
        widest = widest.max(gap);
    }
    let curve = if rational {
        BCurve::RationalSpline { knots, homogeneous: points }
    } else {
        BCurve::Spline { knots, points: points.into_iter().map(|p| [p[0], p[1], p[2]]).collect() }
    };
    Some(Carried { curve, interval, gap: widest })
}

/// The note that splines were carried on to their vertices: `carried` holds each one's
/// EDGE_CURVE and the gap it closed (mm), an edge read for several faces counted once. `None`
/// where there is none.
pub fn carried_note(carried: &[(u64, f64)]) -> Option<String> {
    let edges: HashSet<u64> = carried.iter().map(|c| c.0).collect();
    let widest = carried.iter().fold(0.0f64, |w, c| w.max(c.1));
    (!edges.is_empty())
        .then(|| format!("{} B-spline edges that stop short of a vertex carried on straight to it (up to {widest:.3e} mm)", edges.len()))
}

/// The note that edges written as an arc's chord were read as the arc: `chords` holds the
/// EDGE_CURVE of each, one read for several faces counted once. `None` where there is none.
pub fn chords_note(chords: &[u64]) -> Option<String> {
    let edges: HashSet<u64> = chords.iter().copied().collect();
    (!edges.is_empty()).then(|| format!("{} straight edges across a cylinder read as the arcs they are the chords of", edges.len()))
}

/// The STEP placement of a record frame: its axis x × y.
fn placement(f: &Frame) -> Placement {
    let (x, y) = (f.x_axis, f.y_axis);
    let axis = [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
    Placement { origin: f.origin, axis, ref_direction: x }
}

/// A hyperbola or parabola: the vertices' parameters in closed form, the edge running the way
/// they go, as an exact spline over just that interval.
fn open_conic(curve: &Curve, ps: P3, pe: P3, same_sense: bool, closed: bool, spline: impl Fn(f64, f64) -> BCurve) -> R<Mapped> {
    if closed {
        return Err("a closed edge on an open conic".into());
    }
    let (ts, te) = swept::open_conic_params(curve, ps, pe)?;
    if !((te - ts).abs() > 1e-12 * (1.0 + ts.abs().max(te.abs()))) {
        return Err("a degenerate edge on an open conic".into());
    }
    if (ts - te).abs() > 64.0 {
        return Err(unsupported("a hyperbola or parabola edge that long"));
    }
    let with_step = ts < te;
    let (lo, hi) = if with_step { (ts, te) } else { (te, ts) };
    Ok(Mapped { curve: spline(lo, hi), interval: [lo, hi], with_step, sense_mismatch: with_step != same_sense })
}

/// A circle or ellipse: the vertices' angles, the arc between them in the edge's sense (a full
/// turn when they coincide).
fn conic(curve: BCurve, position: &Placement, radii: [f64; 2], ps: P3, pe: P3, same_sense: bool, full: bool) -> R<Mapped> {
    let y = position.y();
    let param = |p: P3| {
        let q = sub(p, position.origin);
        ellipse_angle(dot(q, position.ref_direction), dot(q, y), radii)
    };
    let (ts, te) = (param(ps), param(pe));
    // Along the curve from `from` to `to`, increasing.
    let span = |from: f64, to: f64| if full { TAU } else { turn(to - from) };
    let (lo, d) = if same_sense { (ts, span(ts, te)) } else { (te, span(te, ts)) };
    if !(d > 0.0) {
        return Err("a degenerate edge on a conic".into());
    }
    Ok(Mapped { curve, interval: [lo, lo + d], with_step: same_sense, sense_mismatch: false })
}

/// The edge from `ps` to `pe` on spline `b` as an arc of a circle, when `b` is exactly a circle
/// sweeping at most one turn ([`swept::spline_circle`]) and the arc lies on it: a closed edge on a
/// spline that closes in one turn, or an open one whose arc the spline sweeps. `None` otherwise.
fn circle_edge(b: &crate::geom::BSplineCurve, ps: P3, pe: P3, same_sense: bool, full: bool) -> Option<Mapped> {
    let (circle, swept) = swept::spline_circle(b)?;
    let Curve::Circle { position, radius } = &circle else { return None };
    let slack = 1e-9 * TAU;
    if !(swept <= TAU + slack) {
        return None;
    }
    let m = conic(BCurve::Circle { frame: frame(position), radius: *radius }, position, [*radius; 2], ps, pe, same_sense, full).ok()?;
    // The circle starts at the spline's start: the arc lies on the spline when it ends within
    // the angle the spline sweeps.
    let [lo, hi] = m.interval;
    let from = lo.rem_euclid(TAU);
    let from = if from > TAU - slack { from - TAU } else { from };
    let on = if full { (swept - TAU).abs() <= slack } else { from + (hi - lo) <= swept + slack };
    on.then_some(m)
}

/// A spline or polyline: the vertices' parameters by projection. On an open curve the edge runs
/// the way its vertices go; on a closed one (its ends coincide), and for an edge with one vertex
/// at both ends, the edge's sense decides, and a
/// vertex at the seam takes whichever end the sense needs.
/// The most pieces the kernel may cut a piece of a closed curve beside its seam into to settle
/// its length ([`open_or_closed`]).
const SEAM_PIECE_PIECES: usize = 64;

fn open_or_closed(curve: BCurve, ps: P3, pe: P3, same_sense: bool, closed: bool, tol: f64) -> R<Mapped> {
    let eval = CurveEval::new(&curve).map_err(|e| e.to_string())?;
    let Natural::Range(a, b) = curve.natural() else { return Err("a periodic spline".into()) };
    if !(a < b) {
        return Err("an empty spline domain".into());
    }
    let (pa, pb) = (eval.point(a).ok_or("spline start")?, eval.point(b).ok_or("spline end")?);
    let curve_closed = pa.dist(pb) <= tol.max(1e-9 * (1.0 + pa.len()));
    let knots = match &curve {
        BCurve::Spline { knots, .. } | BCurve::RationalSpline { knots, .. } => knots.clone(),
        BCurve::Polyline { points } => (0..points.len()).map(|i| i as f64).collect(),
        _ => Vec::new(),
    };
    if closed {
        // One vertex at both ends: only the edge's sense says which way round it runs.
        if !curve_closed {
            let interval = loop_on_open_curve(&eval, a, b, &knots, ps, tol)?;
            return Ok(Mapped { curve, interval, with_step: same_sense, sense_mismatch: false });
        }
        // The whole curve, from its one vertex round to it again. A vertex at the curve's seam
        // (within the tolerance of its ends) keeps the curve as it is; a vertex elsewhere on it
        // (a loop whose vertex the file puts half way round) starts the curve there, exactly, so
        // the edge's ends are its vertex.
        let t = project(&eval, a, b, &knots, v3(ps), curve_closed).ok_or("no parameter for the edge's vertex")?;
        let eps = 1e-9 * (b - a);
        // A vertex at a knot (where the file's curve joins its pieces) starts the curve at that
        // knot, not a rounding beside it: a span a rounding long beside a knot run makes a run
        // longer than the degree allows once the two are taken for one. Only a knot whose point
        // is the vertex, within the tolerance: a rounding in parameter can be far in length on a
        // large curve.
        let at_vertex = |k: f64| eval.point(k).is_some_and(|q| q.dist(v3(ps)) <= tol);
        let t = knots
            .iter()
            .copied()
            .filter(|k| (k - t).abs() <= eps && at_vertex(*k))
            .min_by(|x, y| (x - t).abs().total_cmp(&(y - t).abs()))
            .unwrap_or(t);
        if t - a <= eps || b - t <= eps || v3(ps).dist(pa).min(v3(ps).dist(pb)) <= tol {
            return Ok(Mapped { curve, interval: [a, b], with_step: same_sense, sense_mismatch: false });
        }
        let curve = crate::kernel::restart_curve(&ends_joined(curve), t)?;
        return Ok(Mapped { curve, interval: [t, t + (b - a)], with_step: same_sense, sense_mismatch: false });
    }
    let ts = project(&eval, a, b, &knots, v3(ps), curve_closed).ok_or("no parameter for the edge's start")?;
    let te = project(&eval, a, b, &knots, v3(pe), curve_closed).ok_or("no parameter for the edge's end")?;
    let eps = 1e-9 * (b - a);
    // A spline shorter than the file's tolerance, between two vertices whose projections give it
    // no run the edge's way (both on one of its ends, or a hair inside it): within that
    // tolerance it is the chord between its vertices, and its seam says nothing.
    if !(if same_sense { ts + eps < te } else { te + eps < ts }) && short_open_spline(&curve, pa, pb, tol) {
        let (vf, vt) = if same_sense { (ps, pe) } else { (pe, ps) };
        let chord = sub(pe, ps);
        let length = dot(chord, chord).sqrt();
        if v3(vf).dist(pa) <= tol && v3(vt).dist(pb) <= tol && length > 0.0 {
            return map_line(ps, scale(chord, 1.0 / length), length, ps, pe, true, false);
        }
    }
    if !curve_closed {
        if !((te - ts).abs() > eps) {
            // Projection onto a bounded spline may snap two separated vertices to one end.
            // A straight spline has the same support line as a LINE, whose projection is unbounded.
            let chord = pb - pa;
            let length = chord.len();
            if length.is_finite() && length > tol && straight_spline(&curve, tol) {
                let direction = chord * (1.0 / length);
                return map_line([pa.x, pa.y, pa.z], [direction.x, direction.y, direction.z], length, ps, pe, same_sense, false);
            }
            return Err("a degenerate edge on a spline".into());
        }
        let with_step = ts < te;
        let interval = if with_step { [ts, te] } else { [te, ts] };
        return Ok(Mapped { curve, interval, with_step, sense_mismatch: with_step != same_sense });
    }
    let (mut from, mut to) = if same_sense { (ts, te) } else { (te, ts) };
    // A vertex at the seam: its parameter there, or its point within the tolerance of the
    // curve's ends (a vertex a few µm off the seam projects a hair inside either end).
    let (vf, vt) = if same_sense { (ps, pe) } else { (pe, ps) };
    let near_seam = |v: P3| v3(v).dist(pa).min(v3(v).dist(pb)) <= tol;
    if !(from + eps < to) {
        // The edge runs from `from` up to the seam and on from the seam to `to`.
        let (start_at_end, end_at_start) = (b - from <= eps, to - a <= eps);
        let (start_near, end_near) = (start_at_end || near_seam(vf), end_at_start || near_seam(vt));
        // Two vertices at the seam cut the curve into the few µm between them and the rest of
        // it, and the edge is the one of the two it runs through, the shorter or the longer.
        // The rest (a rim written from a vertex a hair before the seam round to another a hair
        // before that one, the few µm between them an edge of their own) is the whole curve,
        // both its vertices at the seam. The few µm across the seam are not: taking both their
        // ends to the seam would make them the whole curve too, so an end of theirs stays where
        // it is unless its parameter is the seam's, and the curve is started anew at the edge's
        // start below.
        // Which of the two it is, is read from the lengths of its two pieces, from `from` to the
        // seam and from the seam to `to`, not from how much of the parameter range it takes: a
        // knot span of any length may lie on the last µm of the curve. A point of a piece is no
        // farther from the seam than the piece is long, so two pieces each proved at most twice
        // the tolerance long are the few µm at the seam, and a piece proved longer leaves it.
        // The lengths are the kernel's enclosures, never samples; one it does not settle is
        // refused.
        let short = if start_near && end_near {
            let mut all = true;
            for [lo, hi] in [[from, b], [a, to]] {
                if hi - lo <= eps {
                    continue;
                }
                match crate::kernel::curve_length_at_most(&curve, [lo, hi], 2.0 * tol, SEAM_PIECE_PIECES)? {
                    Some(true) => {}
                    Some(false) => all = false,
                    None => return Err(unsupported("an edge between two vertices at a closed spline's seam, its length not settled")),
                }
            }
            all
        } else {
            false
        };
        if start_at_end || (start_near && !short) {
            from = a;
        }
        if end_at_start || (end_near && !short) {
            to = b;
        }
    }
    if (from - to).abs() <= eps {
        return Err("a degenerate edge on a closed spline".into());
    }
    if from > to {
        let curve = crate::kernel::restart_curve(&ends_joined(curve), from)?;
        return Ok(Mapped { curve, interval: [from, to + (b - a)], with_step: same_sense, sense_mismatch: false });
    }
    Ok(Mapped { curve, interval: [from, to], with_step: same_sense, sense_mismatch: false })
}

/// Whether `c`, a B-spline running from `pa` to `pb`, is shorter than the file's tolerance with
/// its ends apart: every control point, and so every point of it, lies within `tol` of `pa`, and
/// `pb` is not `pa` to rounding. Between two vertices such a curve is a short open edge, though
/// its ends are close enough to look like a closed curve's seam.
fn short_open_spline(c: &BCurve, pa: Vec3, pb: Vec3, tol: f64) -> bool {
    pa.dist(pb) > 1e-9 * (1.0 + pa.len()) && control_points(c).is_some_and(|points| points.iter().all(|&p| pa.dist(p) <= tol))
}

/// A closed spline or polyline (its ends within the tolerance of each other, as
/// [`open_or_closed`] takes it) whose two ends are not one point to the last digit, with both end
/// control points made their mean, each keeping its weight: the curve's ends become one point, so
/// a restart of it ([`crate::kernel::restart_curve`], which joins the seam exactly) finds the seam
/// closed. Files close a curve on itself to their own uncertainty, not to the last digit (a
/// closed B-spline written with its first control point at x = -24.9475248 and its last at
/// -24.9475247999999). The curve moves by at most half the gap: its points are convex
/// combinations of its control points, and only the two end ones move, each by half the gap.
/// A curve not clamped at both ends (its end control points are not its ends) is as it was.
fn ends_joined(curve: BCurve) -> BCurve {
    let clamped = |knots: &[f64], count: usize| -> bool {
        let Some(p) = knots.len().checked_sub(count + 1) else { return false };
        let (Some(head), Some(tail)) = (knots.get(..=p), knots.len().checked_sub(p + 1).and_then(|at| knots.get(at..))) else {
            return false;
        };
        head.windows(2).all(|w| w.first() == w.last()) && tail.windows(2).all(|w| w.first() == w.last())
    };
    let mean = |a: [f64; 3], b: [f64; 3]| [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 0.5 * (a[2] + b[2])];
    match curve {
        BCurve::Spline { knots, mut points } if points.len() >= 2 && clamped(&knots, points.len()) => {
            if let (Some(&a), Some(&b)) = (points.first(), points.last()) {
                let m = mean(a, b);
                if let Some(p) = points.first_mut() {
                    *p = m;
                }
                if let Some(p) = points.last_mut() {
                    *p = m;
                }
            }
            BCurve::Spline { knots, points }
        }
        BCurve::RationalSpline { knots, mut homogeneous } if homogeneous.len() >= 2 && clamped(&knots, homogeneous.len()) => {
            let point = |h: &[f64; 4]| (h[3] > 0.0).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]);
            if let (Some(a), Some(b)) = (homogeneous.first().and_then(point), homogeneous.last().and_then(point)) {
                let m = mean(a, b);
                let last = homogeneous.len() - 1;
                for i in [0, last] {
                    if let Some(h) = homogeneous.get_mut(i) {
                        *h = [m[0] * h[3], m[1] * h[3], m[2] * h[3], h[3]];
                    }
                }
            }
            BCurve::RationalSpline { knots, homogeneous }
        }
        BCurve::Polyline { mut points } if points.len() >= 2 => {
            if let (Some(&a), Some(&b)) = (points.first(), points.last()) {
                let m = mean(a, b);
                if let Some(p) = points.first_mut() {
                    *p = m;
                }
                if let Some(p) = points.last_mut() {
                    *p = m;
                }
            }
            BCurve::Polyline { points }
        }
        other => other,
    }
}

/// A closed edge on an open curve that runs on past it: a full turn written as a spline that
/// goes round more than once (a periodic curve unrolled, as a record keeps a turn whose seam
/// moved), so the curve passes the edge's vertex twice. The edge is the loop between those two
/// parameters; a curve that passes the vertex once, or three times, does not say which loop.
fn loop_on_open_curve(eval: &CurveEval, a: f64, b: f64, knots: &[f64], p: P3, tol: f64) -> R<[f64; 2]> {
    let open = || "a closed edge on an open curve".to_string();
    let p = v3(p);
    let near = tol.max(1e-9 * (1.0 + p.len()));
    let at = |t: f64| eval.point(t).map_or(f64::INFINITY, |q| q.dist(p));
    // Every pass: the nearest point of each stretch of the domain not yet near a pass found,
    // a hundredth of the domain kept clear on each side of one.
    let margin = (b - a) * 0.01;
    let mut hits: Vec<f64> = Vec::new();
    for _ in 0..4 {
        let mut bounds = vec![a];
        for h in &hits {
            bounds.extend([h - margin, h + margin]);
        }
        bounds.push(b);
        let found: Vec<f64> = bounds
            .chunks(2)
            .filter_map(|r| match r {
                [lo, hi] if lo < hi => project(eval, *lo, *hi, knots, p, false).filter(|t| at(*t) <= near),
                _ => None,
            })
            .collect();
        if found.is_empty() {
            break;
        }
        hits.extend(found);
        hits.sort_by(f64::total_cmp);
    }
    // Hits with no point away from the vertex between them are one pass.
    let leaves = |x: f64, y: f64| (1..8).any(|k| at(x + (y - x) * k as f64 / 8.0) > 2.0 * near);
    let mut passes: Vec<f64> = Vec::new();
    for t in hits {
        if passes.last().is_none_or(|&last| leaves(last, t)) {
            passes.push(t);
        }
    }
    match passes.as_slice() {
        [x, y] => Ok([*x, *y]),
        _ => Err(open()),
    }
}

/// The parameter in [a, b] of the curve's point nearest `p`: samples along each knot span, every
/// sampled local minimum refined by golden-section search between its neighbours, and the nearest
/// kept. On a curve that closes there (`closed`: its points at `a` and `b` are one, its seam) the
/// seam is the first sample and the last, and its neighbours are those beside both: a point a hair
/// before the seam is as near the first sample as the last, and refined beside the first alone it
/// came out at the curve's start, as far from `p` as the seam is.
pub(crate) fn project(c: &CurveEval, a: f64, b: f64, knots: &[f64], p: Vec3, closed: bool) -> Option<f64> {
    let mut breaks: Vec<f64> = knots.iter().copied().filter(|k| *k > a && *k < b).collect();
    breaks.dedup();
    let spans = breaks.len() + 1;
    let per = (MAX_SAMPLES / spans).clamp(1, 8);
    let mut ts = Vec::with_capacity(spans * per + 1);
    let mut lo = a;
    for hi in breaks.into_iter().chain(std::iter::once(b)) {
        for k in 0..per {
            ts.push(lo + (hi - lo) * k as f64 / per as f64);
        }
        lo = hi;
    }
    ts.push(b);
    if ts.len() > MAX_SAMPLES {
        let stride = ts.len().div_ceil(MAX_SAMPLES);
        let last = *ts.last()?;
        ts = ts.into_iter().step_by(stride).collect();
        ts.push(last);
    }
    let dist = |t: f64| c.point(t).map_or(f64::INFINITY, |q| q.dist(p));
    let d: Vec<f64> = ts.iter().map(|t| dist(*t)).collect();
    let (best, _) = d.iter().enumerate().min_by(|x, y| x.1.total_cmp(y.1))?;
    let last = ts.len() - 1;
    let g = 0.5 * (5f64.sqrt() - 1.0);
    // The nearest parameter between the neighbours of sample `i`.
    let refined = |i: usize| -> Option<f64> {
        let mut x0 = *ts.get(i.saturating_sub(1))?;
        let mut x1 = *ts.get((i + 1).min(last))?;
        let (mut c1, mut c2) = (x1 - g * (x1 - x0), x0 + g * (x1 - x0));
        let (mut f1, mut f2) = (dist(c1), dist(c2));
        for _ in 0..200 {
            if x1 - x0 <= 1e-15 * (1.0 + x0.abs().max(x1.abs())) {
                break;
            }
            if f1 < f2 {
                x1 = c2;
                c2 = c1;
                f2 = f1;
                c1 = x1 - g * (x1 - x0);
                f1 = dist(c1);
            } else {
                x0 = c1;
                c1 = c2;
                f1 = f2;
                c2 = x0 + g * (x1 - x0);
                f2 = dist(c2);
            }
        }
        Some(0.5 * (x0 + x1))
    };
    let mut t = refined(best)?;
    // The seam of a closed curve: beside its other end too, and the nearer of the two.
    if closed && (best == 0 || best == last) {
        let other = refined(if best == 0 { last } else { 0 })?;
        if dist(other) < dist(t) {
            t = other;
        }
    }
    // A thread's helix winds tighter than its samples: the nearest sample can be on the next turn.
    let dip = |i: usize| {
        let at = |j: Option<usize>| j.and_then(|j| d.get(j)).copied().unwrap_or(f64::INFINITY);
        let here = at(Some(i));
        here < at(i.checked_sub(1)) && here <= at(Some(i + 1))
    };
    let dips = (0..ts.len()).filter(|&i| i != best && dip(i)).filter_map(refined);
    // Keep the best sampled parameter: an exact point on an interior knot must
    // not be replaced by a less accurate refinement beside that knot.
    let (t, _) = [a, b, *ts.get(best)?, t].into_iter().chain(dips).map(|t| (t, dist(t))).min_by(|x, y| x.1.total_cmp(&y.1))?;
    // Prefer the domain's ends when they are just as near (a vertex at the seam).
    let near_end = |e: f64| (dist(e) - dist(t)).abs() <= 1e-12 * (1.0 + p.len());
    Some(
        if near_end(a) {
            a
        } else if near_end(b) {
            b
        } else {
            t
        }
        .clamp(a, b),
    )
}

#[cfg(test)]
#[path = "topology_tests.rs"]
mod tests;

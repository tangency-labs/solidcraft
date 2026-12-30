//! Fill's result: the filled sheet made a
//! body, beside the target (Join off) or sewn into it (Join on), with its history.
//!
//! **The sheet's record**: the attached sheet's faces made one record by the one assembly every
//! T-spline sheet goes through ([`crate::tspline_sheet::sheet_record`]), at the target's
//! tolerance: one open shell in the infinite region, every face along its natural normal; the
//! stitch turns them to agree with the target.
//!
//! **Join off**: that record is the result, a body of its own, finished as faces,
//! every face and edge made by the fill. The target is not touched, nor split.
//!
//! **Join on**:
//! 0. **The marks.** Where marks cut the rim (the `marks` module), the fill was laid out on a cut
//!    copy of the target, and the copy is what the steps below split and sew; its history is
//!    composed under theirs, so the result's history and pieces are over the target. A
//!    sheet's corner at a mark falls on the mark's vertex, so the split below adds no vertex there.
//! 1. **Split.** The attachment says which tied edge (of the rim or of a hole) each face side
//!    along them lies on (`AttachedSheet::on_edges`). Every break of such a side (its pieces' ends, each the corner of
//!    its piece's curve) is a point cut on that edge, made by `trim::split_edges` in the order of
//!    the faces: a point within the larger of the edge's and the body's tolerance of a vertex
//!    already there (a rim vertex, or an earlier cut's) is that vertex (`OnVertex`, no edit), the
//!    kernel's snapping rule, which merges close split points. A cut that
//!    misses its edge is a defect of the attachment, never skipped. So every sheet vertex on the
//!    rim is a vertex of the split target, and every boundary edge of the sheet lies on one rim
//!    piece.
//! 2. **Side by side.** The split target's record and the sheet's are put in one record (each
//!    region and shell kept, the sheet's open shell in the infinite region) in canonical order,
//!    and made a body.
//! 3. **Sew** with `stitch::stitch` at the target's tolerance under `history::recorded_into`:
//!    every face and edge of the joined body is tagged by its record index, and the kernel's
//!    gluing carries the tags, so each glued edge lists the rim piece and the sheet edge it was
//!    made from. On a sheet target the lamina pass glues the rim; on a solid's edges
//!    `close_onto_shared_edges` glues the sheet onto them and, where that closes a space, makes it
//!    material and removes the faces left inside (a lid fills a pocket).
//! 4. **Glued both ways.** Each rim piece of the split target must be carried by a result
//!    edge that also carries a sheet edge, and each boundary edge of the sheet by one that also
//!    carries a target edge. The first that is not (rim pieces in loop order, then the sheet's
//!    edges) refuses the fill, naming the edge (the rim's) or a point of it (the sheet's), with the
//!    tip to set Join off: the stitch declines to glue where the sheet bounds nothing with the
//!    solid's faces, and returning the sheet loose under the body's name would be a wrong body
//!    reported as success. A refusal of the stitch itself (gluing would open the solid, or leave an
//!    edge of more than two faces) is told with the same tip.
//! 5. **History**, composed: a result face from target faces takes their origins through the
//!    split's history (every face kept by the split), one from the sheet alone is generated; a
//!    result edge takes the target edges its rim pieces and other target edges came from through
//!    the split (each piece from its edge), and an edge of the sheet alone is new.
//! 6. **Finish**: a proved solid where the target is a manifold solid or the sewing closed one,
//!    else faces. On a linear cage the solid's kinks at the knots of its faces and edges are
//!    allowed, and it holds no proof (`Expect::allowing_kinks`): its squares meet at kinks across
//!    every knot line, so an edge along a cage line that bends, or a face more than one square
//!    across that is not flat, is kinked by construction. Every other test of the solid holds as
//!    on a cubic cage.
//!
//! The history is always read: `recorded_into` fails rather than leave it out, so a missing one
//! is an error, never "glued" or "not glued" (`stitch_recorded`, here in ops).
//!
//! Not upstream. Choices: the cuts are points (the sheet's breaks on the rim)
//! rather than parameters from the runs' affine maps, because the breaks include the corner faces'
//! ends, which the plan does not name; each lands on its edge's curve at the kernel's closest
//! point, the sheet's corner within rounding of it, which the stitch's tolerance covers. The
//! sheet's boundary edges are glued onto the target's records by the stitch rather than assembled
//! from them: the result's edge is the stitch's survivor, its tolerance the
//! stitch's. A conic edge without a NURBS form is glued as it is, never given one. The sheet's
//! tolerance is the target's (the adapter's plain sheets carry its
//! working tolerance, 10⁻⁵).

use std::collections::{BTreeMap, BTreeSet};

use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore_nurbs::tspline::TSpline;
use solidcore_record::brep::part::Part;
use solidcore_record::brep::{Brep, Loop, OrientedFace, Region, Shell, VERSION};

use super::{
    cancelled, declined, filled_sheet_on, marks, not_one_opening, sheet_of, vertex_of_link,
    FillRim, Filled,
};
use crate::body::{finish_proved, Body, Expect};
use crate::error::status;
use crate::history::{self, Change, FaceHistory, FaceOrigin, History, Made};
use crate::order::Order;
use crate::session::{read_body, run_taking};
use crate::stitch::stitch;
use crate::trim::{remove_faces, split_edges, CutAt, CutMade, EdgeCut};
use crate::tspline_attach::edge_curve;
use crate::tspline_attach::{OnEdge, SheetFace};
use crate::tspline_sheet::sheet_record;
use crate::{Error, Result};
use solidcore::nurbs::crv_basic::Curve as NurbsCurve;
use solidcore::query::loop_nesting::{loop_nesting, Nesting};

/// What [`fill`] made.
#[derive(Debug)]
pub struct FillBody {
    /// The layout, the start, the cage and the attached sheet with its seams.
    pub filled: Filled,
    /// Whether the fill was sewn into the target.
    pub join: bool,
    /// Join on: the target with the fill sewn in, in place of the target. Join off: the fill
    /// alone, a new body.
    pub body: Body,
    /// The body's history in its record order, over the target: Join on, a target face's origins
    /// its target faces, a fill face generated with none, each edge the target edges it came from
    /// (a rim piece its rim edge; none for an edge of the fill alone). Join off: every face
    /// generated, every edge new.
    pub history: History,
    /// Whether the body is a closed solid.
    pub closed: bool,
    /// Join on: each rim edge the split or the marks cut (its target record index, ascending), with
    /// its pieces' result record edges in increasing parameter: the order the doc numbers `~k` by.
    pub pieces: Vec<(usize, Vec<usize>)>,
    /// Join on: every glued rim piece, in loop order.
    pub glued: Vec<Glued>,
}

/// A rim piece and the fill's edge glued into one result edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glued {
    /// The result edge (record index).
    pub edge: usize,
    /// The target's rim edge it lies on (record index).
    pub target: usize,
    /// The sheet's edge glued to it (record index in the sheet's own record, [`sheet_record`]).
    pub sheet: usize,
}

fn index(i: usize) -> Result<u32> {
    u32::try_from(i).map_err(|_| Error::Argument)
}

fn shifted(i: u32, by: u32) -> Result<u32> {
    i.checked_add(by).ok_or(Error::Argument)
}

/// Two records in one, side by side (each region and shell kept, the first's items first), in
/// canonical order: the part's `faces` and `edges` number the two one after the other.
fn side_by_side(records: [&Brep; 2]) -> Result<Part> {
    let mut all = Brep {
        version: VERSION,
        tolerance: records.iter().map(|r| r.tolerance).fold(0.0, f64::max),
        regions: vec![Region {
            shells: Vec::new(),
            void: false,
        }],
        shells: Vec::new(),
        faces: Vec::new(),
        edges: Vec::new(),
        vertices: Vec::new(),
    };
    for r in records {
        let (s0, f0, e0, v0) = (
            index(all.shells.len())?,
            index(all.faces.len())?,
            index(all.edges.len())?,
            index(all.vertices.len())?,
        );
        let (infinite, bounded) = r
            .regions
            .split_first()
            .ok_or_else(|| Error::Record("a record with no region".into()))?;
        let open = infinite
            .shells
            .iter()
            .map(|&s| shifted(s, s0))
            .collect::<Result<Vec<_>>>()?;
        if let Some(region) = all.regions.first_mut() {
            region.shells.extend(open);
        }
        for region in bounded {
            all.regions.push(Region {
                shells: region
                    .shells
                    .iter()
                    .map(|&s| shifted(s, s0))
                    .collect::<Result<_>>()?,
                void: region.void,
            });
        }
        for shell in &r.shells {
            all.shells.push(match shell {
                Shell::Faces { faces, wires } => Shell::Faces {
                    faces: faces
                        .iter()
                        .map(|f| {
                            Ok(OrientedFace {
                                face: shifted(f.face, f0)?,
                                forward: f.forward,
                            })
                        })
                        .collect::<Result<_>>()?,
                    wires: wires
                        .iter()
                        .map(|&e| shifted(e, e0))
                        .collect::<Result<_>>()?,
                },
                Shell::Wire { edges } => Shell::Wire {
                    edges: edges
                        .iter()
                        .map(|&e| shifted(e, e0))
                        .collect::<Result<_>>()?,
                },
                Shell::Vertex { vertex } => Shell::Vertex {
                    vertex: shifted(*vertex, v0)?,
                },
            });
        }
        for f in &r.faces {
            let mut f = f.clone();
            for l in &mut f.loops {
                match l {
                    Loop::Edges { edges } => {
                        for u in edges.iter_mut() {
                            u.edge = shifted(u.edge, e0)?;
                        }
                    }
                    Loop::Vertex { vertex } => *vertex = shifted(*vertex, v0)?,
                }
            }
            all.faces.push(f);
        }
        for e in &r.edges {
            let mut e = e.clone();
            e.vertices = [shifted(e.vertices[0], v0)?, shifted(e.vertices[1], v0)?];
            for u in &mut e.uses {
                u.face = shifted(u.face, f0)?;
            }
            all.edges.push(e);
        }
        all.vertices.extend(r.vertices.iter().cloned());
    }
    all.canonical()
        .map_err(|e| Error::Record(format!("the target and the fill side by side: {}", e.0)))
}

/// The identity history of `record`: every face kept, every edge from itself.
fn unchanged(record: &Brep) -> History {
    History {
        faces: (0..record.faces.len())
            .map(|i| FaceHistory {
                change: Change::Kept,
                origins: vec![FaceOrigin::Face(i)],
            })
            .collect(),
        edges: (0..record.edges.len()).map(|i| vec![i]).collect(),
    }
}

/// A record vertex's point, for refusals.
fn point_of(record: &Brep, v: u32) -> [f64; 3] {
    record
        .vertices
        .get(v as usize)
        .map_or([f64::NAN; 3], |x| x.point)
}

/// An opening's loops as picked ([`rim_loops`]): its rim and its holes, each a closed chain of
/// record edges with whether the loop runs along each, as [`super::FillRim::chain`] and
/// [`super::FillRim::holes`] take them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RimLoops {
    /// The rim's loop.
    pub rim: Vec<(usize, bool)>,
    /// The holes' loops, each running the other way round the opening, in the order their lowest
    /// edges come.
    pub holes: Vec<Vec<(usize, bool)>>,
}

/// The picked edges `edges` (indices into `record.edges`, in any order and either way round; a
/// repeat taken once) as the loops of one opening: its rim and its holes. Each loop
/// is walked from its lowest edge along that edge's own direction. One loop is the rim. Several
/// are read by the kernel's `loop_nesting`: the rim is the loop of the largest vector area, and
/// the others are its holes when, seen along the rim's area, their outlines are shown clear of
/// each other and held by the rim's and by no other's; each hole is then turned, where it must
/// be, to run the other way round from the rim.
///
/// # Errors
/// [`Error::Argument`] for no edge or an index past the edges; declined, naming the point: a
/// chain that does not close (a vertex where an odd number of picked edges end), a vertex where
/// more than two picked edges meet (a branch, a loop touching itself, or a hole touching the rim,
/// not filled yet); declined, naming a point of each loop concerned: loops that are separate
/// openings (fill each on its own), a loop inside a hole, and loops whose outlines
/// meet or overlap, which the nesting cannot place (fill each on its own, or pick loops that lie
/// clear of each other); declined for an edge on a traced intersection curve; the kernel's.
pub fn rim_loops(record: &Brep, edges: &[usize]) -> Result<RimLoops> {
    let mut loops = walk_loops(record, edges)?;
    if loops.len() == 1 {
        return Ok(RimLoops {
            rim: loops.pop().ok_or(Error::Argument)?,
            holes: Vec::new(),
        });
    }
    let mut curves: Vec<Vec<(NurbsCurve, bool)>> = Vec::new();
    for l in &loops {
        let mut c = Vec::new();
        for &(e, along) in l {
            let edge = record.edges.get(e).ok_or(Error::Argument)?;
            let (curve, _) = edge_curve(record, edge).map_err(|e| match e {
                Error::Unsupported(_) => declined(
                    "a picked edge lies on a traced intersection curve, which has no exact form to fill to: pick edges with an exact curve".into(),
                ),
                other => other,
            })?;
            c.push((curve, along));
        }
        curves.push(c);
    }
    let pairs: Vec<Vec<(&NurbsCurve, bool)>> = curves
        .iter()
        .map(|l| l.iter().map(|(c, a)| (c, *a)).collect())
        .collect();
    let nesting = loop_nesting(&pairs, crate::cancel::current().as_ref()).map_err(status)?;
    let at = |l: usize| {
        loops
            .get(l)
            .and_then(|x| x.first())
            .map_or([f64::NAN; 3], |&(e, along)| {
                vertex_of_link(record, e, along)
            })
    };
    if let Some(refused) = not_one_opening(&nesting, &at) {
        return Err(refused);
    }
    let Nesting::Holes { outer, reversed } = nesting else {
        return Err(Error::Internal(
            "tspline_fill: a nesting neither refused nor a rim with holes".into(),
        ));
    };
    let mut rim = Vec::new();
    let mut holes = Vec::new();
    for (i, l) in loops.into_iter().enumerate() {
        if i == outer {
            rim = l;
        } else if reversed.get(i).copied().unwrap_or(false) {
            holes.push(l.iter().rev().map(|&(e, along)| (e, !along)).collect());
        } else {
            holes.push(l);
        }
    }
    Ok(RimLoops { rim, holes })
}

/// The picked edges' loops (as [`rim_loops`] walks them), refusing what is no set of closed loops.
fn walk_loops(record: &Brep, edges: &[usize]) -> Result<Vec<Vec<(usize, bool)>>> {
    let mut picked = edges.to_vec();
    picked.sort_unstable();
    picked.dedup();
    if picked.is_empty() {
        return Err(Error::Argument);
    }
    // each vertex's edge ends: (edge, 0 at its start, 1 at its end)
    let mut ends: BTreeMap<u32, Vec<(usize, usize)>> = BTreeMap::new();
    for &e in &picked {
        let edge = record.edges.get(e).ok_or(Error::Argument)?;
        for (end, &v) in edge.vertices.iter().enumerate() {
            ends.entry(v).or_default().push((e, end));
        }
    }
    for (&v, at) in &ends {
        if at.len() % 2 == 1 {
            return Err(declined(format!(
                "the picked edges do not close round an opening: they end at {:?}: pick every edge round the opening",
                point_of(record, v)
            )));
        }
        if at.len() > 2 {
            return Err(declined(format!(
                "{} picked edges meet at {:?}, so they are not loops round one opening (a branch, a rim touching itself, or a hole touching the rim, which Fill does not take yet): pick the edges round one opening, each once",
                at.len(),
                point_of(record, v)
            )));
        }
    }
    let mut used: BTreeSet<usize> = BTreeSet::new();
    let mut loops: Vec<Vec<(usize, bool)>> = Vec::new();
    for &first in &picked {
        if used.contains(&first) {
            continue;
        }
        let mut chain = Vec::new();
        // the edge entered and the end it is entered at
        let (mut e, mut entered) = (first, 0usize);
        loop {
            if !used.insert(e) || chain.len() >= picked.len() {
                return Err(Error::Internal(
                    "tspline_fill: the picked edges' loop walked an edge twice".into(),
                ));
            }
            chain.push((e, entered == 0));
            let out = usize::from(entered == 0);
            let v = record
                .edges
                .get(e)
                .and_then(|x| x.vertices.get(out))
                .copied()
                .ok_or(Error::Argument)?;
            let next = ends
                .get(&v)
                .and_then(|at| at.iter().copied().find(|&x| x != (e, out)))
                .ok_or(Error::Argument)?;
            if next == (first, 0) {
                break;
            }
            (e, entered) = next;
        }
        loops.push(chain);
    }
    if loops.is_empty() {
        return Err(Error::Argument);
    }
    Ok(loops)
}

/// The one body every picked edge is on (`bodies`: each picked edge's body, as the caller numbers
/// them).
///
/// # Errors
/// [`Error::Argument`] for no edge; declined when the edges lie on more than one body.
pub fn rim_on_one_body(bodies: &[usize]) -> Result<usize> {
    let first = *bodies.first().ok_or(Error::Argument)?;
    let distinct: BTreeSet<usize> = bodies.iter().copied().collect();
    if distinct.len() > 1 {
        return Err(declined(format!(
            "the picked edges lie on {} bodies, and Fill fills an opening of one body: stitch the bodies into one first, or pick the edges of one body",
            distinct.len()
        )));
    }
    Ok(first)
}

/// A refusal of the stitch, told as Fill's with the way out (module notes, step 4).
fn not_joined(e: Error) -> Error {
    match e {
        Error::Unsupported(m) => declined(format!(
            "the fill could not be joined to the body: {m}: set Join off to keep the fill as a separate sheet"
        )),
        other => other,
    }
}

/// A rim filled (module notes): [`super::filled_sheet`], then the result with Join on or off.
/// Runs within the current cancel token ([`crate::cancel`]).
///
/// # Errors
/// Those of [`super::filled_sheet`], [`sheet_record`] and the kernel's; with Join on, those of
/// `trim::split_edges` and `stitch::stitch` (its refusals declined with the tip to set Join off),
/// and declined naming the first rim edge the fill could not be glued along, with
/// the same tip; [`Error::NotSolidBecause`] for a solid target whose result is not a proved solid.
pub fn fill(rim: &FillRim<'_>, join: bool) -> Result<FillBody> {
    fill_on(rim, join, None)
}

/// [`fill`] on `cage` where one is given: a cage of the rim's layout as the user has shaped and
/// edited it (its free points moved, its T-mesh split or merged), attached again with the fill's
/// own ties (its locked points fitted to the rim again, step 1) and then sewn or kept apart as
/// [`fill`] does. With `None`, [`fill`]. Deterministic.
///
/// # Errors
/// [`fill`]'s; [`Error::Refused`] for a cage not of the rim's layout (another degree, other charts,
/// a side of the layout that is no side of the cage or runs through other parts).
pub fn fill_on(rim: &FillRim<'_>, join: bool, cage: Option<&TSpline>) -> Result<FillBody> {
    let tolerance = rim.body.tolerance()?;
    let marked = marks::marked(rim)?;
    let cut = marked.rim(rim);
    let filled = match cage {
        Some(cage) => filled_sheet_on(&cut, cage)?,
        None => sheet_of(&cut)?,
    };
    cancelled()?;
    let sheet = sheet_record(&filled.sheet.faces, tolerance)?;
    if !join {
        let (made, _) = Body::from_record(&sheet, true)?;
        let body = finished(&made, Expect::FACES)?;
        let (record, _) = body.to_record()?;
        let history = History {
            faces: record
                .faces
                .iter()
                .map(|_| FaceHistory {
                    change: Change::Generated,
                    origins: Vec::new(),
                })
                .collect(),
            edges: vec![Vec::new(); record.edges.len()],
        };
        return Ok(FillBody {
            filled,
            join,
            body,
            history,
            closed: false,
            pieces: Vec::new(),
            glued: Vec::new(),
        });
    }
    joined(rim, &marked, filled, &sheet, tolerance)
}

/// `body` finished under `expect` (the result contract), its proof kept.
fn finished(body: &Body, expect: Expect) -> Result<Body> {
    let (brep, proof) = run_taking("finish_tspline_fill", &[("brep", body)], |k| {
        finish_proved(k, body.take_held().0, expect)
    })??;
    Ok(Body::held(brep, proof))
}

/// The cuts on the rim (module notes, step 1): each break of each face side the attachment puts on
/// a tied edge (`on_edges`), once per point key, at its corner (the end of its piece's curve), on
/// that edge, in the order of the sides and their breaks.
fn rim_cuts(faces: &[SheetFace], on_edges: &[OnEdge]) -> Result<Vec<EdgeCut>> {
    let defect =
        |what: &str| Error::Internal(format!("tspline_fill: the fill's sides on the rim: {what}"));
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let mut cuts = Vec::new();
    for on in on_edges {
        cancelled()?;
        let face = faces
            .get(on.face)
            .ok_or_else(|| defect("a face reference"))?;
        let breaks = face
            .sides
            .get(on.side)
            .ok_or_else(|| defect("a side reference"))?;
        for (piece, w) in breaks.windows(2).enumerate() {
            let [a, z] = w else { continue };
            if seen.contains(&a.key) && seen.contains(&z.key) {
                continue;
            }
            let (_, seg) = face
                .piece_curve(on.side, piece)
                .map_err(|e| defect(&e.to_string()))?;
            for (key, end) in [(a.key, seg.first()), (z.key, seg.last())] {
                if !seen.insert(key) {
                    continue;
                }
                let p = end
                    .and_then(|h| h.project())
                    .ok_or_else(|| defect("a break with no position"))?;
                cuts.push(EdgeCut {
                    edge: on.edge,
                    at: CutAt::Point([p.x, p.y, p.z]),
                });
            }
        }
    }
    Ok(cuts)
}

/// The target as the sheet is sewn to it (module notes, step 1): split at the fill's breaks (and,
/// for Replace, without its face), with its history over the target.
pub(super) struct Prepared {
    /// Its record.
    pub(super) record: Brep,
    /// Its history over the target's record.
    pub(super) history: History,
    /// Each rim edge the split cut (its target record index, ascending), with its pieces' indices
    /// in `record`, in increasing parameter.
    pub(super) pieces: Vec<(usize, Vec<usize>)>,
}

/// [`fill`] with Join on (module notes, steps 0–6): `marked`, `rim`'s marks cut in.
fn joined(
    rim: &FillRim<'_>,
    marked: &marks::Marked,
    filled: Filled,
    sheet: &Brep,
    tolerance: f64,
) -> Result<FillBody> {
    let base = marked.body(rim);
    let (target, order) = base.to_record()?;
    let solid = read_body("tspline_fill", rim.body, |_, b| is_manifold_solid(b))?;
    let (prepared, _) = split_rim(base, &filled, &target, &order)?;
    let prepared = marked.compose(prepared)?;
    sewn(rim, filled, sheet, tolerance, prepared, solid, false)
}

/// Step 1 (module notes): the rim and the holes of `body` (its record `target`) split at the
/// breaks of the sheet's sides along them; with the split body where a cut made a vertex.
fn split_rim(
    body: &Body,
    filled: &Filled,
    target: &Brep,
    order: &Order,
) -> Result<(Prepared, Option<Body>)> {
    let cuts = rim_cuts(&filled.sheet.faces, &filled.sheet.on_edges)?;
    let split = if cuts.is_empty() {
        None
    } else {
        let made = split_edges(body, order, &cuts)?;
        if made.cuts.contains(&CutMade::Missed) {
            return Err(Error::Internal(
                "tspline_fill: a break of the fill's side lies off the rim edge the attachment put it on".into(),
            ));
        }
        Some(made)
    };
    let (cut_pieces, split) = match split {
        Some(s) => (s.pieces, s.split),
        None => (Vec::new(), None),
    };
    let (record, history, body) = if let Some((body, h)) = split {
        (body.to_record()?.0, h, Some(body))
    } else {
        (target.clone(), unchanged(target), None)
    };
    if history.faces.len() != record.faces.len() || history.edges.len() != record.edges.len() {
        return Err(Error::Internal(
            "tspline_fill: the split's history does not number its result".into(),
        ));
    }
    let pieces = cut_pieces
        .into_iter()
        .map(|(e, list)| (e, list.iter().map(|p| p.edge).collect()))
        .collect();
    Ok((
        Prepared {
            record,
            history,
            pieces,
        },
        body,
    ))
}

/// Replace's result : the target split at the sheet's breaks as Fill's
/// Join splits it, its face `face` (a record index of the target) then removed
/// (`trim::remove_faces`, under `history::recorded_into`: the kept faces and edges each from
/// itself, the face gone), the two histories composed, and the sheet sewn in as Fill's Join sews
/// it. Where the target was a manifold solid the result must close: refused otherwise, naming it.
pub(super) fn sewn_replaced(
    rim: &FillRim<'_>,
    filled: Filled,
    face: usize,
    tolerance: f64,
) -> Result<FillBody> {
    let sheet = sheet_record(&filled.sheet.faces, tolerance)?;
    let (target, order) = rim.body.to_record()?;
    let solid = read_body("tspline_replace", rim.body, |_, b| is_manifold_solid(b))?;
    let (split, split_body) = split_rim(rim.body, &filled, &target, &order)?;
    cancelled()?;
    let base = split_body.as_ref().unwrap_or(rim.body);
    let (_, base_order) = base.to_record()?;
    let in_split = split
        .history
        .faces
        .iter()
        .position(|h| h.origins.as_slice() == [FaceOrigin::Face(face)])
        .ok_or_else(|| Error::Internal("tspline_replace: the split lost the face".into()))?;
    let (opened, removal) = history::recorded_into(base, &base_order, Made::Plain, || {
        remove_faces(base, &base_order, &[in_split])
    })?;
    let (record, _) = opened.to_record()?;
    if removal.faces.len() != record.faces.len() || removal.edges.len() != record.edges.len() {
        return Err(Error::Internal(
            "tspline_replace: the removal's history does not number its result".into(),
        ));
    }
    // the removal's history composed with the split's: over the target
    let mut faces = Vec::with_capacity(removal.faces.len());
    for h in &removal.faces {
        let mut origins: BTreeSet<FaceOrigin> = BTreeSet::new();
        let mut change = h.change;
        for o in &h.origins {
            let FaceOrigin::Face(i) = *o else {
                return Err(Error::Internal(
                    "tspline_replace: a removal that made a face".into(),
                ));
            };
            let before = split.history.faces.get(i).ok_or_else(|| {
                Error::Internal("tspline_replace: a face the split did not make".into())
            })?;
            origins.extend(before.origins.iter().copied());
            if h.change == Change::Kept {
                change = before.change;
            }
        }
        faces.push(FaceHistory {
            change,
            origins: origins.into_iter().collect(),
        });
    }
    let mut edges = Vec::with_capacity(removal.edges.len());
    let mut opened_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (j, from) in removal.edges.iter().enumerate() {
        let mut origins: BTreeSet<usize> = BTreeSet::new();
        for &i in from {
            opened_of.insert(i, j);
            if let Some(o) = split.history.edges.get(i) {
                origins.extend(o.iter().copied());
            }
        }
        edges.push(origins.into_iter().collect());
    }
    let pieces = split
        .pieces
        .iter()
        .map(|(e, list)| {
            list.iter()
                .map(|j| opened_of.get(j).copied())
                .collect::<Option<Vec<usize>>>()
                .map(|l| (*e, l))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| Error::Internal("tspline_replace: a rim piece left with the face".into()))?;
    let prepared = Prepared {
        record,
        history: History { faces, edges },
        pieces,
    };
    sewn(rim, filled, &sheet, tolerance, prepared, solid, solid)
}

/// Steps 2–6 (module notes) on the prepared target: the sheet sewn to it, the glue checked both
/// ways, the history composed, the result finished (a solid where `solid` or the sewing closed
/// one). Where `must_close` the sewing must close a solid: refused otherwise.
fn sewn(
    rim: &FillRim<'_>,
    filled: Filled,
    sheet: &Brep,
    tolerance: f64,
    prepared: Prepared,
    solid: bool,
    must_close: bool,
) -> Result<FillBody> {
    let Prepared {
        record: srec,
        history: by_split,
        pieces: cut_pieces,
    } = prepared;
    let mut rim_edges: Vec<usize> = Vec::new();
    for &(e, _) in rim.chain.iter().chain(rim.holes.iter().flatten()) {
        if !rim_edges.contains(&e) {
            rim_edges.push(e);
        }
    }
    cancelled()?;
    // 2. side by side, 3. sewn with its history
    let part = side_by_side([&srec, sheet])?;
    let (nf, ne) = (srec.faces.len(), srec.edges.len());
    let (both, both_order) = Body::from_record(&part.brep, true)?;
    let mut closed = false;
    let (sewn, sewing) = history::recorded_into(&both, &both_order, Made::Plain, || {
        let (b, c) = stitch(both.copy()?, tolerance).map_err(not_joined)?;
        closed = c;
        Ok(b)
    })?;
    cancelled()?;
    let face_source = |t: usize| part.faces.get(t).map(|&c| c as usize);
    let edge_source = |t: usize| part.edges.get(t).map(|&c| c as usize);
    // 4. every rim piece glued, in loop order
    let mut joined_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (t, &c) in part.edges.iter().enumerate() {
        joined_of.insert(c as usize, t);
    }
    let mut glued = Vec::new();
    for &e in &rim_edges {
        let rim_pieces = by_split
            .edges
            .iter()
            .enumerate()
            .filter(|(_, from)| from.as_slice() == [e])
            .map(|(j, _)| j);
        for j in rim_pieces {
            let found = joined_of.get(&j).and_then(|&tj| {
                sewing.edges.iter().enumerate().find_map(|(r, tags)| {
                    if !tags.contains(&tj) {
                        return None;
                    }
                    tags.iter()
                        .filter_map(|&t| edge_source(t))
                        .find(|&c| c >= ne)
                        .map(|c| (r, c - ne))
                })
            });
            let Some((edge, sheet_edge)) = found else {
                let [a, b] = srec
                    .edges
                    .get(j)
                    .map_or([u32::MAX; 2], |x| x.vertices)
                    .map(|v| point_of(&srec, v));
                return Err(declined(format!(
                    "the fill could not be joined to the body along edge {e} (from {a:?} to {b:?}): set Join off to keep the fill as a separate sheet"
                )));
            };
            glued.push(Glued {
                edge,
                target: e,
                sheet: sheet_edge,
            });
        }
    }
    // and every boundary edge of the sheet glued to the rim
    for (i, e) in sheet.edges.iter().enumerate() {
        if e.uses.len() != 1 {
            continue;
        }
        let found = joined_of.get(&(ne + i)).is_some_and(|&ti| {
            sewing.edges.iter().any(|tags| {
                tags.contains(&ti) && tags.iter().filter_map(|&t| edge_source(t)).any(|c| c < ne)
            })
        });
        if !found {
            let [a, b] = e.vertices.map(|v| point_of(sheet, v));
            return Err(declined(format!(
                "the fill could not be joined to the body along its edge from {a:?} to {b:?}: set Join off to keep the fill as a separate sheet"
            )));
        }
    }
    // 5. the history, composed with the split's
    let mut faces = Vec::with_capacity(sewing.faces.len());
    for fh in &sewing.faces {
        let from: Vec<usize> = fh
            .origins
            .iter()
            .filter_map(|o| match o {
                FaceOrigin::Face(t) => face_source(*t),
                _ => None,
            })
            .filter(|&c| c < nf)
            .collect();
        if from.is_empty() {
            faces.push(FaceHistory {
                change: Change::Generated,
                origins: Vec::new(),
            });
            continue;
        }
        let mut origins: BTreeSet<FaceOrigin> = BTreeSet::new();
        for &c in &from {
            let before = by_split.faces.get(c).ok_or_else(|| {
                Error::Internal("tspline_fill: a face the split did not make".into())
            })?;
            origins.extend(before.origins.iter().copied());
        }
        let change = match (fh.change, from.as_slice()) {
            (Change::Kept, [c]) => by_split.faces.get(*c).map_or(Change::Kept, |h| h.change),
            (other, _) => other,
        };
        faces.push(FaceHistory {
            change,
            origins: origins.into_iter().collect(),
        });
    }
    let mut edges = Vec::with_capacity(sewing.edges.len());
    let mut result_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (r, tags) in sewing.edges.iter().enumerate() {
        let mut from: BTreeSet<usize> = BTreeSet::new();
        for c in tags
            .iter()
            .filter_map(|&t| edge_source(t))
            .filter(|&c| c < ne)
        {
            result_of.insert(c, r);
            if let Some(o) = by_split.edges.get(c) {
                from.extend(o.iter().copied());
            }
        }
        edges.push(from.into_iter().collect());
    }
    let mut pieces = Vec::with_capacity(cut_pieces.len());
    for (e, list) in cut_pieces {
        let made = list
            .iter()
            .map(|p| result_of.get(p).copied())
            .collect::<Option<Vec<usize>>>()
            .ok_or_else(|| Error::Internal("tspline_fill: a rim piece left the result".into()))?;
        pieces.push((e, made));
    }
    // 6. the result contract
    if must_close && !closed {
        return Err(declined(
            "the new surface could not be sewn back into the solid closed: the stitch left an edge of the face's loops open: try other spans or another smoothness on the face's edges, or keep the face".into(),
        ));
    }
    // a cage linear along s or t is C0 across each of its knot lines there: its squares meet at
    // kinks, its shape and not a defect
    let linear = filled.cage.degree().contains(&1);
    let expect = match (solid || closed, linear) {
        (true, true) => Expect::SOLID.allowing_kinks(),
        (true, false) => Expect::SOLID,
        (false, _) => Expect::FACES,
    };
    Ok(FillBody {
        filled,
        join: true,
        body: finished(&sewn, expect)?,
        history: History { faces, edges },
        closed,
        pieces,
        glued,
    })
}

//! Fillets of one radius for each edge, and chamfers: one blend of scx of the picked edges.
//!
//! Each pick is the edge nearest it, and scx blends exactly those edges and the corners between them;
//! a chain of tangent edges is the caller's to pick. What the user chose besides comes as
//! [`BlendChoices`]. Where scx can't keep the far edge of a face as asked, the blend goes past it and
//! says so, as on solidcore.
//!
//! scx's own defaults are for new designs in places. What no one has chosen is asked for here as
//! solidcore builds it ([`options`]), so that a saved design keeps its shape.

mod refusal;
mod warned;

use std::collections::{BTreeMap, BTreeSet};

use scx_blend::{
    BlendAsk, BlendOptions, Blended, Chamfer, EdgeOverflow, InsertError, MadeFace, Size, SurfaceExtension, TraceError, TurnChoice, WallFoot,
};
use scx_bodyq::{Tangency, edge_middle, tangent_all_along, tight_body_box};
use scx_brep::op::{NotHonoured, Warning, WarningKind};
use scx_brep::{Brep, Changes, Document, EdgeId, Entity, FaceId, FaceSide, Origin, VertexId};
use scx_num::error::ErrorKind;
use scx_num::units::Length;
use scx_num::vector3d::Point3;
use scx_surface::blend::Section;
use scx_surface::{Surface, same_surface};
use solidcraft_kernel_api::history::{Change, FaceOrigin, FaceProv};
use solidcraft_kernel_api::op_values::MAX_BLEND_EDGES;
use solidcraft_kernel_api::{
    BackendError, BlendChoices, ChamferCorner, ChamferSide, FilletOverflow, FilletTurn, FirstFace, HeldBody as _, Note, Place, Vec3,
};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::frame::vector;
use crate::history::ALONG;
use crate::picks;
use crate::refusal::{fault, not_asked, sorted, two_faces_at_most};

const FILLET: &str = "fillet";
const CHAMFER: &str = "chamfer";

/// The edges nearest `edges` rounded at `radius`, and the picks whose edge a larger round took away
/// whole.
pub(crate) fn fillet_removing(
    body: &ScxBody,
    edges: &[Vec3],
    radius: f64,
    turn: FilletTurn,
    choices: &BlendChoices,
) -> Result<(ScxBody, Vec<Vec3>), BackendError> {
    sizes_ok(FILLET, edges, &[radius])?;
    let each = picks::edge_of_each(FILLET, body, edges)?;
    no_rounds_meet(body, &each)?;
    let asks = [BlendAsk { edges: once(&each), size: Size::Radius(Length::from_mm(radius)), section: Section::Circle }];
    let made = blend(FILLET, body, &asks, &round_options(turn, choices)?)?;
    let gone = edges.iter().zip(&each).filter(|(_, e)| made.taken.contains(*e)).map(|(p, _)| *p).collect();
    Ok((made.finish(body, Taken::HandedBack)?, gone))
}

/// [`fillet_removing`] for a caller that isn't told of the edges taken away: the body says it.
pub(crate) fn fillet(body: &ScxBody, edges: &[Vec3], radius: f64, turn: FilletTurn, choices: &BlendChoices) -> Result<ScxBody, BackendError> {
    fillet_each(body, edges, &vec![radius; edges.len()], turn, choices)
}

/// The edge nearest each of `edges` rounded at its own of `radii`, in one blend. Of two picks of one
/// edge the last one's radius holds.
pub(crate) fn fillet_each(body: &ScxBody, edges: &[Vec3], radii: &[f64], turn: FilletTurn, choices: &BlendChoices) -> Result<ScxBody, BackendError> {
    if radii.len() != edges.len() {
        return Err(BackendError::Invalid("one radius per edge".into()));
    }
    sizes_ok(FILLET, edges, radii)?;
    let each = picks::edge_of_each(FILLET, body, edges)?;
    no_rounds_meet(body, &each)?;
    let radius_of: BTreeMap<EdgeId, f64> = each.into_iter().zip(radii.iter().copied()).collect();
    // One ask for each radius, so that the rounds of one radius are one blend at their corners.
    let mut edges_of: BTreeMap<u64, Vec<EdgeId>> = BTreeMap::new();
    for (edge, radius) in radius_of {
        edges_of.entry(radius.to_bits()).or_default().push(edge);
    }
    let asks: Vec<BlendAsk> = edges_of
        .into_iter()
        .map(|(radius, edges)| BlendAsk { edges, size: Size::Radius(Length::from_mm(f64::from_bits(radius))), section: Section::Circle })
        .collect();
    let made = blend(FILLET, body, &asks, &round_options(turn, choices)?)?;
    made.finish(body, Taken::Said)
}

/// The edges nearest `edges` chamfered by `distance` along both faces.
pub(crate) fn chamfer(body: &ScxBody, edges: &[Vec3], distance: f64, choices: &BlendChoices) -> Result<ScxBody, BackendError> {
    sizes_ok(CHAMFER, edges, &[distance])?;
    let edges = picks::edges(CHAMFER, body, edges)?;
    let asks = [BlendAsk { edges, size: Size::Chamfer(Chamfer::Equal(Length::from_mm(distance))), section: Section::Chord }];
    blend(CHAMFER, body, &asks, &options(choices)?)?.finish(body, Taken::Said)
}

/// The edges nearest `edges` chamfered by `d1` along the face `first` says, and as `side` says on the
/// other.
pub(crate) fn chamfer_sides(
    body: &ScxBody,
    edges: &[Vec3],
    d1: f64,
    side: ChamferSide,
    first: FirstFace,
    choices: &BlendChoices,
) -> Result<ScxBody, BackendError> {
    match side {
        ChamferSide::Distance(d2) => sizes_ok(CHAMFER, edges, &[d1, d2])?,
        ChamferSide::Angle(angle) => {
            sizes_ok(CHAMFER, edges, &[d1])?;
            if !(angle > 1e-3 && angle < std::f64::consts::PI - 1e-3) {
                return Err(BackendError::Invalid("the chamfer angle must be more than 0° and less than 180°".into()));
            }
        }
    }
    // An ask's first face has to be one of the two at each of its edges.
    let mut by_face: BTreeMap<FaceId, Vec<EdgeId>> = BTreeMap::new();
    let edges = picks::edges(CHAMFER, body, edges)?;
    for &edge in &edges {
        two_faces_at_most(CHAMFER, 0, body, edge)?;
    }
    for (edge, face) in first_faces(body, edges, first)? {
        by_face.entry(face).or_default().push(edge);
    }
    let asks: Vec<BlendAsk> = by_face
        .into_iter()
        .map(|(along, edges)| {
            let size = match side {
                ChamferSide::Distance(d2) => Chamfer::Distances { first: Length::from_mm(d1), second: Length::from_mm(d2), along },
                ChamferSide::Angle(angle) => Chamfer::DistanceAngle { distance: Length::from_mm(d1), angle, along },
            };
            BlendAsk { edges, size: Size::Chamfer(size), section: Section::Chord }
        })
        .collect();
    blend(CHAMFER, body, &asks, &options(choices)?)?.finish(body, Taken::Said)
}

/// Each of `edges` with the face its chamfer's first distance runs along: the one whose outward normal
/// leans most along the direction `first` names (up, where it names none), or the other one with `flip`.
/// Along a chain of tangent edges, and across a face that edges with no such lean share, the distance
/// stays on one side, and where nothing else says it, it goes to the first of an edge's two faces in
/// scx's order. That is solidcore's between two flat faces, but for an enclosed hollow. Beside a curved
/// wall solidcore goes by the way the wall was swept, which isn't read here.
fn first_faces(body: &ScxBody, edges: Vec<EdgeId>, first: FirstFace) -> Result<Vec<(EdgeId, FaceId)>, BackendError> {
    let FirstFace { along, flip, sewn_from } = first;
    if sewn_from.is_some() {
        return Err(not_asked(CHAMFER, "its first distance is to run along the surface a face was sewn from"));
    }
    let (leans, kept) = with_cx(CHAMFER, &Document::default(), |cx| {
        let mut budget = cx.budget();
        let toward = vector(along.unwrap_or(Vec3::Z));
        let failed = |e: TraceError| sorted(CHAMFER, e.kind(), e);
        let lean = |e| Ok((e, scx_blend::edge_faces_along(body.brep(), e, toward, &mut budget, cx.stop).map_err(failed)?));
        let leans = edges.into_iter().map(lean).collect::<Result<Vec<_>, BackendError>>()?;
        let kept = scx_blend::sides_kept_along_chains(body.brep(), &leans).map_err(failed)?;
        Ok((leans, kept))
    })?;
    // Two faces that lean alike are told apart by the surfaces they were sewn from, where a direction is
    // given, round an enclosed hollow by how solidcore's record lists the edge, and beside a curved wall by
    // the way it was swept. None of them is read here.
    let alike = |&&(_, [(_, a), (_, b)]): &&(EdgeId, [(FaceId, f64); 2])| (a - b).abs() <= scx_blend::SIDES_LEAN_APART;
    let untold = |edge| along.is_some() || in_a_hollow(body.brep(), edge) || beside_a_curved_face(body.brep(), edge);
    if leans.iter().filter(alike).any(|&(edge, _)| untold(edge)) {
        return Err(not_asked(CHAMFER, "both faces at an edge lean alike, so which of them takes the first distance can't be told"));
    }
    Ok(leans
        .into_iter()
        .zip(kept)
        .map(|((edge, [(f0, _), (f1, _)]), face)| (edge, if flip { if face == f0 { f1 } else { f0 } } else { face }))
        .collect())
}

/// Whether a face at `edge` isn't flat.
fn beside_a_curved_face(body: &Brep, edge: EdgeId) -> bool {
    let mut faces = body.edge(edge).into_iter().flat_map(|e| e.fins()).filter_map(|fin| body.face(fin.face));
    faces.any(|face| !matches!(face.surface(), Surface::Plane(_)))
}

/// Refuses a round at a corner where earlier rounds of `body` already meet. solidcore makes such a corner
/// anew, as if all of them had been rounded at once, from what it keeps of the earlier rounds. A body scx
/// holds keeps none of that, and rounded as it is its corner has another shape.
fn no_rounds_meet(body: &ScxBody, edges: &[EdgeId]) -> Result<(), BackendError> {
    let brep = body.brep();
    let corners: BTreeSet<VertexId> = edges.iter().filter_map(|&e| brep.edge(e)).flat_map(|e| e.ends()).collect();
    // The edges at each of those corners, with their faces.
    let mut at: BTreeMap<VertexId, Vec<(EdgeId, BTreeSet<FaceId>)>> = BTreeMap::new();
    for edge in brep.edges() {
        for end in BTreeSet::from(edge.ends()).intersection(&corners) {
            at.entry(*end).or_default().push((edge.id(), edge.fins().map(|fin| fin.face).collect()));
        }
    }
    let curved = |f: &FaceId| brep.face(*f).is_some_and(|f| !matches!(f.surface(), Surface::Plane(_)));
    for around in at.values() {
        // What a mitre of two rounds looks like: an edge between two curved faces, one of which at least runs
        // on smoothly into a third face at that corner. Of two radii the larger one can cut that face sharply.
        let seams = around.iter().filter(|(_, faces)| faces.len() == 2 && faces.iter().all(curved));
        for (seam, rounds) in seams {
            let mut smooth = BTreeSet::new();
            for (edge, faces) in around.iter().filter(|(edge, faces)| edge != seam && faces.len() == 2 && !faces.is_disjoint(rounds)) {
                if runs_on(brep, *edge)? {
                    smooth.extend(faces.intersection(rounds).copied());
                }
            }
            if !smooth.is_empty() {
                let why = "earlier rounds meet at the end of a picked edge, and that corner is to be made anew from all of them";
                return Err(BackendError::Located { error: Box::new(not_asked(FILLET, why)), at: vec![warned::edge(body, *seam)] });
            }
        }
    }
    Ok(())
}

/// Whether the faces at `edge` run on smoothly into each other there. Where scx can't tell they may.
fn runs_on(body: &Brep, edge: EdgeId) -> Result<bool, BackendError> {
    with_cx(FILLET, &Document::default(), |cx| {
        let mut budget = cx.budget();
        match tangent_all_along(body, edge, picks::SMOOTH, &mut budget, cx.stop) {
            Ok(tangency) => Ok(!matches!(tangency, Tangency::NotTangent { .. })),
            Err(e) if matches!(e.kind(), ErrorKind::Cancelled) => Err(sorted(FILLET, e.kind(), e)),
            Err(_) => Ok(true),
        }
    })
}

/// Whether `edge` is on the wall of a hollow that the material encloses.
fn in_a_hollow(body: &Brep, edge: EdgeId) -> bool {
    let mut faces = body.edge(edge).into_iter().flat_map(|e| e.fins()).filter_map(|fin| body.face(fin.face));
    faces.any(|face| {
        [FaceSide::Front, FaceSide::Back].into_iter().any(|side| {
            let region = face.shell(side).region();
            !region.is_solid() && !region.is_outside()
        })
    })
}

/// What every blend takes besides its edges and sizes: the user's choices, and where there is none,
/// what solidcore builds.
fn options(choices: &BlendChoices) -> Result<BlendOptions, BackendError> {
    // By all its fields: a choice added later has to be looked at here.
    let &BlendChoices { overflow, chamfer_corner } = choices;
    Ok(BlendOptions {
        edge_overflow: match overflow {
            FilletOverflow::KeepEdges => EdgeOverflow::KeepEdges,
            FilletOverflow::RollPast => EdgeOverflow::RollPast,
            FilletOverflow::RideEdges => {
                return Err(BackendError::Unsupported("scx rolls no round along a sharp edge its contact line crosses".into()));
            }
        },
        chamfer_corner: match chamfer_corner {
            ChamferCorner::Mitre => scx_blend::ChamferCorner::Mitre,
            ChamferCorner::Facet => scx_blend::ChamferCorner::Facet,
        },
        // Where a filled and a cut edge meet beside a sharp one: one flat face, not a cut through the fill.
        mixed_chamfers: scx_blend::MixedChamfers::Flat,
        // Two chamfers wider than the flat between them: a ridge, not one plane.
        chamfers_meet: scx_blend::ChamfersMeet::Ridge,
        // A round that ends on a curved face stopping at the wall: on that face carried on.
        surface_extension: SurfaceExtension::FollowUnlessLevel,
        ..BlendOptions::default()
    })
}

/// [`options`] for rounds that turn at side edges as `turn` says.
fn round_options(turn: FilletTurn, choices: &BlendChoices) -> Result<BlendOptions, BackendError> {
    let turn = match turn {
        FilletTurn::Mitre => TurnChoice::Mitre,
        FilletTurn::Swept => TurnChoice::Swept,
        FilletTurn::Auto => TurnChoice::Auto,
        FilletTurn::MitreFirst => TurnChoice::MitreFirst,
    };
    Ok(BlendOptions { turn, ..options(choices)? })
}

/// Who tells of the picks that a larger one of the same blend took away whole.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Taken {
    /// The body, in a note.
    Said,
    /// The caller, which gets them back.
    HandedBack,
}

/// A blend scx made, before it is taken over.
struct Made {
    what: &'static str,
    blended: Blended,
    /// The asked edges that a larger one of the same blend took away whole.
    taken: BTreeSet<EdgeId>,
    /// The asked edges that are gone without a face of their own, and scx doesn't say why.
    lost: Vec<EdgeId>,
    /// Whether an edge was asked kept and had to be given up.
    gave_up_edge: bool,
}

/// `asks` blended on `body`.
fn blend(what: &'static str, body: &ScxBody, asks: &[BlendAsk], opts: &BlendOptions) -> Result<Made, BackendError> {
    for &edge in asks.iter().flat_map(|a| &a.edges) {
        two_faces_at_most(what, 0, body, edge)?;
    }
    let run = |opts: &BlendOptions| with_cx(what, &Document::default(), |cx| Ok(scx_blend::blend_with(body.brep(), asks, opts, cx)));
    // A chamfer wider than the floor it runs on: on solidcore it ends at the floor's far edge where edges are
    // kept, one wall stands along all of it and no other edge is picked. Otherwise it cuts on under a wall,
    // and stops at some parts that stand on the floor.
    let attempt = |opts: &BlendOptions| {
        let stopped = run(opts)?;
        if what != CHAMFER {
            return Ok(stopped);
        }
        let keeps = opts.edge_overflow != EdgeOverflow::RollPast;
        if keeps && stopped.is_err() {
            return Ok(stopped);
        }
        let under = run(&BlendOptions { wall_foot: WallFoot::CutUnder, ..opts.clone() })?;
        Ok(match (stopped, under) {
            (_, Err(e)) if cut_short(&e) => Err(e),
            (Ok(stopped), Ok(under)) if same_shape(&stopped.done.body, &under.done.body) => Ok(stopped),
            (Ok(stopped), Ok(under)) if keeps && ends_at_the_foot(asks, &stopped, &under) => Ok(stopped),
            // Which of the two the chamfer reached isn't told, so only a body where nothing stands on a
            // face is cut under.
            (_, Ok(under)) if body.brep().faces().all(|f| f.loops().len() < 2) => Ok(under),
            (Ok(_), _) => {
                return Err(not_asked(
                    what,
                    "the chamfer is wider than the face beside its edge, and it can't be told whether it is to cut on under what stands behind",
                ));
            }
            (Err(e), _) => Err(e),
        })
    };
    let several_sizes = asks.iter().any(|a| matches!(a.size, Size::Chamfer(Chamfer::Distances { .. } | Chamfer::DistanceAngle { .. })));
    let refused = |e: &InsertError| refusal::of(what, several_sizes, body, e);
    let (blended, gave_up_edge) = match attempt(opts)? {
        Ok(blended) => (blended, false),
        // Keeping the edge is a wish: where it can't be, the blend goes past it, and says so. Where
        // that fails too, the first refusal is the one that answers what was asked. Where it was cut short,
        // nobody knows whether it fails.
        Err(e @ InsertError::KeptEdge { .. }) if !cut_short(&e) => {
            let past = BlendOptions { edge_overflow: EdgeOverflow::RollPast, ..opts.clone() };
            (attempt(&past)?.map_err(|past| refused(if cut_short(&past) { &past } else { &e }))?, true)
        }
        Err(e) => return Err(refused(&e)),
    };
    if let Some(e) = refusal::at_another_size(body, &blended.done.report.warnings) {
        return Err(e);
    }
    let taken: BTreeSet<EdgeId> = blended
        .done
        .report
        .warnings
        .iter()
        .filter_map(|w| match (w.kind, w.entity) {
            (WarningKind::PickNotHonoured { why: NotHonoured::TakenByRound { .. } }, Entity::Edge(e)) => Some(e),
            _ => None,
        })
        .collect();
    // An edge that got no face is gone with a larger blend, and scx says so. One that is still there was
    // passed over, which is a fault; one that is gone without a word is told of with the body.
    let faced: BTreeSet<EdgeId> = blended.made.iter().map(MadeFace::edge).collect();
    let without = asks.iter().flat_map(|a| &a.edges).copied().filter(|e| !faced.contains(e) && !taken.contains(e));
    let (left, lost): (Vec<EdgeId>, Vec<EdgeId>) = without.partition(|&e| blended.done.body.edge(e).is_some());
    let at = |error, edges: &[EdgeId]| BackendError::Located { error: Box::new(error), at: edges.iter().map(|&e| warned::edge(body, e)).collect() };
    if !left.is_empty() {
        return Err(at(fault(what, format_args!("{} of the picked edges are as they were", left.len())), &left));
    }
    if faced.is_empty() {
        let name = if what == FILLET { "round" } else { what };
        let why = format!("none of the picked edges has a {name}: they are gone from the body, and scx doesn't say why");
        return Err(at(fault(what, why), &asks.iter().flat_map(|a| &a.edges).copied().collect::<Vec<_>>()));
    }
    Ok(Made { what, blended, taken, lost, gave_up_edge })
}

/// Whether scx stopped before it knew: on a cancel, or at the most work one call may take.
fn cut_short(e: &InsertError) -> bool {
    matches!(e.kind(), ErrorKind::Cancelled | ErrorKind::Exhausted)
}

/// Whether two blends of one body came out as the same shape: as many faces, edges and corners, and every
/// edge with its ends and its middle in the same places. On curved walls two blends can be one shape and still
/// not be the same to the bit.
fn same_shape(a: &Brep, b: &Brep) -> bool {
    let near = |p: Point3, q: Point3| [p.x - q.x, p.y - q.y, p.z - q.z].iter().all(|d| d.abs() < 1e-6);
    let places = |body: &Brep, e: EdgeId| {
        let ends = body.edge(e).into_iter().flat_map(|e| e.ends()).map(|v| body.vertex(v).map(|v| v.point()));
        ends.chain([edge_middle(body, e)]).collect::<Option<Vec<Point3>>>()
    };
    let alike = |a: Option<Vec<Point3>>, b: Option<Vec<Point3>>| match (a, b) {
        (Some(a), Some(b)) => a.len() == b.len() && a.into_iter().zip(b).all(|(p, q)| near(p, q)),
        _ => false,
    };
    a.same_content(b)
        || ((a.faces().len(), a.edges().len(), a.vertices().len()) == (b.faces().len(), b.edges().len(), b.vertices().len())
            && a.edges().zip(b.edges()).all(|(x, y)| alike(places(a, x.id()), places(b, y.id()))))
}

/// Whether `asks` is one edge, and its chamfer ends at a far edge in `stopped` that it goes past in `under`:
/// that edge is the foot of a wall.
fn ends_at_the_foot(asks: &[BlendAsk], stopped: &Blended, under: &Blended) -> bool {
    let ends = |made: &Blended| -> BTreeSet<(EdgeId, EdgeId)> {
        let at = |w: &Warning| match (w.kind, w.entity) {
            (WarningKind::PickNotHonoured { why: NotHonoured::DistanceStopsAtEdge { edge } }, Entity::Edge(pick)) => Some((pick, edge)),
            _ => None,
        };
        made.done.report.warnings.iter().filter_map(at).collect()
    };
    let (stopped, under) = (ends(stopped), ends(under));
    let picks: BTreeSet<EdgeId> = asks.iter().flat_map(|a| &a.edges).copied().collect();
    picks.len() == 1 && stopped.difference(&under).any(|(at, _)| picks.contains(at))
}

impl Made {
    /// The body made from `body`, with its history and what is to be said of it: the picks with no blend
    /// of their own first, then scx's own warnings.
    fn finish(self, body: &ScxBody, taken: Taken) -> Result<ScxBody, BackendError> {
        let what = self.what;
        let name = if what == FILLET { "round" } else { what };
        let places = |edges: &mut dyn Iterator<Item = EdgeId>| edges.map(|e| warned::edge(body, e)).collect::<Vec<_>>();
        let mut notes = Vec::new();
        if taken == Taken::Said && !self.taken.is_empty() {
            let text = format!("a larger {name} took a picked edge away whole, so that edge has no {name} of its own");
            notes.push(Note { text, at: places(&mut self.taken.iter().copied()) });
        }
        if !self.lost.is_empty() {
            let text = format!("a picked edge is gone without a {name} of its own");
            notes.push(Note { text, at: places(&mut self.lost.iter().copied()) });
        }
        let done = self.blended.done;
        if done.body.faces().len() == 0 {
            return Err(BackendError::Invalid(format!("the {} leaves nothing of the body", self.what)));
        }
        notes.extend(warned::notes(self.what, body, &done.body, &done.report.warnings, self.gave_up_edge)?);
        let put_back = put_back(self.what, body, &done.body, &done.changes)?;
        let own = |f: FaceId| {
            let origins = vec![FaceOrigin::Face { operand: 0, face: *put_back.get(&f)? }];
            Some(FaceProv { origins, change: Change::Modified })
        };
        let made = ScxBody::from_operands(done.body, &done.changes, &[body], own)?;
        if let Some(at) = touches(made.brep()) {
            let error = BackendError::Failed(format!(
                "the {name} only touches another part of the body along a line, which SolidCraft can't read from scx yet: try a slightly larger or smaller size"
            ));
            return Err(BackendError::Located { error: Box::new(error), at: vec![Place { edge: None, ..warned::edge(&made, at) }] });
        }
        // A surface that can't be handed on would leave a body that nothing can show or measure.
        if let Some(Err(e)) = made.to_neutral() {
            return Err(e);
        }
        Ok(made.with_notes(notes))
    }
}

/// The faces of `made` that scx names no origin of, each with the face of `body` it was, by number. scx
/// takes a hole or a boss that a wide blend runs over off the body and puts it back, and then calls its
/// faces new (<https://github.com/tangency-labs/scx/issues/1077>). Such a face is the one of `body` on the
/// same surface. Of several there it is the one that is gone, and of several gone the one that it still
/// shares an edge with ([`still_along`]).
///
/// # Errors
/// More than one face it can be, or none of several: the blend is refused, with the place.
fn put_back(what: &str, body: &ScxBody, made: &Brep, changes: &Changes) -> Result<BTreeMap<FaceId, usize>, BackendError> {
    let faces = &changes.faces;
    let unnamed = |f: FaceId| faces.origins(f).is_some_and(|from| from.iter().all(|o| matches!(o, Origin::Free)));
    let new: Vec<_> = made.faces().filter(|f| unnamed(f.id())).collect();
    let mut was = BTreeMap::new();
    if new.is_empty() {
        return Ok(was);
    }
    let doc = Document::default();
    let over = with_cx(what, &doc, |cx| tight_body_box(body.brep(), cx).map_err(|e| sorted(what, e.kind(), e)))?;
    let gone: BTreeSet<FaceId> = faces.removed.iter().copied().collect();
    for face in new {
        let there: Vec<FaceId> =
            body.brep().faces().filter(|old| same_surface(old.surface(), face.surface(), &over, doc.resolution())).map(|old| old.id()).collect();
        let old = if let [one] = there[..] {
            Some(one)
        } else {
            let went: Vec<FaceId> = there.into_iter().filter(|f| gone.contains(f)).collect();
            match went[..] {
                [] => None,
                [one] => Some(one),
                _ => {
                    let along = still_along(what, body.brep(), &went, made, face.id())?;
                    let [one] = along[..] else {
                        let error =
                            not_asked(what, "the blend runs over a part that is put back after it, and which of its faces is which can't be told");
                        let at = went.iter().map(|&f| warned::face(body, f)).collect();
                        return Err(BackendError::Located { error: Box::new(error), at });
                    };
                    Some(one)
                }
            }
        };
        if let Some(old) = old {
            let number = usize::try_from(body.ids().face(old)?).map_err(|_| fault(what, "a body with too many faces to number"))?;
            was.insert(face.id(), number);
        }
    }
    Ok(was)
}

/// Those of the faces `were` of `before`, all on one surface, that face `new` of `after` still has an edge
/// of: the middle of one of its edges lies on an edge that only that one of them had.
fn still_along(what: &str, before: &Brep, were: &[FaceId], after: &Brep, new: FaceId) -> Result<Vec<FaceId>, BackendError> {
    let edges = |body: &Brep, f: FaceId| body.face(f).into_iter().flat_map(|f| f.uses()).map(|u| u.edge().id()).collect::<BTreeSet<EdgeId>>();
    let middles: Vec<Point3> = edges(after, new).into_iter().filter_map(|e| edge_middle(after, e)).collect();
    let had: Vec<(FaceId, BTreeSet<EdgeId>)> = were.iter().map(|&f| (f, edges(before, f))).collect();
    with_cx(what, &Document::default(), |cx| {
        let mut budget = cx.budget();
        let mut along = Vec::new();
        for (f, own) in &had {
            let alone = own.iter().filter(|e| !had.iter().any(|(other, theirs)| other != f && theirs.contains(e)));
            let mut near = false;
            for (&e, &p) in alone.flat_map(|e| middles.iter().map(move |p| (e, p))) {
                let away = scx_bodyq::edge_distance(before, e, p, &mut budget, cx.stop).map_err(|e| sorted(what, e.kind(), e))?;
                near |= away.mm() <= ALONG;
            }
            if near {
                along.push(*f);
            }
        }
        Ok(along)
    })
}

/// An edge that lies in a face and bounds nothing of it, if `body` has one: a loop that runs there and
/// back. scx holds so a hollow that the blend's face touches along an edge.
fn touches(body: &Brep) -> Option<EdgeId> {
    body.edges().map(|e| (e.id(), e.fins().map(|fin| fin.face).collect::<Vec<_>>())).find_map(|(edge, faces)| {
        let twice = |f: FaceId| faces.iter().filter(|&&other| other == f).count() > 1;
        // A seam of a closed face is twice in its face too, but with no other face at it.
        (faces.len() > 2 && faces.iter().any(|&f| twice(f))).then_some(edge)
    })
}

/// Each of `edges` once, in the order first named.
fn once(edges: &[EdgeId]) -> Vec<EdgeId> {
    let mut seen = BTreeSet::new();
    edges.iter().copied().filter(|e| seen.insert(*e)).collect()
}

/// Refuses picks and sizes that solidcore refuses too.
fn sizes_ok(what: &str, edges: &[Vec3], sizes: &[f64]) -> Result<(), BackendError> {
    if edges.is_empty() || edges.len() > MAX_BLEND_EDGES {
        return Err(BackendError::Invalid(format!("{what}: select 1…{MAX_BLEND_EDGES} edges")));
    }
    if sizes.iter().any(|s| !(*s > 1e-6 && *s < 1e6)) {
        return Err(BackendError::Invalid(format!("{what}: each size must be more than 0.000001 mm and less than 1000000 mm")));
    }
    Ok(())
}

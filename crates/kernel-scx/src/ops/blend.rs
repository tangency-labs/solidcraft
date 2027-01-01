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

use scx_blend::{BlendAsk, BlendOptions, Blended, Chamfer, EdgeOverflow, InsertError, MadeFace, Size, SurfaceExtension, TraceError, TurnChoice};
use scx_brep::op::{NotHonoured, WarningKind};
use scx_brep::{Document, EdgeId, Entity, FaceId, Origin};
use scx_num::error::ErrorKind;
use scx_num::units::Length;
use scx_surface::blend::Section;
use solidcraft_kernel_api::history::{Change, FaceOrigin, FaceProv};
use solidcraft_kernel_api::op_values::MAX_BLEND_EDGES;
use solidcraft_kernel_api::{
    BackendError, BlendChoices, ChamferCorner, ChamferSide, FilletOverflow, FilletTurn, FirstFace, HeldBody as _, Note, Vec3,
};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::frame::vector;
use crate::picks;
use crate::refusal::{fault, not_asked, sorted};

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
    let asks = [BlendAsk { edges: once(&each), size: Size::Radius(Length::from_mm(radius)), section: Section::Circle }];
    let made = blend(FILLET, body, &asks, &round_options(turn, choices)?)?;
    let gone = edges.iter().zip(&each).filter(|(_, e)| made.taken.contains(*e)).map(|(p, _)| *p).collect();
    Ok((made.finish(body, Vec::new())?, gone))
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
    let radius_of: BTreeMap<EdgeId, f64> = picks::edge_of_each(FILLET, body, edges)?.into_iter().zip(radii.iter().copied()).collect();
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
    let taken = made.taken.iter().map(|&e| warned::edge(body, e)).collect::<Vec<_>>();
    let said = if taken.is_empty() {
        Vec::new()
    } else {
        vec![Note { text: "a larger round took a picked edge away whole, so that edge has no round of its own".into(), at: taken }]
    };
    made.finish(body, said)
}

/// The edges nearest `edges` chamfered by `distance` along both faces.
pub(crate) fn chamfer(body: &ScxBody, edges: &[Vec3], distance: f64, choices: &BlendChoices) -> Result<ScxBody, BackendError> {
    sizes_ok(CHAMFER, edges, &[distance])?;
    let edges = picks::edges(CHAMFER, body, edges)?;
    let asks = [BlendAsk { edges, size: Size::Chamfer(Chamfer::Equal(Length::from_mm(distance))), section: Section::Chord }];
    blend(CHAMFER, body, &asks, &options(choices)?)?.finish(body, Vec::new())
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
    for (edge, face) in first_faces(body, picks::edges(CHAMFER, body, edges)?, first)? {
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
    blend(CHAMFER, body, &asks, &options(choices)?)?.finish(body, Vec::new())
}

/// Each of `edges` with the face its chamfer's first distance runs along: the one whose outward normal
/// leans most along the direction `first` names (up, where it names none), or the other one with `flip`.
/// Along a chain of tangent edges, and across a face that edges with no such lean share, the distance
/// stays on one side, and where nothing else says it, it goes to the first of an edge's two faces in
/// scx's order, which is solidcore's.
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
    // Along a direction of its own, two faces that lean alike are told apart by the surfaces they were
    // sewn from, which isn't read here.
    let alike = |(_, [(_, a), (_, b)]): &(EdgeId, [(FaceId, f64); 2])| (a - b).abs() <= scx_blend::SIDES_LEAN_APART;
    if along.is_some() && leans.iter().any(alike) {
        return Err(not_asked(CHAMFER, "both faces at an edge lean alike, so which of them takes the first distance can't be told"));
    }
    Ok(leans
        .into_iter()
        .zip(kept)
        .map(|((edge, [(f0, _), (f1, _)]), face)| (edge, if flip { if face == f0 { f1 } else { f0 } } else { face }))
        .collect())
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

/// A blend scx made, before it is taken over.
struct Made {
    what: &'static str,
    blended: Blended,
    /// The asked edges that a larger round of the same blend took away whole.
    taken: BTreeSet<EdgeId>,
    /// Whether an edge was asked kept and had to be given up.
    gave_up_edge: bool,
}

/// `asks` blended on `body`.
fn blend(what: &'static str, body: &ScxBody, asks: &[BlendAsk], opts: &BlendOptions) -> Result<Made, BackendError> {
    let attempt = |opts: &BlendOptions| with_cx(what, &Document::default(), |cx| Ok(scx_blend::blend_with(body.brep(), asks, opts, cx)));
    let several_sizes = asks.iter().any(|a| matches!(a.size, Size::Chamfer(Chamfer::Distances { .. } | Chamfer::DistanceAngle { .. })));
    let refused = |e: &InsertError| refusal::of(what, several_sizes, body, e);
    let (blended, gave_up_edge) = match attempt(opts)? {
        Ok(blended) => (blended, false),
        // Keeping the edge is a wish: where it can't be, the blend goes past it, and says so. Where
        // that fails too, the first refusal is the one that answers what was asked.
        Err(e @ InsertError::KeptEdge { .. }) if !matches!(e.kind(), ErrorKind::Cancelled | ErrorKind::Exhausted) => {
            let past = BlendOptions { edge_overflow: EdgeOverflow::RollPast, ..opts.clone() };
            (attempt(&past)?.map_err(|_| refused(&e))?, true)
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
    // An edge that got no face is gone with a larger blend, or is a piece of an edge that got one.
    // One that is still there was passed over, which nothing may hide.
    let faced: BTreeSet<EdgeId> = blended.made.iter().map(MadeFace::edge).collect();
    let passed_over = |e: &&EdgeId| !faced.contains(*e) && !taken.contains(*e) && blended.done.body.edge(**e).is_some();
    let left = asks.iter().flat_map(|a| &a.edges).filter(passed_over).count();
    if left > 0 || faced.is_empty() {
        return Err(fault(what, format_args!("{left} of the picked edges are as they were")));
    }
    Ok(Made { what, blended, taken, gave_up_edge })
}

impl Made {
    /// The body made from `body`, with its history and what is to be said of it: `said` first, then
    /// scx's own warnings.
    fn finish(self, body: &ScxBody, said: Vec<Note>) -> Result<ScxBody, BackendError> {
        let done = self.blended.done;
        if done.body.faces().len() == 0 {
            return Err(BackendError::Invalid(format!("the {} leaves nothing of the body", self.what)));
        }
        let mut notes = said;
        notes.extend(warned::notes(self.what, body, &done.body, &done.report.warnings, self.gave_up_edge)?);
        // Where the blend is wider than a face beside it, scx cuts the body with a tool: the changes then
        // say of its face only that it is new, and the blend itself which edge it was made along.
        let along: BTreeMap<FaceId, EdgeId> = self.blended.made.iter().map(|m| (m.face(), m.edge())).collect();
        let own = |f: FaceId| {
            let untold = done.changes.faces.origins(f)?.iter().all(|o| matches!(o, Origin::Free));
            let edge = body.ids().edge(*along.get(&f).filter(|_| untold)?).ok()?;
            Some(FaceProv { origins: vec![FaceOrigin::Edge { operand: 0, edge: usize::try_from(edge).ok()? }], change: Change::Generated })
        };
        let made = ScxBody::from_operands(done.body, &done.changes, &[body], own)?;
        // A surface that can't be handed on would leave a body that nothing can show or measure.
        if let Some(Err(e)) = made.to_neutral() {
            return Err(e);
        }
        Ok(made.with_notes(notes))
    }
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

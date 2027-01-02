//! Fillets with a radius per edge. SMLib rounds every picked edge at its own radius in one
//! blend, with the corners where the rounds meet: an end in the face beyond, two rounds trimming
//! each other, or a corner patch where three meet.
//!
//! A later round at a corner where earlier rounds already meet in a mitre (the owner's ruling of
//! 2026-10-30) makes the corner all of them would have made rounded at once: one smooth patch,
//! the mitre gone. A body made by constant-radius rounds keeps what they were made on and which
//! edges they rounded at which radius ([`Rounds`]); a later round reaching such a corner
//! ([`later_corners`]) blends the earlier rounds' edges, from the earliest of the rounds that
//! meet there on, with the new edges in one SMLib blend of the body before them, and the result's
//! history is put over the body the later round was given ([`rebase`]): an earlier round's face
//! is that face, trimmed anew; the corner patch, and every face the new edges make, is the later
//! round's. The mitre's seam is no edge to round on its own: picked (a tangent chain reaches it
//! from the new edge), it only says the corner is blended again.

use std::collections::BTreeSet;

use solidcore_record::Vec3;

use crate::body::Body;
use crate::history::{Change, EdgeOrigin, EdgeProv, FaceOrigin, FaceProv, History};
use crate::{KernelError, Result};

/// The constant-radius rounds that made a body ([`crate::fillet`], [`fillet_radii`]): the body
/// they were made on, each edge they rounded (its index in that body's edge order) with its
/// radius, and how those rounds turn at sharp side edges. The body's history is over `before`.
#[derive(Clone, Debug)]
pub(crate) struct Rounds {
    pub(crate) before: Body,
    pub(crate) edges: Vec<(usize, f64)>,
    pub(crate) turn: crate::FilletTurn,
    /// The body's history over `before`, where it is not the body's own: a moved copy's own
    /// history is over the body it was moved from (what its faces are named by).
    pub(crate) step: Option<std::sync::Arc<History>>,
}

/// A body's record of its rounds: the rounds that made it, or those of a body it is a copy of,
/// moved or mirrored ([`moved_rounds`]).
#[derive(Debug)]
pub(crate) enum RoundsOf {
    Made(Box<Rounds>),
    Moved(Box<MovedRounds>),
}

/// The rounds of a body moved or mirrored by a matrix that keeps lengths, made when a later round
/// first asks for them: the body before them moved the same way (with its own rounds), the
/// rounded edges and the rounds' history renumbered to the moved bodies' faces and edges.
#[derive(Debug)]
pub(crate) struct MovedRounds {
    /// The body that was moved, with its rounds and its own history (over the body before its
    /// rounds, unless those carry a step). A saved model keeps it, with `matrix`, and moves its
    /// rounds again when read ([`Body::with_rounds_moved_from`]).
    from: Body,
    /// The move's history: the moved body over the body that was moved.
    moved: std::sync::Arc<History>,
    matrix: [[f64; 4]; 4],
    made: std::sync::OnceLock<Option<Rounds>>,
}

impl RoundsOf {
    /// The rounds: made, or moved now if they were not yet; `None` where the move could not
    /// carry them (the body before them did not move, or its faces and edges are not its own).
    pub(crate) fn get(&self) -> Option<&Rounds> {
        match self {
            RoundsOf::Made(r) => Some(r.as_ref()),
            RoundsOf::Moved(m) => m.made.get_or_init(|| m.make()).as_ref(),
        }
    }

    /// The rounds that made the body itself (over its own history), not ones a move carried.
    pub(crate) fn made(&self) -> Option<&Rounds> {
        match self {
            RoundsOf::Made(r) => Some(r.as_ref()),
            RoundsOf::Moved(_) => None,
        }
    }

    /// The body a move carried these rounds from, and the move's matrix; `None` for rounds made.
    pub(crate) fn moved_from(&self) -> Option<(&Body, [[f64; 4]; 4])> {
        match self {
            RoundsOf::Made(_) => None,
            RoundsOf::Moved(m) => Some((&m.from, m.matrix)),
        }
    }
}

/// Each result item's one operand item, for a history that keeps every face and edge of its one
/// operand (`counts`) as one of its own (a move), with the inverse: `None` for any other.
pub(crate) type Renumbering = [(Vec<usize>, Vec<usize>); 2];
pub(crate) fn renumbering(h: &History, counts: (usize, usize)) -> Option<Renumbering> {
    let faces = h.faces.iter().map(|f| match f.origins.as_slice() {
        [FaceOrigin::Face { operand: 0, face }] => Some(*face),
        _ => None,
    });
    let edges = h.edges.iter().map(|e| match e.origins.as_slice() {
        [EdgeOrigin::Edge { operand: 0, edge }] => Some(*edge),
        _ => None,
    });
    let one = |from: Vec<Option<usize>>, n: usize| -> Option<(Vec<usize>, Vec<usize>)> {
        let from: Vec<usize> = from.into_iter().collect::<Option<_>>()?;
        let mut to = vec![usize::MAX; n];
        if from.len() != n {
            return None;
        }
        for (i, j) in from.iter().enumerate() {
            let slot = to.get_mut(*j)?;
            if *slot != usize::MAX {
                return None;
            }
            *slot = i;
        }
        Some((from, to))
    };
    if h.operands != 1 {
        return None;
    }
    Some([one(faces.collect(), counts.0)?, one(edges.collect(), counts.1)?])
}

impl MovedRounds {
    fn make(&self) -> Option<Rounds> {
        let r = self.from.rounds.as_deref()?.get()?;
        let step = r.step.as_deref().or(self.from.history()).filter(|h| h.operands == 1)?;
        let before = match crate::ops::transform_matrix(&r.before, self.matrix) {
            Ok(b) => b,
            Err(e) => {
                log::debug!("rounds not carried by a move: {e}");
                return None;
            }
        };
        let [(_, face_a), (_, edge_a)] = renumbering(before.history()?, (r.before.face_count(), r.before.edge_count()))?;
        let [(face_b, face_b_to), (edge_b, _)] = renumbering(&self.moved, (step.faces.len(), step.edges.len()))?;
        let to = |map: &[usize], i: usize| map.get(i).copied();
        let face = |o: FaceOrigin| -> Option<FaceOrigin> {
            Some(match o {
                FaceOrigin::Face { operand: 0, face } => FaceOrigin::Face { operand: 0, face: to(&face_a, face)? },
                FaceOrigin::Offset { operand: 0, face } => FaceOrigin::Offset { operand: 0, face: to(&face_a, face)? },
                FaceOrigin::Edge { operand: 0, edge } => FaceOrigin::Edge { operand: 0, edge: to(&edge_a, edge)? },
                o @ (FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. }) => o,
                _ => return None,
            })
        };
        let mut faces = Vec::with_capacity(face_b.len());
        for f in &face_b {
            let p = step.faces.get(*f)?;
            let origins: BTreeSet<FaceOrigin> = p.origins.iter().map(|o| face(*o)).collect::<Option<_>>()?;
            faces.push(FaceProv { origins: origins.into_iter().collect(), change: p.change });
        }
        let mut edges = Vec::with_capacity(edge_b.len());
        for e in &edge_b {
            let p = step.edges.get(*e)?;
            let mut origins: BTreeSet<EdgeOrigin> = BTreeSet::new();
            for o in &p.origins {
                origins.insert(match o {
                    EdgeOrigin::Edge { operand: 0, edge } => EdgeOrigin::Edge { operand: 0, edge: to(&edge_a, *edge)? },
                    EdgeOrigin::Meet { a, b } => EdgeOrigin::meet(a.try_map(|o| face(o).ok_or(())).ok()?, b.try_map(|o| face(o).ok_or(())).ok()?),
                    EdgeOrigin::Edge { .. } => return None,
                });
            }
            let faces = p.faces.iter().map(|f| to(&face_b_to, *f)).collect::<Option<_>>()?;
            edges.push(EdgeProv { faces, origins: origins.into_iter().collect() });
        }
        let step = History { operands: 1, faces, edges };
        step.check_counts((face_b.len(), edge_b.len()), &[(before.face_count(), before.edge_count())]).ok()?;
        let edges = r.edges.iter().map(|(e, radius)| Some((to(&edge_a, *e)?, *radius))).collect::<Option<_>>()?;
        Some(Rounds { before, edges, turn: r.turn, step: Some(std::sync::Arc::new(step)) })
    }
}

/// `moved`, `body` moved by `matrix`, with `body`'s rounds carried when the matrix keeps lengths
/// (a rigid motion or a reflection: the rounds are the same rounds there), so a later round at a
/// corner where they meet blends them again as on `body`. They are moved when first asked for.
pub(crate) fn moved_rounds(body: &Body, mut moved: Body, matrix: [[f64; 4]; 4]) -> Body {
    let (Some(_), Some(history)) = (body.rounds.as_ref(), moved.history.clone()) else { return moved };
    if !crate::placement::keeps_lengths(&matrix) {
        return moved;
    }
    let carried = MovedRounds { from: body.clone(), moved: history, matrix, made: std::sync::OnceLock::new() };
    moved.rounds = Some(std::sync::Arc::new(RoundsOf::Moved(Box::new(carried))));
    moved
}

/// A later round at corners where earlier rounds meet ([`later_corners`]): what is blended in
/// one go, and what puts its history over the body the later round was given.
pub(crate) struct Later {
    /// The body before the earliest of the rounds that meet at the new edges' corners.
    pub(crate) base: Body,
    /// The edges blended on `base` (its edge order) with their radii, the [`crate::FilletTurn`]
    /// of the round feature that created them, and their chronological feature group (earliest
    /// round is `0`, the new round is `level + 1`).
    pub(crate) edges: Vec<(usize, f64, crate::FilletTurn, u32)>,
    /// The body over `base`: the histories of those rounds composed.
    chain: History,
    /// The new edges: each one's index in the body, and in `base`.
    new: Vec<(usize, usize)>,
    /// The body's mitre seams at the new edges' corners, which the corner patches replace.
    seams: Vec<usize>,
    /// Whether rounds a move or a mirror carried to the body ([`RoundsOf::Moved`]) are among those
    /// blended again: the blend may then fail where the body's own rounds alone build
    /// ([`own_rounds_differ`]).
    pub(crate) carried: bool,
}

/// Which of the rounds on record [`later_corners`] blends again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OnRecord {
    /// Every one, also those a move or a mirror carried to the body.
    All,
    /// The rounds made on the body itself, down to the first record a move carried: what a copy
    /// had on record before its rounds were carried (#34473).
    Own,
}

impl Later {
    /// How many of `edges`, the last ones, are the new edges.
    pub(crate) fn new_count(&self) -> usize {
        self.new.len()
    }
}

/// Composes two single-operand round histories (`outer` over `inner`), extending
/// [`History::substituted`] for one case [`rebase`] introduces: a corner patch whose origin is a
/// mitre seam `s` generated between two rounds of `inner` ([`between_rounds`]). Over `inner`'s
/// operand, that seam origin expands to the origins of the two rounds meeting along `s`.
fn compose_rounds(outer: &History, inner: &History) -> Option<History> {
    #[cfg(test)]
    COMPOSED.with(|c| c.set(c.get() + 1));
    if let Ok(h) = outer.clone().substituted(0, inner) {
        return Some(h);
    }
    if outer.operands != 1 || inner.operands != 1 {
        return None;
    }
    let inner_rounds = rounds_of(inner);
    let map_face = |o: FaceOrigin| -> Option<(Vec<FaceOrigin>, Option<Change>)> {
        match o {
            FaceOrigin::Face { operand: 0, face } => {
                let p = inner.faces.get(face)?;
                Some((p.origins.clone(), Some(p.change)))
            }
            FaceOrigin::Offset { operand: 0, face } => match inner.faces.get(face)?.origins.as_slice() {
                [FaceOrigin::Face { operand: 0, face }] => Some((vec![FaceOrigin::Offset { operand: 0, face: *face }], None)),
                _ => None,
            },
            FaceOrigin::Edge { operand: 0, edge } => {
                let e = inner.edges.get(edge)?;
                match e.origins.as_slice() {
                    [EdgeOrigin::Edge { operand: 0, edge }] => Some((vec![FaceOrigin::Edge { operand: 0, edge: *edge }], None)),
                    _ if between_rounds(inner, &inner_rounds, edge) => {
                        let mut origins = BTreeSet::new();
                        for &f in &e.faces {
                            origins.extend(inner.faces.get(f)?.origins.iter().copied());
                        }
                        if origins.is_empty() {
                            return None;
                        }
                        Some((origins.into_iter().collect(), None))
                    }
                    _ => None,
                }
            }
            other => Some((vec![other], None)),
        }
    };
    let mut faces = Vec::with_capacity(outer.faces.len());
    for f in &outer.faces {
        let mut origins = BTreeSet::new();
        let mut kept = f.change == Change::Kept;
        for &o in &f.origins {
            let (os, change) = map_face(o)?;
            origins.extend(os);
            kept &= change.is_none_or(|c| c == Change::Kept);
        }
        let origins: Vec<FaceOrigin> = origins.into_iter().collect();
        let change = if f.change == Change::Generated || !origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. })) {
            Change::Generated
        } else if origins.len() > 1 {
            Change::Merged
        } else if kept {
            Change::Kept
        } else {
            Change::Modified
        };
        faces.push(FaceProv { origins, change });
    }
    crate::record::mark_shared_split(&mut faces);
    let side = |s: &solidcore_record::brep::history::Side| -> Option<solidcore_record::brep::history::Side> {
        let mut origins = Vec::new();
        for &o in s.origins() {
            origins.extend(map_face(o)?.0);
        }
        solidcore_record::brep::history::Side::new(origins)
    };
    let mut edges = Vec::with_capacity(outer.edges.len());
    for e in &outer.edges {
        let mut origins = BTreeSet::new();
        for o in &e.origins {
            match o {
                EdgeOrigin::Edge { operand: 0, edge } => {
                    origins.extend(inner.edges.get(*edge)?.origins.iter().cloned());
                }
                EdgeOrigin::Edge { .. } => {
                    origins.insert(o.clone());
                }
                EdgeOrigin::Meet { a, b } => {
                    origins.insert(EdgeOrigin::meet(side(a)?, side(b)?));
                }
            }
        }
        edges.push(EdgeProv { faces: e.faces.clone(), origins: origins.into_iter().collect() });
    }
    Some(History { operands: 1, faces, edges })
}

/// The history of `body` over the body `levels` rounds back ([`Rounds::before`] taken that many
/// times), composed; `None` when a step has no record or history, or for no levels.
fn down(body: &Body, levels: usize) -> Option<History> {
    let mut at = body.clone();
    let mut composed: Option<History> = None;
    for _ in 0..levels {
        let rounds = at.rounds.as_deref().and_then(RoundsOf::get)?.clone();
        let step = rounds.step.as_deref().or(at.history()).filter(|h| h.operands == 1)?.clone();
        composed = Some(match composed {
            None => step,
            Some(h) => compose_rounds(&h, &step)?,
        });
        at = rounds.before.clone();
    }
    composed
}

#[cfg(test)]
thread_local! {
    /// Calls of [`compose_rounds`] on this thread.
    static COMPOSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The rounds on record, latest first: each one's record and the history of `body` over the body
/// before it. A level's history is the one above it composed with that round's own step, the
/// fold [`down`] makes from the top, so each level costs one composition.
fn round_levels(body: &Body) -> Vec<(Rounds, History)> {
    let mut levels: Vec<(Rounds, History)> = Vec::new();
    let mut at = body.clone();
    while let Some(rounds) = at.rounds.as_deref().and_then(RoundsOf::get).cloned() {
        let Some(step) = rounds.step.as_deref().or(at.history()).filter(|h| h.operands == 1) else { break };
        let composed = match levels.last() {
            None => step.clone(),
            Some((_, above)) => match compose_rounds(above, step) {
                Some(h) => h,
                None => break,
            },
        };
        let before = rounds.before.clone();
        levels.push((rounds, composed));
        at = before;
    }
    levels
}

/// The operand edge `edge` of a result comes from, through `h`, when it is (a piece of) one.
fn edge_origin(h: &History, edge: usize) -> Option<usize> {
    match h.edges.get(edge).map(|e| e.origins.as_slice()) {
        Some([EdgeOrigin::Edge { operand: 0, edge }]) => Some(*edge),
        _ => None,
    }
}

/// Faces a blend made in place of edges (rounds, their corner patches), through `h`.
fn rounds_of(h: &History) -> Vec<bool> {
    h.faces
        .iter()
        .map(|f| f.change == Change::Generated && !f.origins.is_empty() && f.origins.iter().all(|o| matches!(o, FaceOrigin::Edge { .. })))
        .collect()
}

/// Is `edge` (its faces through `h`) where the rounds of different edges meet: between two of
/// `rounds` made in place of edges none of which both are (a mitre, or rounds running on into
/// each other), not between a round and its own end cap or a corner patch it is part of?
fn between_rounds(h: &History, rounds: &[bool], edge: usize) -> bool {
    let round = |f: usize| rounds.get(f).copied().unwrap_or(false).then(|| h.faces.get(f)).flatten();
    match h.edges.get(edge).map(|e| e.faces.as_slice()) {
        Some([f, g]) if f != g => match (round(*f), round(*g)) {
            (Some(a), Some(b)) => a.origins.iter().all(|o| !b.origins.contains(o)),
            _ => false,
        },
        _ => false,
    }
}

/// Does one of `rounds` border `edge` (its faces through `h`)? An edge whose faces are not on
/// record counts as one no round borders.
fn borders_round(h: &History, rounds: &[bool], edge: usize) -> bool {
    h.edges.get(edge).is_some_and(|e| e.faces.iter().any(|f| rounds.get(*f).copied().unwrap_or(false)))
}

/// The later rounds of `picked` (the body's edges, `sizes` their radii, as the blend resolved
/// them) when one of them reaches a corner where rounds that made the body meet: the blend to
/// make in their place, and the new edges (in the body's edge order, with their radii) the
/// body's record of rounds takes. `Ok(None)` when none does, or when the rounds are not on record
/// down to that corner. A picked seam between earlier rounds is refused unless a new edge of
/// the same radius meets it: the edge that runs into it is there to be picked, and the corner is
/// blended again with it. Where rounds have used up every such edge (a plate whose rims are
/// rounded by half its height: #11335) nothing else can be picked, so the seam is rounded as an
/// edge of its own, as it is on a body that keeps no record of its rounds.
///
/// The refusal holds for rounds the body was made by ([`RoundsOf::Made`], down from the body),
/// not for rounds a move or a mirror carried ([`RoundsOf::Moved`]): a copy had no rounds on
/// record before #34473, so such a seam on it was rounded as an edge of its own, and saved
/// designs that do that must keep building. Where only the carried rounds make a pick such a
/// seam, the pick is taken as before: with the rounds made on the body alone. So is a round that
/// all the rounds on record give no blend for (one of them, made on the copy, rounded an edge the
/// body before the carried rounds does not have): its corner with the copy's own rounds is blended
/// again as before. `on_record` says whether the carried rounds are looked at at all.
pub(crate) fn later_corners(body: &Body, picked: &[usize], sizes: &[f64], turn: crate::FilletTurn, on_record: OnRecord) -> Result<Found> {
    // The rounds on record, latest first: each one's body before it and the body over that.
    let levels = round_levels(body);
    let made = levels.get(..own_levels(body)).unwrap_or(&levels);
    let looked_at = match on_record {
        OnRecord::All => levels.as_slice(),
        OnRecord::Own => made,
    };
    let found = later_over(looked_at, made.len(), body, picked, sizes, turn)?;
    if !matches!(found, Some(Some(_)))
        && made.len() < looked_at.len()
        && let Some(own) = later_over(made, made.len(), body, picked, sizes, turn)?
    {
        return Ok(own);
    }
    // `None`: a seam picked alone.
    found.ok_or_else(|| {
        KernelError::Invalid(
            "fillet: a picked edge is where earlier rounds meet (a mitre), which has no round of its own: pick the edge that runs \
             into that corner, at its radius, and the corner is rounded again with it"
                .into(),
        )
    })
}

/// How many of the rounds on record, latest first, were made on the body itself: down to the first
/// record a move or a mirror carried.
fn own_levels(body: &Body) -> usize {
    let mut own = 0;
    let mut at = body.rounds.as_deref().and_then(RoundsOf::made);
    while let Some(r) = at {
        own += 1;
        at = r.before.rounds.as_deref().and_then(RoundsOf::made);
    }
    own
}

/// Whether [`later_corners`] finds another blend for these picks with the body's own rounds alone
/// ([`OnRecord::Own`]) than with the carried ones too: what is left to try where the latter fails.
/// `false` for a body no move carried rounds to, where no carried round is blended again (the
/// blend is then already the own rounds' one), and where the body's own rounds refuse the picks.
pub(crate) fn own_rounds_differ(body: &Body, picked: &[usize], sizes: &[f64], turn: crate::FilletTurn) -> Result<bool> {
    let levels = round_levels(body);
    let made = levels.get(..own_levels(body)).unwrap_or(&levels);
    if made.len() == levels.len() {
        return Ok(false);
    }
    let Some(Some((later, _))) = later_over(&levels, made.len(), body, picked, sizes, turn)? else { return Ok(false) };
    Ok(later.carried && later_over(made, made.len(), body, picked, sizes, turn)?.is_some())
}

/// What [`later_corners`] finds: the blend to make and the new edges, if a later round is one.
pub(crate) type Found = Option<(Later, Vec<(usize, f64)>)>;

/// [`later_corners`] over the rounds `levels` (latest first, from [`round_levels`]), the first
/// `own` of them made on the body itself ([`own_levels`]): `None` when a picked seam between those
/// rounds meets no new edge of its radius, though an edge that runs into it is left to pick.
fn later_over(
    levels: &[(Rounds, History)],
    own: usize,
    body: &Body,
    picked: &[usize],
    sizes: &[f64],
    turn: crate::FilletTurn,
) -> Result<Option<Found>> {
    let Some((_, deepest)) = levels.last() else { return Ok(Some(None)) };
    let rounds = rounds_of(deepest);
    let topology = body.topology();
    let ends = |e: usize| topology.edge_vertices(e).unwrap_or([u32::MAX; 2]);
    let (seam_picks, new): (Vec<(usize, f64)>, Vec<(usize, f64)>) =
        picked.iter().copied().zip(sizes.iter().copied()).partition(|(e, _)| between_rounds(deepest, &rounds, *e));
    let corners: BTreeSet<u32> = new.iter().flat_map(|(e, _)| ends(*e)).collect();
    let seams: Vec<usize> =
        (0..topology.edge_count()).filter(|e| between_rounds(deepest, &rounds, *e) && ends(*e).iter().any(|v| corners.contains(v))).collect();
    let mut alone = false;
    for (seam, size) in &seam_picks {
        let meets = new.iter().any(|(e, r)| r.to_bits() == size.to_bits() && ends(*e).iter().any(|v| ends(*seam).contains(v)));
        if !meets {
            // An edge no round borders, at the seam's end: it is what runs into the corner.
            let runs_in = |e: usize| ends(e).iter().any(|v| ends(*seam).contains(v)) && !borders_round(deepest, &rounds, e);
            if (0..topology.edge_count()).any(runs_in) {
                return Ok(None);
            }
            alone = true;
        }
    }
    if seams.is_empty() {
        return Ok(Some(None));
    }
    // What blends the corners again takes the new edges alone: it has no place for such a seam.
    if alone {
        return Ok(None);
    }
    // The latest round from which on every seam is between rounds on record.
    let Some(level) = levels.iter().position(|(_, h)| {
        let rounds = rounds_of(h);
        seams.iter().all(|s| between_rounds(h, &rounds, *s))
    }) else {
        return Ok(Some(None));
    };
    let Some((base, chain)) = levels.get(level).map(|(r, h)| (r.before.clone(), h.clone())) else { return Ok(Some(None)) };
    // Every round's edges from that level on, in `base`'s edge order, with each feature's turn
    // choice and chronological group (`0` for the earliest round at `levels[level]`, up to
    // `level` for the latest earlier round at `levels[0]`, and `level + 1` for the new edges).
    let mut edges: Vec<(usize, f64, crate::FilletTurn, u32)> = Vec::new();
    for (step, (r, _)) in levels.iter().enumerate().take(level + 1) {
        let inner = down(&r.before, level - step);
        let group = u32::try_from(level - step).unwrap_or(u32::MAX);
        for (e, radius) in &r.edges {
            let at = match &inner {
                None => Some(*e),
                Some(h) => edge_origin(h, *e),
            };
            let Some(at) = at else { return Ok(Some(None)) };
            edges.push((at, *radius, r.turn, group));
        }
    }
    let new_group = u32::try_from(level + 1).unwrap_or(u32::MAX);
    let mut mapped = Vec::with_capacity(new.len());
    for (e, radius) in &new {
        let Some(at) = edge_origin(&chain, *e) else { return Ok(Some(None)) };
        mapped.push((*e, at));
        edges.push((at, *radius, turn, new_group));
    }
    Ok(Some(Some((Later { base, edges, chain, new: mapped, seams, carried: level >= own }, new))))
}

/// Undirected face-adjacency lists built from `edges` (excluding self-pairs), sorted and
/// deduplicated per face.
pub(crate) fn face_adjacency(edges: &[EdgeProv], n: usize) -> Vec<Vec<usize>> {
    let mut adj = vec![Vec::new(); n];
    for e in edges {
        for &f in &e.faces {
            if let Some(list) = adj.get_mut(f) {
                for &g in &e.faces {
                    if f != g {
                        list.push(g);
                    }
                }
            }
        }
    }
    for list in &mut adj {
        list.sort_unstable();
        list.dedup();
    }
    adj
}

/// The history of `result`, the blend `later` made of its base (`h`, over the base), over the
/// body the later round was given (`body`, `later.chain` over the base): a face of the base's
/// faces is the body's face of them, kept where both kept it, else trimmed anew (split or joined
/// where they are several); an earlier round's face is that round's face in the body; a face
/// made in place of a new edge (its round, and a corner patch where it meets earlier rounds) is
/// new, made in place of the new edges and of the body's seams between the rounds it joins.
/// Each edge is the body's edge between the faces it lies between there, else where its faces
/// meet. `None` where a face has no counterpart.
pub(crate) fn rebase(h: &History, later: &Later, body: &Body) -> Option<History> {
    let chain = &later.chain;
    let set = |p: &FaceProv| p.origins.iter().copied().collect::<BTreeSet<FaceOrigin>>();
    enum Slot {
        Generated(FaceProv),
        Match(Vec<usize>),
    }
    let mut slots = Vec::with_capacity(h.faces.len());
    for p in &h.faces {
        let origins = set(p);
        let new_edges: Vec<FaceOrigin> = later
            .new
            .iter()
            .filter(|(_, at)| origins.contains(&FaceOrigin::Edge { operand: 0, edge: *at }))
            .map(|(e, _)| FaceOrigin::Edge { operand: 0, edge: *e })
            .collect();
        if !new_edges.is_empty() {
            // The seams between rounds all of whose origins this face takes up.
            let replaced = later.seams.iter().filter(|s| {
                chain
                    .edges
                    .get(**s)
                    .is_some_and(|e| !e.faces.is_empty() && e.faces.iter().all(|f| chain.faces.get(*f).is_some_and(|f| set(f).is_subset(&origins))))
            });
            let mut all = new_edges;
            all.extend(replaced.map(|s| FaceOrigin::Edge { operand: 0, edge: *s }));
            slots.push(Slot::Generated(crate::record::generated(all)));
            continue;
        }
        let candidates: Vec<usize> = if p.change == Change::Generated {
            (0..chain.faces.len()).filter(|f| chain.faces.get(*f).is_some_and(|c| c.change == Change::Generated && set(c) == origins)).collect()
        } else {
            (0..chain.faces.len())
                .filter(|f| chain.faces.get(*f).is_some_and(|c| c.change != Change::Generated && c.origins.iter().any(|o| origins.contains(o))))
                .collect()
        };
        if candidates.is_empty() {
            return None;
        }
        slots.push(Slot::Match(candidates));
    }
    // Disambiguate multi-patch earlier corners (e.g., an untouched earlier 6-patch Setback corner
    // whose patches share the same edge-origin set): first by external neighbor origin sets
    // (matching the setback ramps 1-to-1), then by already-unique matched neighbors (matching the
    // interior quads 1-to-1).
    let needs_disambig = slots
        .iter()
        .enumerate()
        .any(|(i, s)| matches!(s, Slot::Match(c) if c.len() > 1) && h.faces.get(i).is_some_and(|p| p.change == Change::Generated));
    if needs_disambig {
        let h_adj = face_adjacency(&h.edges, h.faces.len());
        let c_adj = face_adjacency(&chain.edges, chain.faces.len());
        let ext_sig = |faces: &[FaceProv], adj: &[Vec<usize>], i: usize, own: &BTreeSet<FaceOrigin>| -> BTreeSet<Vec<FaceOrigin>> {
            adj.get(i).into_iter().flatten().filter_map(|&nb| faces.get(nb)).map(set).filter(|s| s != own).map(|s| s.into_iter().collect()).collect()
        };
        for (i, slot) in slots.iter_mut().enumerate() {
            let Slot::Match(cands) = slot else { continue };
            if cands.len() <= 1 || h.faces.get(i).is_none_or(|p| p.change != Change::Generated) {
                continue;
            }
            let own = h.faces.get(i).map(set).unwrap_or_default();
            let sig = ext_sig(&h.faces, &h_adj, i, &own);
            let narrowed: Vec<usize> = cands.iter().copied().filter(|&f| ext_sig(&chain.faces, &c_adj, f, &own) == sig).collect();
            if !narrowed.is_empty() {
                *cands = narrowed;
            }
        }
        let unique: Vec<Option<usize>> = slots
            .iter()
            .map(|s| match s {
                Slot::Match(c) if c.len() == 1 => c.first().copied(),
                _ => None,
            })
            .collect();
        for (i, slot) in slots.iter_mut().enumerate() {
            let Slot::Match(cands) = slot else { continue };
            if cands.len() <= 1 || h.faces.get(i).is_none_or(|p| p.change != Change::Generated) {
                continue;
            }
            let known_nbs: Vec<usize> = h_adj.get(i).into_iter().flatten().filter_map(|&nb| unique.get(nb).copied().flatten()).collect();
            if known_nbs.is_empty() {
                continue;
            }
            let narrowed: Vec<usize> =
                cands.iter().copied().filter(|&f| c_adj.get(f).is_some_and(|nbs| known_nbs.iter().all(|k| nbs.binary_search(k).is_ok()))).collect();
            if !narrowed.is_empty() {
                *cands = narrowed;
            }
        }
    }
    let mut faces = Vec::with_capacity(h.faces.len());
    for (p, slot) in h.faces.iter().zip(slots) {
        match slot {
            Slot::Generated(prov) => faces.push(prov),
            Slot::Match(candidates) => {
                let change = match candidates[..] {
                    [] => return None,
                    [f] if p.change == Change::Kept && chain.faces.get(f).is_some_and(|c| c.change == Change::Kept) => Change::Kept,
                    [_] => Change::Modified,
                    _ => Change::Merged,
                };
                faces.push(FaceProv { origins: candidates.into_iter().map(|face| FaceOrigin::Face { operand: 0, face }).collect(), change });
            }
        }
    }
    crate::record::mark_shared_split(&mut faces);
    // The body's faces under each result face, and the body's edges by the faces they separate.
    let under = |f: usize| -> BTreeSet<usize> {
        faces
            .get(f)
            .filter(|p| p.change != Change::Generated)
            .map(|p| p.origins.iter().filter_map(|o| if let FaceOrigin::Face { face, .. } = o { Some(*face) } else { None }).collect())
            .unwrap_or_default()
    };
    let body_edges = crate::history::edge_faces(body.record());
    let edges = h
        .edges
        .iter()
        .map(|e| {
            let sides: Vec<BTreeSet<usize>> = e.faces.iter().map(|f| under(*f)).collect();
            let same: Vec<EdgeOrigin> = if sides.iter().all(|s| !s.is_empty()) {
                body_edges
                    .iter()
                    .enumerate()
                    .filter(|(_, between)| {
                        between.len() == sides.len()
                            && (between.iter().zip(&sides).all(|(f, s)| s.contains(f))
                                || between.iter().rev().zip(&sides).all(|(f, s)| s.contains(f)))
                    })
                    .map(|(edge, _)| EdgeOrigin::Edge { operand: 0, edge })
                    .collect()
            } else {
                Vec::new()
            };
            let origins = if same.is_empty() { crate::record::meeting(&e.faces, &faces) } else { same };
            EdgeProv { faces: e.faces.clone(), origins }
        })
        .collect();
    Some(History { operands: 1, faces, edges })
}

/// Fillet each edge nearest a point with its own radius.
pub fn fillet_radii(body: &Body, edges: &[(Vec3, f64)]) -> Result<Body> {
    let checked = || crate::checks::fillet_radii(edges);
    body.require_brep("fillet")?;
    checked()?;
    let (points, radii): (Vec<Vec3>, Vec<f64>) = edges.iter().copied().unzip();
    crate::blend_smlib::fillet_each(body, &points, &radii, crate::FilletTurn::Mitre)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::blend::Faces;
    use crate::{box_solid, fillet, measure};
    use cad_geom::det::DetMath;
    use solidcore_ops::eval_curve::ExactCurve;
    use solidcraft_geom::prelude::*;

    /// The 20 mm box and the three edges at its corner (20, 0, 20): `a` along y, `b` along x,
    /// `c` up.
    fn setup() -> (Body, Vec3, Vec3, Vec3) {
        let b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        (b, Vec3::new(20.0, 10.0, 20.0), Vec3::new(10.0, 0.0, 20.0), Vec3::new(20.0, 0.0, 10.0))
    }

    fn vol(b: &Body) -> f64 {
        measure(b).unwrap().volume
    }

    /// The body minus the material outside each round (the strips between the faces and the
    /// cylinders), for rounds `ra`, `rb`, `rc` on edges a, b, c: the strips integrated exactly
    /// and their overlap at the corner numerically.
    fn strips(ra: f64, rb: f64, rc: f64) -> f64 {
        let len = |d: f64, r: f64| if d < r { r - (r * r - (r - d) * (r - d)).max(0.0).sqrt() } else { 0.0 };
        let (n, l) = (800, 5.0);
        let hh = l / n as f64;
        let (mut union, mut sum) = (0.0, 0.0);
        for i in 0..n {
            let dx = (i as f64 + 0.5) * hh;
            for j in 0..n {
                let dy = (j as f64 + 0.5) * hh;
                let tc = rc > 0.0 && dx < rc && dy < rc && (rc - dx).det_powi(2) + (rc - dy).det_powi(2) > rc * rc;
                let (a, b) = (len(dx, ra).min(l), len(dy, rb).min(l));
                union += if tc { l } else { a.max(b) };
                sum += a + b + if tc { l } else { 0.0 };
            }
        }
        let full = (1.0 - std::f64::consts::FRAC_PI_4) * (ra * ra + rb * rb + rc * rc) * 20.0;
        8000.0 - full + (sum - union) * hh * hh
    }

    /// Largest angle (degrees) between the two faces' normals along edges between curved faces.
    fn kink(b: &Body) -> f64 {
        let rec = Faces::of(b).unwrap();
        let mut worst: f64 = 0.0;
        for (i, e) in rec.rec.edges.iter().enumerate() {
            let faces: Vec<usize> = rec.faces_of(i).into_iter().map(|f| f as usize).collect();
            let [f, g] = faces[..] else { continue };
            if rec.plane_normal(f).is_some() || rec.plane_normal(g).is_some() {
                continue;
            }
            let c = ExactCurve::read(e.parameters()).unwrap();
            let [t0, t1] = e.interval;
            for k in 1..10 {
                let p = c.point(t0 + (t1 - t0) * k as f64 / 10.0).unwrap();
                let (a, bb) = (rec.normal_at(f, p, 1e-3).unwrap(), rec.normal_at(g, p, 1e-3).unwrap());
                worst = worst.max(a.dot(bb).abs().min(1.0).det_acos().to_degrees());
            }
        }
        worst
    }

    /// The body's vertex points.
    fn vertices(b: &Body) -> Vec<Vec3> {
        crate::native::brep_record(b).unwrap().vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect()
    }

    #[test]
    fn analytic_volumes_of_the_reference() {
        // One round and the sphere corner of three equal ones.
        let one = 8000.0 - (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * 20.0;
        assert!((strips(2.0, 0.0, 0.0) - one).abs() < 1e-6);
        // Rounds 2 and 3 on a and b: the overlap is ∫ (2 − √(4 − (z − 18)²))(3 − √(9 − (z − 17)²)) dz
        // over z from 18 to 20 (Simpson, 200000 steps).
        assert!((strips(2.0, 3.0, 0.0) - 7945.579002).abs() < 1e-3);
    }

    #[test]
    fn a_round_next_to_a_round_of_another_radius() {
        let (bx, a, b, _) = setup();
        let ra = fillet(&bx, &[a], 2.0).unwrap();
        // The round of b ends on the round of a: their cylinders trim each other.
        let r = fillet(&ra, &[b], 3.0).unwrap();
        assert_eq!(r.face_count(), 8);
        assert_eq!(r.unmeshed_faces(), 0);
        assert!((vol(&r) - strips(2.0, 3.0, 0.0)).abs() < 0.05, "{} vs {}", vol(&r), strips(2.0, 3.0, 0.0));
        // The same in one go with a radius per edge, either way round.
        for sel in [[(a, 2.0), (b, 3.0)], [(b, 3.0), (a, 2.0)]] {
            let s = fillet_radii(&bx, &sel).unwrap();
            assert!((vol(&s) - vol(&r)).abs() < 1e-3);
        }
        let s = fillet_radii(&bx, &[(a, 3.0), (b, 2.0)]).unwrap();
        assert!((vol(&s) - strips(3.0, 2.0, 0.0)).abs() < 0.05);
        // Equal radii: the mitre.
        let e = fillet(&ra, &[b], 2.0).unwrap();
        assert!((vol(&e) - strips(2.0, 2.0, 0.0)).abs() < 0.05);
    }

    #[test]
    fn issue1557_vertical_after_bottom_rounds() {
        let b = box_solid(Vec3::ZERO, Vec3::new(25.0, 25.0, 10.0)).unwrap();
        let bottom = [Vec3::new(12.5, 0.0, 0.0), Vec3::new(25.0, 12.5, 0.0), Vec3::new(12.5, 25.0, 0.0), Vec3::new(0.0, 12.5, 0.0)];
        let rounded = fillet(&b, &bottom, 2.0).unwrap();
        let vertical = Vec3::new(25.0, 0.0, 6.0);
        let seam = Vec3::new(24.287266336668306, 0.7127336633316916, 0.48266373325510686);
        let mut together = bottom.to_vec();
        together.push(vertical);
        let reference = fillet(&b, &together, 2.0).unwrap();
        // The vertical edge, alone or with the seam, with its tangent chain (as the Fillet feature
        // asks for it): every pick gives the same body.
        for picks in [vec![vertical], vec![vertical, seam], vec![seam, vertical]] {
            let result = fillet(&rounded, &crate::tangent_chain(&rounded, &picks).unwrap(), 2.0).unwrap();
            assert_eq!(result.face_count(), reference.face_count());
            assert_eq!(result.unmeshed_faces(), 0);
            assert!(result.validity().is_empty(), "{:?}", result.validity());
            assert!((vol(&result) - vol(&reference)).abs() < 0.05);
            assert_eq!(result.classify_point(Vec3::new(24.9, 0.1, 5.0)).unwrap(), crate::PointClass::Outside);
            assert_eq!(result.classify_point(Vec3::new(24.0, 1.0, 5.0)).unwrap(), crate::PointClass::Inside);
        }
    }

    #[test]
    fn issue1557_connected_rounds_keep_their_radii() {
        let b = box_solid(Vec3::ZERO, Vec3::new(25.0, 25.0, 10.0)).unwrap();
        let bottom = [Vec3::new(12.5, 0.0, 0.0), Vec3::new(25.0, 12.5, 0.0), Vec3::new(12.5, 25.0, 0.0), Vec3::new(0.0, 12.5, 0.0)];
        let rounded = fillet(&b, &bottom, 2.0).unwrap();
        let vertical = Vec3::new(25.0, 0.0, 6.0);
        let seam = Vec3::new(24.287266336668306, 0.7127336633316916, 0.48266373325510686);
        for radius in [0.5, 1.0, 3.0] {
            let mut together: Vec<_> = bottom.iter().map(|p| (*p, 2.0)).collect();
            together.push((vertical, radius));
            let reference = fillet_radii(&b, &together).unwrap();
            let result = fillet(&rounded, &[seam, vertical], radius).unwrap();
            assert!(result.validity().is_empty(), "{:?}", result.validity());
            assert!((vol(&result) - vol(&reference)).abs() < 0.05, "radius {radius}");
            // The old bottom radius is still 2, away from the newly rounded corner.
            assert_eq!(result.classify_point(Vec3::new(12.5, 0.5, 0.5)).unwrap(), crate::PointClass::Outside);
            assert_eq!(result.classify_point(Vec3::new(12.5, 1.0, 1.0)).unwrap(), crate::PointClass::Inside);
        }
        // A tangent boundary of an earlier round is not a sharp edge, and cannot be
        // reinterpreted as the sharp edge exposed when that round is taken off.
        assert!(fillet(&rounded, &[Vec3::new(12.5, 0.0, 2.0)], 1.0).is_err());
        // Consuming a mitre must not silently discard its independently requested radius,
        // or turn a mitre-only selection into a different sharp edge.
        assert!(fillet_radii(&rounded, &[(vertical, 1.0), (seam, 2.0)]).is_err());
        assert!(fillet_radii(&rounded, &[(seam, 2.0)]).is_err());
    }

    /// A 40 x 80 x 27 box (and the same shelled 1 mm, open at the top) with its bottom edges
    /// rounded R2, and then `verticals` of its vertical edges R2 as well. Horizontal sections: below
    /// z = r above the bottom, s up, the rectangle moved in by d = r − ρ, ρ = √(r² − (r − s)²),
    /// with a rounded corner a quarter disc of radius ρ less than its square (the sphere octant
    /// where the three rounds meet); above, the rectangle less that corner at r. With
    /// ∫ ρ = π r² / 4, ∫ ρ² = 2 r³ / 3, ∫ d = r² (1 − π/4) and ∫ d² = r³ (5/3 − π/2) over the
    /// bottom r. The shell's cavity, 38 x 78 x 26, lies clear of the rounds (the bottom round's
    /// arc passes 2 − √2 from the outer corner along the diagonal, the cavity's corner 1).
    fn issue2422_boxes(verticals: f64) -> [(Body, f64); 2] {
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};
        let origin = Vec3::new(-5.0, 7.2, -2.0);
        let (l, w, h, r) = (40.0, 80.0, 27.0, 2.0);
        let b = box_solid(origin, origin + Vec3::new(l, w, h)).unwrap();
        let spandrel = 1.0 - FRAC_PI_4;
        let solid = l * w * r - 2.0 * (l + w) * r * r * spandrel + 4.0 * r * r * r * (5.0 / 3.0 - FRAC_PI_2)
            - verticals * spandrel * 2.0 * r * r * r / 3.0
            + (h - r) * (l * w - verticals * spandrel * r * r);
        let cavity = (l - 2.0) * (w - 2.0) * (h - 1.0);
        let shelled = crate::shell(&b, &[Vec3::new(15.0, 47.2, 25.0)], 1.0).unwrap();
        [(b, solid), (shelled, solid - cavity)]
    }

    const ISSUE2422_BOTTOM: [Vec3; 4] =
        [Vec3::new(15.0, 7.2, -2.0), Vec3::new(35.0, 47.2, -2.0), Vec3::new(15.0, 87.2, -2.0), Vec3::new(-5.0, 47.2, -2.0)];

    /// The bottom edges rounded together (mitred at the bottom corners), then one vertical edge:
    /// the same solid ([`issue2422_boxes`]) whichever of the reported picks, the vertical edge and
    /// the mitre's seam below it, comes first.
    #[test]
    fn issue2422_vertical_after_mitred_bottom_rounds() {
        // The issue has no design attached. Reconstruct its outside corner and bottom mitre,
        // using the reported picks, with and without the open cavity visible in the screenshot.
        let picks = [Vec3::new(-5.0, 87.2, 12.5), Vec3::new(-4.283446394180081, 86.48344639418008, -1.5001085324947512)];
        for (base, want) in issue2422_boxes(1.0) {
            let rounded = fillet(&base, &ISSUE2422_BOTTOM, 2.0).unwrap();
            for selection in [&picks[..1], &picks[..], &[picks[1], picks[0]][..]] {
                let result = fillet(&rounded, &crate::tangent_chain(&rounded, selection).unwrap(), 2.0).unwrap();
                assert!(result.validity().is_empty(), "{:?}", result.validity());
                assert!((vol(&result) - want).abs() < 1e-6 * want, "{selection:?}: {} vs {want}", vol(&result));
                assert_eq!(result.classify_point(Vec3::new(-4.9, 87.1, 10.0)).unwrap(), crate::PointClass::Outside);
                assert_eq!(result.classify_point(Vec3::new(-4.1, 86.3, 10.0)).unwrap(), crate::PointClass::Inside);
            }
        }
    }

    /// The bottom edges rounded one after another, each with its tangent chain as the Fillet
    /// feature rounds by default: from the second on, the edge runs on round the end arc of the
    /// round before it and up the vertical edge there, so the four rounds take the four vertical
    /// edges with them and leave no mitre ([`issue2422_boxes`] with all four).
    #[test]
    fn issue2422_separate_bottom_rounds_take_the_vertical_edges_with_them() {
        for (base, want) in issue2422_boxes(4.0) {
            let mut rounded = base;
            for edge in ISSUE2422_BOTTOM {
                rounded = fillet(&rounded, &crate::tangent_chain(&rounded, &[edge]).unwrap(), 2.0).unwrap();
            }
            assert!(rounded.validity().is_empty(), "{:?}", rounded.validity());
            assert!((vol(&rounded) - want).abs() < 1e-6 * want, "{} vs {want}", vol(&rounded));
        }
    }

    #[test]
    fn issue1557_all_vertical_corners_match_analytic_volume() {
        let origin = Vec3::new(10.0, -5.0, 7.0);
        let b = box_solid(origin, origin + Vec3::new(25.0, 25.0, 10.0)).unwrap();
        let bottom =
            [Vec3::new(12.5, 0.0, 0.0), Vec3::new(25.0, 12.5, 0.0), Vec3::new(12.5, 25.0, 0.0), Vec3::new(0.0, 12.5, 0.0)].map(|p| p + origin);
        let vertical =
            [Vec3::new(0.0, 0.0, 6.0), Vec3::new(25.0, 0.0, 6.0), Vec3::new(25.0, 25.0, 6.0), Vec3::new(0.0, 25.0, 6.0)].map(|p| p + origin);
        let rounded = fillet(&b, &bottom, 2.0).unwrap();
        // Each vertical edge with its tangent chain (on through the bottom rounds' corners), as
        // the Fillet feature asks for it.
        let result = fillet(&rounded, &crate::tangent_chain(&rounded, &vertical).unwrap(), 2.0).unwrap();
        assert!(result.validity().is_empty(), "{:?}", result.validity());
        assert!(kink(&result) < 0.05);
        // Integrate rounded-square horizontal sections. Above z=r the area is
        // L²-(4-π)r²; below, a square of side L-2r plus a disk offset of radius
        // sqrt(r²-(z-r)²). This includes the four spherical bottom corners.
        let (l, h, r) = (25.0, 10.0, 2.0);
        let pi = std::f64::consts::PI;
        let a = l - 2.0 * r;
        let expected = (h - r) * (l * l - (4.0 - pi) * r * r) + a * a * r + pi * a * r * r + 2.0 * pi * r * r * r / 3.0;
        assert!((vol(&result) - expected).abs() < 0.1, "{} vs {expected}", vol(&result));
    }

    #[test]
    fn three_rounds_at_a_corner() {
        let (bx, a, b, c) = setup();
        // Two rounds meeting in a mitre, then the third edge with its tangent chain, as the Fillet
        // feature asks for it (84bd2daad): the mitre's seam leaves c's end along c, so the chain
        // is c and the seam, and the corner is a sphere octant. The cube less its three rounds
        // (each (1 − π/4) r² over its 18 mm straight part) and the corner's 2 mm cube less the
        // octant (r³ (1 − π/6)).
        let ab = fillet(&bx, &[a, b], 2.0).unwrap();
        let r = fillet(&ab, &crate::tangent_chain(&ab, &[c]).unwrap(), 2.0).unwrap();
        let sphere = 8000.0 - 3.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 4.0 * 18.0 - 8.0 * (1.0 - std::f64::consts::PI / 6.0);
        assert_eq!(r.face_count(), 10);
        assert!(r.validity().is_empty(), "{:?}", r.validity());
        assert!((vol(&r) - sphere).abs() < 1e-11 * sphere, "{} vs {sphere}", vol(&r));
        assert!(kink(&r) < 0.01);
        // Two equal radii meeting a distinct perpendicular third radius `(2, 2, 3)`: exact
        // rolling-ball ring torus (major radius R - r = 1, minor radius r = 2) around the vertical
        // R3 cylinder — 6 planes, 3 cylinders, and 1 torus (10 faces), G1 across every seam,
        // matching the closed-form Pappus volume:
        //   V = 20^3 - 20 R^2 (1 - pi/4) - 2 (20 - R) r^2 (1 - pi/4)
        //       - (pi/2) (R r^2 (1 - pi/4) - r^3 (5/6 - pi/4)).
        {
            let r = fillet(&ab, &[c], 3.0).unwrap();
            assert_eq!(r.face_count(), 10);
            assert_eq!(r.unmeshed_faces(), 0);
            assert!(r.validity().is_empty(), "{:?}", r.validity());
            let k = kink(&r);
            assert!(k < 0.01, "kink {k}°");
            let (small_r, big_r) = (2.0_f64, 3.0_f64);
            let pi = std::f64::consts::PI;
            let spandrel = 1.0 - 0.25 * pi;
            let want = 8000.0
                - 20.0 * big_r * big_r * spandrel
                - 2.0 * (20.0 - big_r) * small_r * small_r * spandrel
                - 0.5 * pi * (big_r * small_r * small_r * spandrel - small_r.det_powi(3) * (5.0 / 6.0 - 0.25 * pi));
            assert!((vol(&r) - want).abs() < 1e-11 * want, "{} vs {want}", vol(&r));
        }
        // Three distinct radii `(2, 3, 4)`: SMLib's setback corner (SmBlendSetback.h), 6 planes,
        // 3 rounds, and 6 setback patches (15 faces), G1 across every seam; setbacks 4.7745,
        // 5.03975, 6.366 (a, b, c).
        {
            let rs = (2.0, 3.0, 4.0);
            let r = fillet_radii(&bx, &[(a, 2.0), (b, 3.0), (c, 4.0)]).unwrap();
            assert_eq!(r.face_count(), 15);
            assert_eq!(r.unmeshed_faces(), 0);
            assert!(r.validity().is_empty(), "{:?}", r.validity());
            let k = kink(&r);
            assert!(k < 0.01, "kink {k}°");
            let (ra, rb, rc) = rs;
            let vs = vertices(&r);
            // An edge's setback: where its round's section meets both faces, at two vertices.
            let setback = |at: &dyn Fn(f64) -> [Vec3; 2], r: f64| -> Option<f64> {
                vs.iter()
                    .flat_map(|p| [p.y, 20.0 - p.x, 20.0 - p.z])
                    .find(|d| *d >= 1.5 * r - 1e-9 && *d < 20.0 && at(*d).iter().all(|q| vs.iter().any(|p| p.dist(*q) < 1e-9)))
            };
            let da = setback(&|d| [Vec3::new(20.0 - ra, d, 20.0), Vec3::new(20.0, d, 20.0 - ra)], ra);
            let db = setback(&|d| [Vec3::new(20.0 - d, 0.0, 20.0 - rb), Vec3::new(20.0 - d, rb, 20.0)], rb);
            let dc = setback(&|d| [Vec3::new(20.0 - rc, 0.0, 20.0 - d), Vec3::new(20.0, rc, 20.0 - d)], rc);
            eprintln!("{rs:?}: setbacks {da:?} {db:?} {dc:?}");
            let (Some(da), Some(db), Some(dc)) = (da, db, dc) else { panic!("{rs:?}: a round's setback section is missing: {da:?} {db:?} {dc:?}") };
            let (v, s) = (vol(&r), strips(ra, rb, rc));
            assert!((v - s).abs() < db * da * dc, "{v} vs {s}");
        }
    }

    #[test]
    fn corners_refuse_what_they_cannot_build() {
        let (bx, a, b, _) = setup();
        // Not a size: errors, no panic. Large but fitting is fine.
        assert!(fillet_radii(&bx, &[(a, 15.0), (b, 2.0)]).is_ok_and(|r| r.unmeshed_faces() == 0));
        // R25 on a overflows both its faces and goes first: its circle about (x, z) = (-5, -5)
        // takes all of the top, and with it b. R25's alone leaves the square [0, 20]² inside that
        // circle, with t = x + 5, ∫₅^√600 √(625 − t²) dt − 5 (√600 − 5), along 20. b's own R2 takes
        // off more, and is built too (#33887): at a height z = 18 + 2 sin s it goes 2 (1 − cos s)
        // deep from b's side, over the √(625 − (z + 5)²) − 5 the circle leaves there, up to the
        // circle's top z = √600 − 5.
        let g = |t: f64| 0.5 * (t * (625.0 - t * t).sqrt() + 625.0 * (t / 25.0).det_asin());
        let w = 600f64.sqrt();
        let last = ((w - 23.0) / 2.0).det_asin();
        let strip = |s: f64| {
            let z = 23.0 + 2.0 * s.det_sin();
            2.0 * (1.0 - s.det_cos()) * ((625.0 - z * z).max(0.0).sqrt() - 5.0) * 2.0 * s.det_cos()
        };
        let h = last / 4000.0;
        let inner: f64 = (1..4000).map(|i| if i % 2 == 1 { 4.0 } else { 2.0 } * strip(f64::from(i) * h)).sum();
        let own = (strip(0.0) + inner + strip(last)) * h / 3.0;
        let want = 20.0 * (g(w) - g(5.0) - 5.0 * (w - 5.0)) - own;
        let r = fillet_radii(&bx, &[(a, 25.0), (b, 2.0)]).unwrap();
        assert!((vol(&r) - want).abs() < 1e-7 * want, "{} vs {want}", vol(&r));
        assert!(fillet_radii(&bx, &[(a, f64::NAN)]).is_err());
        assert!(fillet_radii(&bx, &[(a, 0.0)]).is_err());
        assert!(fillet_radii(&bx, &[]).is_err());
        assert!(fillet_radii(&bx, &[(Vec3::new(500.0, 0.0, 0.0), 1.0)]).is_err());
    }

    #[test]
    fn sloped_basin_rim_fillets() {
        use solidcore_record::{Loop2, Plane, Vec2};
        let rectangle = |x0, y0, x1, y1| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let slab = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 30.0)).unwrap();
        let pocket =
            crate::loft(&[(Plane::XY.offset(30.0), rectangle(20.0, 4.0, 80.0, 50.0)), (Plane::XY.offset(10.0), rectangle(30.0, 20.0, 70.0, 40.0))])
                .unwrap();
        let basin = crate::boolean(&slab, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
        let picks = [Vec3::new(50.0, 4.0, 30.0), Vec3::new(80.0, 27.0, 30.0), Vec3::new(50.0, 50.0, 30.0), Vec3::new(20.0, 27.0, 30.0)];
        for count in 1..=4 {
            let result = fillet(&basin, &picks[..count], 2.0).unwrap();
            assert!(result.validity().is_empty());
            assert_eq!(result.unmeshed_faces(), 0);
            assert!(vol(&result) < vol(&basin));
            let mesh = result.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
            assert!(mesh.contains(Vec3::new(50.0, 2.0, 27.0)));
            assert!(!mesh.contains(Vec3::new(50.0, 3.9, 29.99)));
            // The small blend removes only a strip at the rim, and never escapes
            // the slab. Topology checks alone do not catch crossed faces.
            assert!(vol(&basin) - vol(&result) < 2.0_f64.det_powi(2) * (60.0 + 46.0) * 2.0);
            for p in vertices(&result) {
                assert!(p.x >= 0.0 && p.x <= 100.0 && p.y >= 0.0 && p.y <= 60.0 && p.z >= 0.0 && p.z <= 30.0 + 1e-8);
            }
        }
    }

    /// A chamfer 2 of a basin's rim loop (walls all sloping 10 over 20, the front rim 1 mm wide)
    /// whose front leg runs off the rim over the slab's front edge builds, cut by the front face
    /// (the owner's ruling of 2026-10-30, d7: a chamfer that reaches or runs past a rim builds).
    /// Sliced at depth t below the top, each chamfer's strip beside its wall is
    /// w(t) = d (1 − t/δ) wide, δ = d / √(1 + k²) with k = 1/2 the walls' run over drop; the four
    /// meet in mitres at the rim's corners, so the section removed is the pocket's rectangle at t,
    /// [20 + t/2, 80 − t/2] × [1 + t/2, 50 − t/2], grown by w(t) on every side and clipped to the
    /// slab's front face y >= 0, less that rectangle. Its area is quadratic in t between δ and
    /// where the front strip's edge 1 + t/2 − w(t) crosses y = 0, so Simpson's rule is exact on
    /// each piece: 375.673069 taken from V0 = 140333.333333 (the prismatoid), 139957.660264.
    #[test]
    fn a_rim_loop_chamfer_running_off_its_rim_builds() {
        use solidcore_record::{Loop2, Plane, Vec2};
        let rectangle = |x0, y0, x1, y1| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let slab = box_solid(Vec3::ZERO, Vec3::new(100.0, 60.0, 30.0)).unwrap();
        let pocket =
            crate::loft(&[(Plane::XY.offset(30.0), rectangle(20.0, 1.0, 80.0, 50.0)), (Plane::XY.offset(10.0), rectangle(30.0, 11.0, 70.0, 40.0))])
                .unwrap();
        let basin = crate::boolean(&slab, &pocket, crate::BoolOp::Cut).unwrap().unwrap();
        let picks = [Vec3::new(50.0, 1.0, 30.0), Vec3::new(80.0, 27.0, 30.0), Vec3::new(50.0, 50.0, 30.0), Vec3::new(20.0, 27.0, 30.0)];
        let (d, k) = (2.0_f64, 0.5_f64);
        let delta = d / (1.0 + k * k).sqrt();
        let area = |t: f64| {
            let w = d * (1.0 - t / delta);
            let (x0, x1, y0, y1) = (20.0 + k * t, 80.0 - k * t, 1.0 + k * t, 50.0 - k * t);
            (x1 - x0 + 2.0 * w) * (y1 + w - (y0 - w).max(0.0)) - (x1 - x0) * (y1 - y0)
        };
        // 1 + k t − d (1 − t/δ) = 0.
        let crossing = (d - 1.0) / (k + d / delta);
        let removed: f64 =
            [(0.0, crossing), (crossing, delta)].iter().map(|&(a, b)| (b - a) / 6.0 * (area(a) + 4.0 * area(0.5 * (a + b)) + area(b))).sum();
        assert!((removed - 375.673069).abs() < 1e-6, "{removed}");
        let before = crate::measure(&basin).unwrap().volume;
        assert!((before - 140333.333333).abs() < 1e-5, "{before}");
        let result = crate::chamfer(&basin, &picks, d).unwrap_or_else(|e| panic!("{e}"));
        assert!(result.validity().is_empty(), "{:?}", result.validity());
        let v = crate::measure(&result).unwrap().volume;
        assert!((v - (before - removed)).abs() < 1e-6 * before, "{v} vs {}", before - removed);
    }

    #[test]
    fn reblend_between_unequal_rims_keeps_the_upright_and_both_mitre_origins() {
        let block = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 12.0)).unwrap();
        let rim = |z| [Vec3::new(15.0, 0.0, z), Vec3::new(30.0, 10.0, z), Vec3::new(15.0, 20.0, z), Vec3::new(0.0, 10.0, z)];
        let top = fillet(&block, &rim(12.0), 2.5).unwrap();
        let both = fillet(&top, &rim(0.0), 5.0).unwrap();
        let pick = [Vec3::new(30.0, 20.0, 7.25)];
        let (edges, _) = crate::blend_smlib::picked_edges(&both, &pick).unwrap();
        let upright = edges[0];
        let (later, _) = later_corners(&both, &edges, &[5.0], crate::FilletTurn::Auto, OnRecord::All).unwrap().unwrap();
        assert_eq!(later.seams.len(), 2);
        let (rounded, dropped) = crate::blend_smlib::fillet_removing(&both, &pick, 5.0, crate::FilletTurn::Auto).unwrap();
        assert!(dropped.is_empty());
        assert!(rounded.validity().is_empty(), "{:?}", rounded.validity());
        assert_eq!(rounded.rounds().unwrap().1, &[(upright, 5.0)]);
        let h = rounded.history().expect("history over the body with both rims");
        let origin = |edge| FaceOrigin::Edge { operand: 0, edge };
        let made: Vec<_> = (0..h.faces.len()).filter(|&i| h.faces[i].change == Change::Generated).collect();
        assert_eq!(made.len(), 3);
        let cylinder = made.iter().copied().find(|&i| h.faces[i].origins == [origin(upright)]).unwrap();
        let levels = round_levels(&rounded);
        assert_eq!(levels.len(), 3);
        let over_block = &levels[2].1;
        let (original, _) = crate::blend_smlib::picked_edges(&block, &pick).unwrap();
        let original_upright = origin(original[0]);
        assert_eq!(over_block.faces[cylinder].origins, [original_upright]);
        let topology = rounded.topology();
        for seam in later.seams {
            let patch = made.iter().copied().find(|&i| h.faces[i].origins.contains(&origin(seam))).unwrap();
            assert_eq!(h.faces[patch].origins.len(), 2);
            assert!(h.faces[patch].origins.contains(&origin(upright)));
            assert!(!h.edges.iter().any(|e| e.origins.contains(&EdgeOrigin::Edge { operand: 0, edge: seam })));

            // Read adjacency from the two bodies. Swapping the patches' seam labels
            // would name the other rim's strips, even with both seams accounted for.
            let sides = topology.face_edge_loops(patch).unwrap();
            let neighbours: BTreeSet<_> =
                sides.iter().flatten().flat_map(|&(e, _)| topology.edge_faces(e as usize)).filter(|&i| i != patch).collect();
            assert!(neighbours.contains(&cylinder));

            // The lower R5 ball has three neighbours and the upper R2.5 torus
            // four. Pick their rim edges independently on the sharp block.
            let z = match neighbours.len() {
                3 => 0.0,
                4 => 12.0,
                _ => panic!("unexpected patch neighbours {neighbours:?}"),
            };
            let (rim_edges, _) = crate::blend_smlib::picked_edges(&block, &rim(z)[1..=2]).unwrap();
            let mut expected = [origin(rim_edges[0]), origin(rim_edges[1])];
            expected.sort_unstable();
            let strips = both.topology().edge_faces(seam);
            assert_eq!(strips.len(), 2);
            let mut adjacent = Vec::new();
            for face in strips {
                let strip = neighbours.iter().copied().find(|&i| h.faces[i].origins == [FaceOrigin::Face { operand: 0, face }]).unwrap();
                let origins = &over_block.faces[strip].origins;
                assert_eq!(origins.len(), 1);
                adjacent.push(origins[0]);
            }
            adjacent.sort_unstable();
            assert_eq!(adjacent, expected);
            let mut patch_origins = [original_upright, expected[0], expected[1]];
            patch_origins.sort_unstable();
            assert_eq!(over_block.faces[patch].origins, patch_origins);
        }
        // Each of the six planes and eight earlier strips still has one face of its own.
        assert_eq!(both.face_count(), 14);
        for face in 0..both.face_count() {
            let from = FaceOrigin::Face { operand: 0, face };
            assert_eq!(h.faces.iter().filter(|p| p.origins == [from]).count(), 1);
        }
    }

    /// Re-blending earlier rounds with a later fillet whose [`crate::FilletTurn`] differs must
    /// keep each earlier Turn corner's own turn choice and preserve rebased history across
    /// sequential corners:
    /// 1. on a clean 90° L-block (`30 x 30 x 10` less a `15 x 15 x 10` cutout, `r = 2` everywhere),
    ///    an untouched Mitred reflex corner stays Mitred across later Auto corners (exact
    ///    closed-form volume and face count at every step);
    /// 2. an untouched Swept reflex corner stays Swept across later Mitre corners (exact
    ///    closed-form volume and face count at every step);
    /// 3. when a later Auto fillet meets an earlier Mitred top loop and also introduces a new
    ///    bottom Turn corner, the top corner stays Mitred while the bottom corner sweeps; and
    /// 4. on a clean 90° box (`30 x 20 x 10`), multi-face 6-patch Setback corners (`r = 2` top,
    ///    `R = 3` vertical) compose and rebase cleanly across sequential later corners.
    #[test]
    fn reblend_preserves_earlier_turn_choice_and_history() {
        use solidcore_record::{Loop2, Plane, Region2, Vec2};
        use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI};

        // Clean 90° L-block (height 10): 5 convex 90° corners and 1 reflex 90° corner B at (15, 15).
        // Base area = 30*30 - 15*15 = 675, volume = 6750, perimeter L0 = 120.
        let outline = Loop2::polygon(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(30.0, 0.0),
            Vec2::new(30.0, 15.0),
            Vec2::new(15.0, 15.0),
            Vec2::new(15.0, 30.0),
            Vec2::new(0.0, 30.0),
        ]);
        let block = crate::extrude(&Plane::XY, &[Region2 { outer: outline, holes: vec![] }], 0.0, 10.0).unwrap().remove(0);
        assert!((vol(&block) - 6750.0).abs() < 1e-6);

        let top_edges = [
            Vec3::new(15.0, 0.0, 10.0),
            Vec3::new(30.0, 7.5, 10.0),
            Vec3::new(22.5, 15.0, 10.0),
            Vec3::new(15.0, 22.5, 10.0),
            Vec3::new(7.5, 30.0, 10.0),
            Vec3::new(0.0, 15.0, 10.0),
        ];
        let bot_edges = [
            Vec3::new(15.0, 0.0, 0.0),
            Vec3::new(30.0, 7.5, 0.0),
            Vec3::new(22.5, 15.0, 0.0),
            Vec3::new(15.0, 22.5, 0.0),
            Vec3::new(7.5, 30.0, 0.0),
            Vec3::new(0.0, 15.0, 0.0),
        ];
        let corner_c = Vec3::new(30.0, 15.0, 5.0);
        let corner_d = Vec3::new(30.0, 0.0, 5.0);
        let corner_a = Vec3::new(15.0, 30.0, 5.0);

        // Closed-form volumes for r = 2 on the 90° L-block (H = 10, L0 = 120):
        // - Top loop Mitred (5 convex, 1 reflex): removes 120 r^2 A - 8 r^3 M
        // - Top loop Swept (5 convex, 1 reflex horn torus): removes 120 r^2 A - (10 - pi/2) r^3 M
        // - Each vertical convex 90° edge meeting one horizontal loop in a radius-r sphere octant:
        //   removes (H - r) r^2 A + (2/3 - pi/6) r^3
        // - Vertical convex 90° edge meeting both loops in two sphere octants:
        //   removes (H - 2 r) r^2 A + 2 (2/3 - pi/6) r^3
        let r = 2.0_f64;
        let a = 1.0 - FRAC_PI_4;
        let m = 5.0 / 6.0 - FRAC_PI_4;
        let dv_loop_mitre = 120.0 * r * r * a - 8.0 * r.det_powi(3) * m;
        let dv_loop_swept = 120.0 * r * r * a - (10.0 - FRAC_PI_2) * r.det_powi(3) * m;
        let dv_vert_top = (10.0 - r) * r * r * a + (2.0 / 3.0 - PI / 6.0) * r.det_powi(3);
        let dv_vert_both = (10.0 - 2.0 * r) * r * r * a + 2.0 * (2.0 / 3.0 - PI / 6.0) * r.det_powi(3);

        // Corner B at (15, 15), material bisector (-1/sqrt(2), -1/sqrt(2)), radial distance s = 1:
        let u = FRAC_1_SQRT_2;
        let (bx, by) = (15.0 - u, 15.0 - u);
        let top_swept_pt = Vec3::new(bx, by, 8.0 + 3.0_f64.sqrt());
        let top_mitre_pt = Vec3::new(bx, by, 8.0 + (4.0 - (2.0 - u).det_powi(2)).sqrt());
        let bot_swept_pt = Vec3::new(bx, by, 2.0 - 3.0_f64.sqrt());
        let has_face_at = |b: &Body, p: Vec3| b.face_at_point(p).unwrap().is_some();

        // 1. Fillet1 = Mitre, then Fillet2..4 = Auto: Corner B stays Mitred and every step matches
        //    its exact closed-form volume and face count.
        let f1 = crate::blend_smlib::fillet(&block, &top_edges, r, crate::FilletTurn::Mitre).unwrap();
        assert_eq!(f1.face_count(), 14);
        assert!((vol(&f1) - (6750.0 - dv_loop_mitre)).abs() < 1e-6);
        assert!(has_face_at(&f1, top_mitre_pt) && !has_face_at(&f1, top_swept_pt));

        let mut cur = f1.clone();
        for (step, &edge) in [corner_c, corner_d, corner_a].iter().enumerate() {
            cur = crate::blend_smlib::fillet(&cur, &[edge], r, crate::FilletTurn::Auto).unwrap();
            let k = (step + 1) as f64;
            let want = 6750.0 - dv_loop_mitre - k * dv_vert_top;
            assert!(cur.validity().is_empty(), "step {}: {:?}", step + 2, cur.validity());
            assert!(cur.history().is_some(), "step {} must keep rebased history", step + 2);
            assert_eq!(cur.face_count(), 14 + 2 * (step + 1));
            assert!((vol(&cur) - want).abs() < 1e-6, "step {}: {} vs {want}", step + 2, vol(&cur));
            assert!(has_face_at(&cur, top_mitre_pt) && !has_face_at(&cur, top_swept_pt), "Corner B must remain Mitred at step {}", step + 2);
        }

        // 2. Reverse direction: Fillet1 = Auto (Swept Corner B), then Fillet2..4 = Mitre.
        let g1 = crate::blend_smlib::fillet(&block, &top_edges, r, crate::FilletTurn::Auto).unwrap();
        assert_eq!(g1.face_count(), 15);
        assert!((vol(&g1) - (6750.0 - dv_loop_swept)).abs() < 1e-6);
        assert!(has_face_at(&g1, top_swept_pt) && !has_face_at(&g1, top_mitre_pt));

        let mut cur = g1;
        for (step, &edge) in [corner_c, corner_d, corner_a].iter().enumerate() {
            cur = crate::blend_smlib::fillet(&cur, &[edge], r, crate::FilletTurn::Mitre).unwrap();
            let k = (step + 1) as f64;
            let want = 6750.0 - dv_loop_swept - k * dv_vert_top;
            assert!(cur.validity().is_empty(), "rev step {}: {:?}", step + 2, cur.validity());
            assert!(cur.history().is_some(), "rev step {} must keep rebased history", step + 2);
            assert_eq!(cur.face_count(), 15 + 2 * (step + 1));
            assert!((vol(&cur) - want).abs() < 1e-6, "rev step {}: {} vs {want}", step + 2, vol(&cur));
            assert!(has_face_at(&cur, top_swept_pt) && !has_face_at(&cur, top_mitre_pt), "Corner B must stay Swept at rev step {}", step + 2);
        }

        // 3. Mixed turns in one reblend: f1 (Mitre on top) followed by an Auto fillet on Corner C
        //    plus the bottom loop (exact closed-form volume, 24 faces).
        let mut h2_picks = vec![corner_c];
        h2_picks.extend_from_slice(&bot_edges);
        let h2 = crate::blend_smlib::fillet(&f1, &h2_picks, r, crate::FilletTurn::Auto).unwrap();
        let want_h2 = 6750.0 - dv_loop_mitre - dv_loop_swept - dv_vert_both;
        assert!(h2.validity().is_empty(), "{:?}", h2.validity());
        assert!(h2.history().is_some(), "h2 must keep rebased history over f1");
        assert_eq!(h2.face_count(), 24);
        assert!((vol(&h2) - want_h2).abs() < 1e-6, "{} vs {want_h2}", vol(&h2));
        assert!(has_face_at(&h2, top_mitre_pt) && !has_face_at(&h2, top_swept_pt), "top Corner B from f1 must remain Mitred");
        assert!(has_face_at(&h2, bot_swept_pt), "new bottom Corner B from h2 must be Swept");

        // 4. Clean 90° box (`30 x 20 x 10`): two sequential unequal-radius exact ring-torus corners
        //    (R=3 vertical after r=2 top loop, +2 faces per corner) followed by the remaining two
        //    R=2 vertical corners (+2 faces per corner) compose and rebase cleanly, leaving every
        //    curved seam G1 (`kink < 0.01°`).
        let bx = box_solid(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0)).unwrap();
        let bx_top = [Vec3::new(15.0, 0.0, 10.0), Vec3::new(30.0, 10.0, 10.0), Vec3::new(15.0, 20.0, 10.0), Vec3::new(0.0, 10.0, 10.0)];
        let (v1, v2, v3, v4) = (Vec3::new(30.0, 0.0, 5.0), Vec3::new(30.0, 20.0, 5.0), Vec3::new(0.0, 0.0, 5.0), Vec3::new(0.0, 20.0, 5.0));
        let s1 = crate::blend_smlib::fillet(&bx, &bx_top, 2.0, crate::FilletTurn::Mitre).unwrap();
        let s2 = crate::blend_smlib::fillet(&s1, &[v1], 3.0, crate::FilletTurn::Auto).unwrap();
        assert!(s2.validity().is_empty() && s2.history().is_some());
        assert_eq!(s2.face_count(), 12);
        let s3 = crate::blend_smlib::fillet(&s2, &[v2], 3.0, crate::FilletTurn::Auto).unwrap();
        assert!(s3.validity().is_empty() && s3.history().is_some());
        assert_eq!(s3.face_count(), 14);
        let s4 = crate::blend_smlib::fillet(&s3, &[v3, v4], 2.0, crate::FilletTurn::Auto).unwrap();
        assert!(s4.validity().is_empty() && s4.history().is_some());
        assert_eq!(s4.face_count(), 18);
        assert!(kink(&s4) < 0.01);
        let mut bx_all: Vec<Vec3> = bx_top.to_vec();
        bx_all.extend([v1, v2, v3, v4]);
        let bx_oracle = crate::blend_smlib::fillet_each(&bx, &bx_all, &[2.0, 2.0, 2.0, 2.0, 3.0, 3.0, 2.0, 2.0], crate::FilletTurn::Mitre).unwrap();
        assert_eq!(s4.face_count(), bx_oracle.face_count());
        assert!((vol(&s4) - vol(&bx_oracle)).abs() < 1e-6, "{} vs {}", vol(&s4), vol(&bx_oracle));
    }

    /// A later round at a corner where earlier rounds meet blends them again on the body they
    /// were made on (`blend_smlib`'s `reblend`), which finds their edges and the middles to pick
    /// them by on that body's B-rep, not on a mesh of it: `before` keeps the meshes made of it,
    /// and none is. The corners come out as [`three_rounds_at_a_corner`] derives them: the cube
    /// less three rounds of 2 mm and the sphere octant where they meet, and with a third round of
    /// 3 mm the torus about its cylinder (Pappus). Both are one shell of 6 planes, 3 cylinders and
    /// the corner patch; the 9 untouched cube edges, 2 lines along each round and an arc at its
    /// far end, and the patch's edges: the octant's 3 arcs (21 edges, 13 vertices), the torus's 2
    /// sections, its arc on the top and its arc on the third round (22 edges, 14 vertices).
    #[test]
    fn a_corner_blended_again_meshes_no_body() {
        let (bx, a, b, c) = setup();
        let ab = fillet(&bx, &[a, b], 2.0).unwrap();
        let (_, edges, turn) = ab.rounds().unwrap();
        let edges = edges.to_vec();
        let before = bx.keeping_meshes();
        let ab = ab.clone().with_rounds(&before, edges, turn);
        let pi = std::f64::consts::PI;
        let spandrel = 1.0 - 0.25 * pi;
        let sphere = 8000.0 - 3.0 * spandrel * 4.0 * 18.0 - 8.0 * (1.0 - pi / 6.0);
        let r = fillet(&ab, &crate::tangent_chain(&ab, &[c]).unwrap(), 2.0).unwrap();
        assert_eq!((r.shell_count(), r.face_count(), r.edge_count(), r.vertex_count()), (1, 10, 21, 13));
        assert!(r.validity().is_empty(), "{:?}", r.validity());
        assert!((vol(&r) - sphere).abs() < 1e-11 * sphere, "{} vs {sphere}", vol(&r));
        let (small_r, big_r) = (2.0_f64, 3.0_f64);
        let torus = 8000.0
            - 20.0 * big_r * big_r * spandrel
            - 2.0 * (20.0 - big_r) * small_r * small_r * spandrel
            - 0.5 * pi * (big_r * small_r * small_r * spandrel - small_r.det_powi(3) * (5.0 / 6.0 - 0.25 * pi));
        let r = fillet(&ab, &[c], 3.0).unwrap();
        assert_eq!((r.shell_count(), r.face_count(), r.edge_count(), r.vertex_count()), (1, 10, 22, 14));
        assert!(r.validity().is_empty(), "{:?}", r.validity());
        assert!((vol(&r) - torus).abs() < 1e-11 * torus, "{} vs {torus}", vol(&r));
        assert_eq!(before.cached_mesh_count(), 0, "the corner's edges are found on the B-rep");
    }

    /// [`round_levels`] composes once per round on record, where the old walk composed from the
    /// top at every depth ([`down`]), and gives the same levels.
    mod round_levels_walk {
        use super::*;
        use solidcore_record::{Loop2, Plane, Region2, Vec2};

        /// The old walk, kept as the reference: `down(body, k + 1)` at every depth `k`.
        fn by_down(body: &Body) -> Vec<(Rounds, History)> {
            let mut levels: Vec<(Rounds, History)> = Vec::new();
            while let Some(h) = down(body, levels.len() + 1) {
                let Some(r) = (match levels.last() {
                    None => body.rounds.as_deref().and_then(RoundsOf::get).cloned(),
                    Some((r, _)) => r.before.rounds.as_deref().and_then(RoundsOf::get).cloned(),
                }) else {
                    break;
                };
                levels.push((r, h));
            }
            levels
        }

        /// Both walks match to the bit: (levels, compositions of the old walk, of the new one).
        fn both(body: &Body) -> (usize, usize, usize) {
            let counted = |walk: &dyn Fn(&Body) -> Vec<(Rounds, History)>| {
                COMPOSED.with(|c| c.set(0));
                let levels = walk(body);
                (levels, COMPOSED.with(std::cell::Cell::get))
            };
            let ((old, old_n), (new, new_n)) = (counted(&by_down), counted(&round_levels));
            assert_eq!(old.len(), new.len());
            let bits = |r: &Rounds| r.edges.iter().map(|(e, x)| (*e, x.to_bits())).collect::<Vec<_>>();
            for ((ra, ha), (rb, hb)) in old.iter().zip(&new) {
                assert_eq!(ha, hb);
                assert_eq!((bits(ra), ra.turn), (bits(rb), rb.turn));
                assert_eq!(ra.before.history(), rb.before.history());
                assert_eq!((ra.before.face_count(), ra.before.edge_count()), (rb.before.face_count(), rb.before.edge_count()));
            }
            (new.len(), old_n, new_n)
        }

        #[test]
        fn stacked_rounds_compose_once_per_level() {
            // A prism over a regular 12-gon, its upright edges rounded one fillet at a time in a
            // shuffled order with radii from 0.5 to 1.5 mm (fixed seed).
            let n = 12;
            let at = |k: usize| std::f64::consts::TAU * k as f64 / n as f64;
            use cad_geom::det::DetMath;
            let outline: Vec<Vec2> = (0..n).map(|k| Vec2::new(30.0 * at(k).det_cos(), 30.0 * at(k).det_sin())).collect();
            let prism = crate::extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(&outline), holes: vec![] }], 0.0, 10.0).unwrap().remove(0);
            let mut seed = 28646_u64;
            let mut next = || {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                usize::try_from(seed >> 33).unwrap()
            };
            let mut order: Vec<usize> = (0..n).collect();
            for i in (1..n).rev() {
                order.swap(i, next() % (i + 1));
            }
            let mut cur = prism;
            assert_eq!(both(&cur), (0, 0, 0));
            for (step, &k) in order.iter().enumerate() {
                let radius = 0.5 + (next() % 1001) as f64 / 1000.0;
                cur = fillet(&cur, &[Vec3::new(30.0 * at(k).det_cos(), 30.0 * at(k).det_sin(), 5.0)], radius).unwrap();
                // L levels: the old walk composed L (L - 1) / 2 + L - 1 times, the new one L - 1.
                let l = step + 1;
                assert_eq!(both(&cur), (l, l * (l - 1) / 2 + l - 1, l - 1), "step {step}");
            }
            // 12 levels: 77 compositions down to 11.
            assert_eq!(both(&cur), (12, 77, 11));
        }

        #[test]
        fn walks_stop_and_reblend_alike() {
            // A chamfer keeps no rounds: the walk stops at it, two rounds above it.
            let (bx, a, b, c) = setup();
            let top = fillet(&bx, &[a], 1.0).unwrap();
            let cut = crate::chamfer(&top, &[Vec3::new(0.0, 10.0, 20.0)], 1.0).unwrap();
            let one = fillet(&cut, &[Vec3::new(10.0, 0.0, 0.0)], 1.0).unwrap();
            let two = fillet(&one, &[Vec3::new(10.0, 20.0, 0.0)], 1.5).unwrap();
            assert_eq!(both(&two), (2, 2, 1));
            // Two rounds meeting in a mitre, then the third edge at that corner, blended with
            // them again: its history over theirs goes through the seam (compose_rounds' case).
            let ab = fillet(&bx, &[a, b], 2.0).unwrap();
            for r in [fillet(&ab, &crate::tangent_chain(&ab, &[c]).unwrap(), 2.0).unwrap(), fillet(&ab, &[c], 3.0).unwrap()] {
                let (levels, old, new) = both(&r);
                assert!((1..=2).contains(&levels) && new <= old, "{levels} {old} {new}");
            }
        }
    }
}

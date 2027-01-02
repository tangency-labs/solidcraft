//! Exact face and edge history: for each face and edge of an operation's result, what it came
//! from among the operation's operands, recorded by the code that built it (never sampled).
//!
//! Indices are canonical face and edge indices (docs/native-brep.md, "Canonical order"), the
//! positions in a body's face order and edge order. Operand numbers are positions in the
//! operation's own operand list, which each operation documents. An operation returns its
//! history beside the B-rep; a backend that cannot report it returns none and never guesses.
//! These are the runtime types; the saved form is the record's (`solidcore_record::brep::envelope`),
//! kept separate so that a change here cannot redefine saved fields. The record re-exports them as
//! `solidcore_record::brep::history`; `solidcraft_kernel::history` re-exports them and adds what
//! needs a kernel body. Plain data with no kernel in it: they move between kernels with a body.

use std::collections::{BTreeSet, HashMap};

/// Why a history could not be composed or checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed(pub &'static str);

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "history: {}", self.0)
    }
}

impl std::error::Error for Failed {}

type Result<T> = std::result::Result<T, Failed>;

fn failed(detail: &'static str) -> Failed {
    Failed(detail)
}

/// Where a result face came from.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum FaceOrigin {
    /// A face of input `operand` (its index in the operand's face order).
    Face { operand: usize, face: usize },
    /// Swept from segment `segment` of the profile's loops (in order: outer, then holes).
    Profile { segment: usize },
    /// The start or end cap of a sweep (the profile itself, or where it ends up).
    Cap { end: bool },
    /// Made in place of edge `edge` of input `operand` (a fillet or chamfer).
    Edge { operand: usize, edge: usize },
    /// An offset of face `face` of input `operand` (a shell's inner wall).
    Offset { operand: usize, face: usize },
}

/// How a result face relates to its origins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Change {
    /// The same face as its origin (same region).
    Kept,
    /// Its origin's surface, trimmed differently.
    Modified,
    /// One of several result faces made from one input face.
    Split,
    /// Made from several input faces (coplanar or cosurface faces joined).
    Merged,
    /// New to the operation (no input face under it).
    Generated,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FaceProv {
    pub origins: Vec<FaceOrigin>,
    pub change: Change,
}

/// One side of a meeting: the origins of the face on that side of the edge. One origin, or
/// several where that face was made from several (a merged face) and the edge lies along it
/// as a whole. Never empty; sorted, without repeats, so equal sides compare equal.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Side(Vec<FaceOrigin>);

impl Side {
    /// The side made of `origins` (in any order, repeats allowed); `None` when there are none.
    pub fn new(origins: impl IntoIterator<Item = FaceOrigin>) -> Option<Side> {
        let side = Side::canonical(origins.into_iter().collect());
        (!side.0.is_empty()).then_some(side)
    }

    /// Its origins, sorted.
    pub fn origins(&self) -> &[FaceOrigin] {
        &self.0
    }

    /// The side's one origin, when it has exactly one.
    pub fn single(&self) -> Option<FaceOrigin> {
        match self.0.as_slice() {
            [o] => Some(*o),
            _ => None,
        }
    }

    /// The same side with each origin mapped by `f` (failing where `f` does).
    pub fn try_map<E>(
        &self,
        f: impl Fn(FaceOrigin) -> std::result::Result<FaceOrigin, E>,
    ) -> std::result::Result<Side, E> {
        Ok(Side::canonical(
            self.0
                .iter()
                .map(|o| f(*o))
                .collect::<std::result::Result<_, E>>()?,
        ))
    }

    /// The same side with each origin's operand renumbered by `f`.
    #[must_use]
    pub fn map_operand(&self, f: impl Fn(usize) -> usize) -> Side {
        Side::canonical(self.0.iter().map(|o| o.map_operand(&f)).collect())
    }

    /// `origins` sorted, without repeats.
    fn canonical(mut origins: Vec<FaceOrigin>) -> Side {
        origins.sort_unstable();
        origins.dedup();
        Side(origins)
    }
}

impl From<FaceOrigin> for Side {
    fn from(origin: FaceOrigin) -> Side {
        Side(vec![origin])
    }
}

/// Where a result edge came from.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum EdgeOrigin {
    /// (Part of) edge `edge` of input `operand`.
    Edge { operand: usize, edge: usize },
    /// Where two faces meet that met nowhere before (a boolean's intersection curve): the
    /// origins of the face on each side, `a <= b` (made with [`EdgeOrigin::meet`]).
    Meet { a: Side, b: Side },
}

/// A result edge: the result faces it separates and what it came from (empty when it is new
/// and lies between faces new to the operation, or between two pieces of one face: a split
/// line).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EdgeProv {
    pub faces: Vec<usize>,
    pub origins: Vec<EdgeOrigin>,
}

/// History of an operation's result: one entry per face and per edge, in the result's orders.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct History {
    /// How many operands the operation had.
    pub operands: usize,
    pub faces: Vec<FaceProv>,
    pub edges: Vec<EdgeProv>,
}

impl FaceOrigin {
    /// The same origin with its operand (if it has one) renumbered by `f`.
    #[must_use]
    pub fn map_operand(self, f: impl Fn(usize) -> usize) -> FaceOrigin {
        match self {
            FaceOrigin::Face { operand, face } => FaceOrigin::Face {
                operand: f(operand),
                face,
            },
            FaceOrigin::Edge { operand, edge } => FaceOrigin::Edge {
                operand: f(operand),
                edge,
            },
            FaceOrigin::Offset { operand, face } => FaceOrigin::Offset {
                operand: f(operand),
                face,
            },
            other => other,
        }
    }
}

impl EdgeOrigin {
    /// Where the faces with origins `a` and `b` (sides, or single origins) meet, in canonical
    /// order (the lesser side first).
    pub fn meet(a: impl Into<Side>, b: impl Into<Side>) -> EdgeOrigin {
        let (a, b) = (a.into(), b.into());
        if a <= b {
            EdgeOrigin::Meet { a, b }
        } else {
            EdgeOrigin::Meet { a: b, b: a }
        }
    }

    /// The same origin with its operands renumbered by `f`.
    #[must_use]
    pub fn map_operand(&self, f: impl Fn(usize) -> usize) -> EdgeOrigin {
        match self {
            EdgeOrigin::Edge { operand, edge } => EdgeOrigin::Edge {
                operand: f(*operand),
                edge: *edge,
            },
            EdgeOrigin::Meet { a, b } => EdgeOrigin::meet(a.map_operand(&f), b.map_operand(&f)),
        }
    }
}

impl History {
    /// Check that this history describes a result with `result` (faces, edges) made from operands
    /// with `counts`: one entry per face and edge, and every origin within its operand's faces
    /// and edges.
    pub fn check_counts(&self, result: (usize, usize), counts: &[(usize, usize)]) -> Result<()> {
        if self.operands != counts.len() {
            return Err(failed("operand count does not match"));
        }
        if self.faces.len() != result.0 || self.edges.len() != result.1 {
            return Err(failed("entries do not match the result's faces and edges"));
        }
        let face_ok = |o: &FaceOrigin| match *o {
            FaceOrigin::Face { operand, face } | FaceOrigin::Offset { operand, face } => {
                counts.get(operand).is_some_and(|c| face < c.0)
            }
            FaceOrigin::Edge { operand, edge } => counts.get(operand).is_some_and(|c| edge < c.1),
            FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => true,
        };
        if !self.faces.iter().all(|f| f.origins.iter().all(face_ok)) {
            return Err(failed("a face origin lies outside its operand"));
        }
        for e in &self.edges {
            if e.faces.iter().any(|f| *f >= self.faces.len()) {
                return Err(failed("an edge lies on a face outside the result"));
            }
            let ok = e.origins.iter().all(|o| match o {
                EdgeOrigin::Edge { operand, edge } => {
                    counts.get(*operand).is_some_and(|c| *edge < c.1)
                }
                EdgeOrigin::Meet { a, b } => a.origins().iter().chain(b.origins()).all(face_ok),
            });
            if !ok {
                return Err(failed("an edge origin lies outside its operand"));
            }
            if e.origins
                .iter()
                .any(|o| matches!(o, EdgeOrigin::Meet { a, b } if a > b))
            {
                return Err(failed("a meeting's sides are out of order"));
            }
        }
        Ok(())
    }

    /// Compose with the history of the operation that made operand `k`: origins on operand `k`
    /// become that operation's origins, its operands (none, for a body made from a sketch)
    /// taking `k`'s place in the operand list; a meeting's side becomes the origins of the faces
    /// it names (several where that operation merged faces); a blend of an edge that operation
    /// joined from pieces of its operands' edges becomes a blend of each piece. Fails, without
    /// changing `self`, where a lineage cannot be expressed (an offset of a face that operation
    /// generated or merged, a blend of an edge it generated, a meeting with a face it made from
    /// nothing).
    pub fn substitute(&mut self, k: usize, inner: &History) -> Result<()> {
        if k >= self.operands {
            return Err(failed("no such operand"));
        }
        let n = inner.operands;
        let sub = Substitution {
            inner: |op: usize| (op == k).then_some((inner, k)),
            // Operands before k stay, k's come in at k, those after k move by n - 1.
            outer: |op: usize| if op < k { op } else { op + n - 1 },
        };
        let mut faces = Vec::with_capacity(self.faces.len());
        for f in &self.faces {
            let mut origins = BTreeSet::new();
            let mut kept = f.change == Change::Kept;
            for o in &f.origins {
                let (os, change) = sub.face(*o)?;
                origins.extend(os);
                kept &= change.is_none_or(|c| c == Change::Kept);
            }
            let origins: Vec<FaceOrigin> = origins.into_iter().collect();
            let from_a_face = origins.iter().any(|o| matches!(o, FaceOrigin::Face { .. }));
            let change = composed_change(f.change, kept, origins.len(), from_a_face);
            faces.push(FaceProv { origins, change });
        }
        // Split where an origin lies under several composed faces (pieces the inner operation
        // split and this one joined back, or dropped all but one of, are not).
        mark_shared_split(&mut faces);
        let mut edges = Vec::with_capacity(self.edges.len());
        for e in &self.edges {
            edges.push(sub.edge(e)?);
        }
        self.operands = self.operands + n - 1;
        self.faces = faces;
        self.edges = edges;
        Ok(())
    }

    /// Compose with the histories of the operations that made every operand, `inners[k]` the
    /// one that made operand `k`: what [`History::substitute`] gives for each operand in turn,
    /// last first, in one pass over the faces and edges rather than one per operand, which made
    /// a join of many bodies quadratic (#28865). The operands of `inners[k]` come in after
    /// those of the inners before it. Fails, without changing `self`, where one of those steps
    /// would (the reason given may be another step's), or where `inners` is not one history
    /// per operand.
    pub fn substitute_all(&mut self, inners: &[&History]) -> Result<()> {
        let n = inners.len();
        if n != self.operands {
            return Err(failed("operand histories do not match"));
        }
        if n == 0 {
            return Ok(());
        }
        let offsets: Vec<usize> = inners
            .iter()
            .scan(0, |next, inner| {
                let at = *next;
                *next += inner.operands;
                Some(at)
            })
            .collect();
        let total: usize = inners.iter().map(|inner| inner.operands).sum();
        let sub = Substitution {
            inner: |op: usize| Some((*inners.get(op)?, *offsets.get(op)?)),
            // An origin on an operand past the last moved past each step's operands.
            outer: |op: usize| op - n + total,
        };
        // Made at their size: a history is kept as long as the body it is of.
        let mut faces = Vec::with_capacity(self.faces.len());
        for f in &self.faces {
            faces.push(sub.face_after_steps(f, n)?);
        }
        mark_shared_split(&mut faces);
        let mut edges = Vec::with_capacity(self.edges.len());
        for e in &self.edges {
            edges.push(sub.edge(e)?);
        }
        self.operands = total;
        self.faces = faces;
        self.edges = edges;
        Ok(())
    }

    /// Renumber the operands: operand `i` becomes `map[i]` of `operands` (several may become
    /// one, which joins their origins), or is dropped (`None`), which fails, without changing
    /// `self`, where an origin lies on it.
    pub fn renumber(&mut self, map: &[Option<usize>], operands: usize) -> Result<()> {
        if map.len() != self.operands || map.iter().flatten().any(|op| *op >= operands) {
            return Err(failed("operand map does not match"));
        }
        let to = |op: usize| {
            map.get(op)
                .copied()
                .flatten()
                .ok_or_else(|| failed("an origin lies on a dropped operand"))
        };
        let face = |o: FaceOrigin| -> Result<FaceOrigin> {
            Ok(match o {
                FaceOrigin::Face { operand, face } => FaceOrigin::Face {
                    operand: to(operand)?,
                    face,
                },
                FaceOrigin::Edge { operand, edge } => FaceOrigin::Edge {
                    operand: to(operand)?,
                    edge,
                },
                FaceOrigin::Offset { operand, face } => FaceOrigin::Offset {
                    operand: to(operand)?,
                    face,
                },
                other => other,
            })
        };
        let mut faces = Vec::with_capacity(self.faces.len());
        for f in &self.faces {
            let origins: BTreeSet<FaceOrigin> =
                f.origins.iter().map(|o| face(*o)).collect::<Result<_>>()?;
            // Origins that became one are one face: no longer a merge.
            let change = if f.change == Change::Merged && origins.len() == 1 {
                Change::Modified
            } else {
                f.change
            };
            faces.push(FaceProv {
                origins: origins.into_iter().collect(),
                change,
            });
        }
        let mut edges = Vec::with_capacity(self.edges.len());
        for e in &self.edges {
            let origins: BTreeSet<EdgeOrigin> = e
                .origins
                .iter()
                .map(|o| match o {
                    EdgeOrigin::Edge { operand, edge } => Ok(EdgeOrigin::Edge {
                        operand: to(*operand)?,
                        edge: *edge,
                    }),
                    EdgeOrigin::Meet { a, b } => {
                        Ok(EdgeOrigin::meet(a.try_map(face)?, b.try_map(face)?))
                    }
                })
                .collect::<Result<_>>()?;
            edges.push(EdgeProv {
                faces: e.faces.clone(),
                origins: origins.into_iter().collect(),
            });
        }
        self.operands = operands;
        self.faces = faces;
        self.edges = edges;
        Ok(())
    }

    /// [`History::renumber`], consuming.
    pub fn renumbered(mut self, map: &[Option<usize>], operands: usize) -> Result<History> {
        self.renumber(map, operands)?;
        Ok(self)
    }

    /// [`History::substitute`], consuming.
    pub fn substituted(mut self, k: usize, inner: &History) -> Result<History> {
        self.substitute(k, inner)?;
        Ok(self)
    }

    /// This history, whose operand `i` was made by the operation `parts[i]` describes (all of
    /// them over the same operands), as a history over those operands.
    pub fn over(mut self, parts: &[&History]) -> Result<History> {
        let n = parts.first().map_or(0, |p| p.operands);
        if parts.len() != self.operands || parts.iter().any(|p| p.operands != n) {
            return Err(failed("operand histories do not match"));
        }
        // Each part's operands come in at its place: then part i's operand j is i * n + j.
        for (k, part) in parts.iter().enumerate().rev() {
            self.substitute(k, part)?;
        }
        let map: Vec<Option<usize>> = (0..self.operands).map(|op| op.checked_rem(n)).collect();
        self.renumber(&map, n)?;
        Ok(self)
    }
}

/// How a composition maps origins, shared by [`History::substitute`] (one operand replaced)
/// and [`History::substitute_all`] (every one), so that both apply the same rules.
struct Substitution<I, O> {
    /// The history that replaces operand `op` and the number its first operand takes (`None`:
    /// `op` is not replaced).
    inner: I,
    /// The new number of an operand that is not replaced.
    outer: O,
}

impl<'h, I, O> Substitution<I, O>
where
    I: Fn(usize) -> Option<(&'h History, usize)>,
    O: Fn(usize) -> usize,
{
    /// A face origin as origins of the composed operation, with the inner face's change where
    /// it came from one.
    fn face(&self, o: FaceOrigin) -> Result<(Vec<FaceOrigin>, Option<Change>)> {
        let Some((inner, at)) = operand_of(o).and_then(&self.inner) else {
            return Ok((vec![o.map_operand(&self.outer)], None));
        };
        let lifted = |op: usize| op + at;
        match o {
            FaceOrigin::Face { face, .. } => {
                let p = inner_face(inner, face)?;
                Ok((
                    p.origins.iter().map(|x| x.map_operand(lifted)).collect(),
                    Some(p.change),
                ))
            }
            FaceOrigin::Offset { face, .. } => match inner_face(inner, face)?.origins.as_slice() {
                [FaceOrigin::Face { operand, face }] => Ok((
                    vec![FaceOrigin::Offset {
                        operand: lifted(*operand),
                        face: *face,
                    }],
                    None,
                )),
                _ => Err(failed(
                    "an offset of a face the inner operation generated or merged",
                )),
            },
            // A blend of an edge that comes whole from edges of the inner operation's
            // operands (one, or the pieces it joined into one) is a blend of each of them.
            FaceOrigin::Edge { edge, .. } => {
                let origins = &inner_edge(inner, edge)?.origins;
                let pieces: Vec<FaceOrigin> = origins
                    .iter()
                    .map_while(|o| match o {
                        EdgeOrigin::Edge { operand, edge } => Some(FaceOrigin::Edge {
                            operand: lifted(*operand),
                            edge: *edge,
                        }),
                        EdgeOrigin::Meet { .. } => None,
                    })
                    .collect();
                if pieces.is_empty() || pieces.len() != origins.len() {
                    return Err(failed("a blend of an edge the inner operation generated"));
                }
                Ok((pieces, None))
            }
            FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => Ok((vec![o], None)),
        }
    }

    /// One side of a meeting: the origins of what its faces were made from.
    fn side(&self, s: &Side) -> Result<Side> {
        let mut origins = Vec::new();
        for o in s.origins() {
            origins.extend(self.face(*o)?.0);
        }
        Side::new(origins)
            .ok_or_else(|| failed("an edge meets a face the inner operation made from nothing"))
    }

    /// Edge `e` of the outer result, its origins composed.
    fn edge(&self, e: &EdgeProv) -> Result<EdgeProv> {
        let mut origins = BTreeSet::new();
        for o in &e.origins {
            match o {
                EdgeOrigin::Edge { operand, edge } => {
                    if let Some((inner, at)) = (self.inner)(*operand) {
                        origins.extend(
                            inner_edge(inner, *edge)?
                                .origins
                                .iter()
                                .map(|x| x.map_operand(|op| op + at)),
                        );
                    } else {
                        origins.insert(o.map_operand(&self.outer));
                    }
                }
                EdgeOrigin::Meet { a, b } => {
                    origins.insert(EdgeOrigin::meet(self.side(a)?, self.side(b)?));
                }
            }
        }
        Ok(EdgeProv {
            faces: e.faces.clone(),
            origins: origins.into_iter().collect(),
        })
    }

    /// Face `f` of a history over `n` operands, every one replaced, composed as one
    /// [`History::substitute`] per operand, last first, composes it, before the last step
    /// marks the faces that share an origin `Split`. Each step gave every face a change from
    /// its change before and its origins after; a step that maps none of a face's origins
    /// leaves that change as it is once the first step (the last operand's) has put it in line
    /// with them, so that step and those on the face's own operands are replayed. A step's
    /// `Split` mark before the last is left out: it only stopped a later `Kept`, and the faces
    /// that shared that one origin share what it maps to, so the last step marks the face
    /// `Split` again.
    fn face_after_steps(&self, f: &FaceProv, n: usize) -> Result<FaceProv> {
        let step = |o: &FaceOrigin| operand_of(*o).filter(|k| *k < n);
        let is_face = |o: &FaceOrigin| matches!(o, FaceOrigin::Face { .. });
        // Origins a step will map, last operand first; no step maps the others, each only
        // renumbers them.
        let distinct: BTreeSet<FaceOrigin> = f.origins.iter().copied().collect();
        let (mut pending, others): (Vec<FaceOrigin>, Vec<FaceOrigin>) =
            distinct.into_iter().partition(|o| step(o).is_some());
        pending.sort_by_key(|o| std::cmp::Reverse(step(o)));
        let mut origins = BTreeSet::new();
        for o in others {
            origins.extend(self.face(o)?.0);
        }
        let mut mapped_faces = origins.iter().filter(|o| is_face(o)).count();
        let mut pending_faces = pending.iter().filter(|o| is_face(o)).count();
        let mut done = 0;
        let mut change = f.change;
        if pending.first().and_then(step) != Some(n - 1) {
            let from_a_face = mapped_faces + pending_faces > 0;
            let origins = origins.len() + pending.len();
            change = composed_change(change, change == Change::Kept, origins, from_a_face);
        }
        while let Some(k) = pending.get(done).and_then(step) {
            let mut kept = change == Change::Kept;
            while let Some(o) = pending.get(done).filter(|o| step(o) == Some(k)) {
                let (mapped, inner) = self.face(*o)?;
                kept &= inner.is_none_or(|c| c == Change::Kept);
                pending_faces -= usize::from(is_face(o));
                for x in mapped {
                    if origins.insert(x) && is_face(&x) {
                        mapped_faces += 1;
                    }
                }
                done += 1;
            }
            let from_a_face = mapped_faces + pending_faces > 0;
            let left = origins.len() + pending.len() - done;
            change = composed_change(change, kept, left, from_a_face);
        }
        Ok(FaceProv {
            origins: origins.into_iter().collect(),
            change,
        })
    }
}

/// The operand an origin lies on, if it lies on one.
fn operand_of(o: FaceOrigin) -> Option<usize> {
    match o {
        FaceOrigin::Face { operand, .. }
        | FaceOrigin::Edge { operand, .. }
        | FaceOrigin::Offset { operand, .. } => Some(operand),
        FaceOrigin::Profile { .. } | FaceOrigin::Cap { .. } => None,
    }
}

/// Face `face` of an inner result.
fn inner_face(inner: &History, face: usize) -> Result<&FaceProv> {
    inner
        .faces
        .get(face)
        .ok_or_else(|| failed("a face origin lies outside the inner result"))
}

/// Edge `edge` of an inner result.
fn inner_edge(inner: &History, edge: usize) -> Result<&EdgeProv> {
    inner
        .edges
        .get(edge)
        .ok_or_else(|| failed("an edge origin lies outside the inner result"))
}

/// The change of a composed face whose change was `before`: `kept` where it and every inner
/// face it came from were Kept; `origins` its composed origins, `from_a_face` where one of them
/// is a face.
fn composed_change(before: Change, kept: bool, origins: usize, from_a_face: bool) -> Change {
    if before == Change::Generated || !from_a_face {
        Change::Generated
    } else if origins > 1 {
        Change::Merged
    } else if kept {
        Change::Kept
    } else {
        Change::Modified
    }
}

/// Faces of one origin that is under other faces too, and that still say Kept or Modified,
/// are Split (also where histories are put side by side: pieces of one body can share a
/// source).
pub fn mark_shared_split(faces: &mut [FaceProv]) {
    let mut uses: HashMap<FaceOrigin, usize> = HashMap::new();
    for o in faces.iter().flat_map(|f| &f.origins) {
        *uses.entry(*o).or_default() += 1;
    }
    for f in faces.iter_mut() {
        if matches!(f.change, Change::Kept | Change::Modified)
            && let [o] = f.origins.as_slice()
            && uses.get(o).copied().unwrap_or(0) > 1
        {
            f.change = Change::Split;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An operation's history over one operand, its one edge made from `origins`.
    fn joining(origins: Vec<EdgeOrigin>) -> History {
        History {
            operands: 1,
            faces: Vec::new(),
            edges: vec![EdgeProv {
                faces: Vec::new(),
                origins,
            }],
        }
    }

    /// A blend of that edge: one face from it.
    fn blend_of_edge_0() -> History {
        History {
            operands: 1,
            faces: vec![FaceProv {
                origins: vec![FaceOrigin::Edge {
                    operand: 0,
                    edge: 0,
                }],
                change: Change::Generated,
            }],
            edges: Vec::new(),
        }
    }

    #[test]
    fn a_blend_of_an_edge_joined_from_pieces_is_a_blend_of_each_piece() {
        let pieces = vec![
            EdgeOrigin::Edge {
                operand: 0,
                edge: 2,
            },
            EdgeOrigin::Edge {
                operand: 0,
                edge: 4,
            },
        ];
        let composed = blend_of_edge_0().substituted(0, &joining(pieces)).unwrap();
        assert_eq!(
            composed.faces[0].origins,
            vec![
                FaceOrigin::Edge {
                    operand: 0,
                    edge: 2
                },
                FaceOrigin::Edge {
                    operand: 0,
                    edge: 4
                },
            ]
        );
        // an edge the inner operation made from nothing still has no lineage to blend
        assert!(
            blend_of_edge_0()
                .substituted(0, &joining(Vec::new()))
                .is_err()
        );
    }

    /// `outer` composed with `inners`, one per operand, by one [`History::substitute`] per
    /// operand, last first.
    fn per_operand(mut outer: History, inners: &[&History]) -> Option<History> {
        for (k, inner) in inners.iter().enumerate().rev() {
            outer.substitute(k, inner).ok()?;
        }
        Some(outer)
    }

    /// `outer` composed by [`History::substitute_all`], checked against [`per_operand`], and
    /// left as it was where it fails.
    fn same(outer: &History, inners: &[&History]) -> Option<History> {
        let mut all = outer.clone();
        let composed = if all.substitute_all(inners).is_ok() {
            Some(all)
        } else {
            assert_eq!(&all, outer);
            None
        };
        assert_eq!(
            composed,
            per_operand(outer.clone(), inners),
            "{outer:?} over {inners:?}"
        );
        composed
    }

    /// A small xorshift: the same histories on every run.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n.max(1) as u64) as usize
        }

        /// An operand of `count`, now and then one past them.
        fn operand(&mut self, count: usize) -> usize {
            if count == 0 || self.below(20) == 0 {
                count + self.below(2)
            } else {
                self.below(count)
            }
        }
    }

    /// A face origin on operands with `counts` (faces, edges), now and then past its operand's.
    fn origin(rng: &mut Rng, counts: &[(usize, usize)]) -> FaceOrigin {
        let k = rng.operand(counts.len());
        let (faces, edges) = counts.get(k).copied().unwrap_or((2, 2));
        let past = rng.below(20) == 0;
        let (kind, r) = (rng.below(10), rng.below(1 << 20));
        let at = |n: usize| if past { n } else { r % n.max(1) };
        match kind {
            0 => FaceOrigin::Profile { segment: r % 3 },
            1 => FaceOrigin::Cap { end: r % 2 == 1 },
            2 => FaceOrigin::Edge {
                operand: k,
                edge: at(edges),
            },
            3 => FaceOrigin::Offset {
                operand: k,
                face: at(faces),
            },
            _ => FaceOrigin::Face {
                operand: k,
                face: at(faces),
            },
        }
    }

    /// A history of `faces` faces and `edges` edges over operands with `counts`: any changes,
    /// repeated origins, meetings in any order.
    fn random(rng: &mut Rng, counts: &[(usize, usize)], faces: usize, edges: usize) -> History {
        const CHANGES: [Change; 5] = [
            Change::Kept,
            Change::Modified,
            Change::Split,
            Change::Merged,
            Change::Generated,
        ];
        let faces: Vec<FaceProv> = (0..faces)
            .map(|_| {
                let origins = (0..rng.below(4)).map(|_| origin(rng, counts)).collect();
                FaceProv {
                    origins,
                    change: CHANGES[rng.below(5)],
                }
            })
            .collect();
        let side = |rng: &mut Rng| {
            Side::new(
                (0..=rng.below(2))
                    .map(|_| origin(rng, counts))
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        };
        let edges = (0..edges)
            .map(|_| {
                let origins = (0..rng.below(3))
                    .map(|_| {
                        if rng.below(2) == 0 {
                            let operand = rng.operand(counts.len());
                            let edge = rng.below(counts.get(operand).map_or(2, |c| c.1));
                            EdgeOrigin::Edge { operand, edge }
                        } else {
                            EdgeOrigin::Meet {
                                a: side(rng),
                                b: side(rng),
                            }
                        }
                    })
                    .collect();
                EdgeProv {
                    faces: vec![rng.below(faces.len()), rng.below(faces.len())],
                    origins,
                }
            })
            .collect();
        History {
            operands: counts.len(),
            faces,
            edges,
        }
    }

    #[test]
    fn every_operand_in_one_pass_composes_as_one_substitute_per_operand_does() {
        let mut rng = Rng(0x2886_5000_0001);
        let (mut composed, mut failed) = (0, 0);
        let mut changes = [false; 5];
        for _ in 0..20_000 {
            let inners: Vec<History> = (0..rng.below(5))
                .map(|_| {
                    let counts: Vec<(usize, usize)> = (0..rng.below(3))
                        .map(|_| (1 + rng.below(4), 1 + rng.below(4)))
                        .collect();
                    let (faces, edges) = (rng.below(5), rng.below(5));
                    random(&mut rng, &counts, faces, edges)
                })
                .collect();
            let counts: Vec<(usize, usize)> = inners
                .iter()
                .map(|h| (h.faces.len(), h.edges.len()))
                .collect();
            let (faces, edges) = (rng.below(7), rng.below(5));
            let outer = random(&mut rng, &counts, faces, edges);
            match same(&outer, &inners.iter().collect::<Vec<_>>()) {
                Some(history) => {
                    composed += 1;
                    for f in &history.faces {
                        changes[f.change as usize] = true;
                    }
                }
                None => failed += 1,
            }
        }
        assert!(
            composed > 2_000 && failed > 2_000 && changes == [true; 5],
            "{composed} composed, {failed} failed, {changes:?}"
        );
    }

    #[test]
    fn every_operand_in_one_pass_needs_one_history_per_operand() {
        let face = |operand, face| FaceOrigin::Face { operand, face };
        let prov = |origins: Vec<FaceOrigin>, change| FaceProv { origins, change };
        let history = |operands, faces| History {
            operands,
            faces,
            edges: Vec::new(),
        };
        let identity = history(1, vec![prov(vec![face(0, 0)], Change::Kept)]);
        let twice = history(1, vec![prov(vec![face(0, 0)], Change::Kept); 2]);
        // A Kept face from two faces of operand 1 that its operation kept from one face: one
        // origin again, still Kept.
        let outer = history(
            2,
            vec![
                prov(vec![face(1, 0), face(1, 1)], Change::Kept),
                prov(vec![face(0, 0)], Change::Kept),
            ],
        );
        let composed = same(&outer, &[&identity, &twice]).unwrap();
        assert_eq!(composed.faces[0], prov(vec![face(1, 0)], Change::Kept));
        // Not one history per operand: refused, the history left as it was.
        let mut short = outer.clone();
        assert!(short.substitute_all(&[&identity]).is_err());
        assert_eq!(short, outer);
        // No operands: the history as it is, its changes not worked out again.
        let alone = history(
            0,
            vec![prov(vec![FaceOrigin::Cap { end: true }; 2], Change::Kept)],
        );
        assert_eq!(same(&alone, &[]), Some(alone.clone()));
    }
}

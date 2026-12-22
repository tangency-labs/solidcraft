//! Tangent chains on record order: the edges a pick runs on into tangentially, and the faces
//! joined to picked faces across smooth edges. The walks are here; every measure they stop
//! on is the kernel's: whether an edge's faces meet tangentially all along it
//! ([`solidcore::query::tangent_edge`]), how far one edge turns from running straight on into
//! another at a vertex and whether an edge is convex there ([`solidcore::query::edge_turn`]).
//!
//! The caller's `angle` (radians) is the one tolerance: edges meeting at less than it continue
//! one another, and faces meeting at less than it all along an edge make it smooth. Nothing
//! here picks one (SolidCraft passes its shaded view's half a degree).
//!
//! - [`crate::blend::tangent_chain`] (its walk is here): the picked edges, then every edge
//!   that continues one of them
//!   within `angle` at a shared vertex, and so on. An edge does not join when it is not
//!   between two faces (a one-face edge), when it is smooth (its faces meet tangentially all
//!   along it, a seam among them), or when it turns over (convex where the edge it continues
//!   is concave, or the reverse).
//!
//!   The kernel's own blend walk (`blend::blend_refusal::tangent_chain`, `continuing_edges`) is
//!   a different job and stays beside it: which edges a blend of an edge runs on into at the
//!   blend corner, from the edge's blend edge use, as fillet construction asks it.
//! - [`tangent_face_chain_ordered`]: the picked faces, then every face across a smooth edge
//!   from one of them, and so on.
//! - [`curve_chain_ordered`]: the picked edges, then every edge that continues one of them
//!   within `angle` at a shared vertex, as curves alone: a path, a rail or a boundary to run
//!   along, not a corner to blend. The faces play no part (a one-face edge or a smooth edge
//!   joins like any other); the walk stops at a vertex where more than one edge continues
//!   (a branch: which way the path goes is not the walk's to choose).
//!
//! An edge whose smoothness the kernel leaves undecided (a blend's net within its margin of
//! the angle, [`solidcore::query::tangent_edge::Tangency::Undecided`]) joins nothing and is
//! named in the answer.

use std::collections::{BTreeMap, BTreeSet};

use solidcore::query::edge_turn::{closing_turn, convex_at, crease_closings, turn_at};
use solidcore::query::tangent_edge::{tangent_all_along, Tangency};
use solidcore::topology::edgeuse::{p1 as eu1, p3 as eu3};
use solidcore::topology::VertexId;
use solidcore::topology::{edge, face, vertex};
use solidcore::{Brep, EdgeId, FaceId, Kernel, SolidError};

use crate::session::with_body;
use crate::{Body, Error, Order, Result};

/// What [`crate::blend::tangent_chain`] and [`tangent_face_chain_ordered`] answer, in record
/// indices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chain {
    /// The picks (each once, in order), then what joined them, in the order it joined.
    pub members: Vec<usize>,
    /// Edges the walk met whose smoothness the kernel left undecided: they joined nothing.
    /// A face walk asks only the edges that could join a face (one across them not yet a
    /// member), so an edge between two members is not listed.
    pub undecided: Vec<usize>,
}

/// The tolerances of a tangent chain walk ([`crate::blend::tangent_chain_with`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChainAngles {
    /// Edges meeting at less than this (radians) at a shared vertex continue one another.
    pub join: f64,
    /// Faces meeting at less than this (radians) all along an edge make it smooth, with
    /// nothing to round; it also decides each edge's convexity at the vertex. SolidCraft
    /// passes its shaded view's half a degree, so an edge the view draws can be rounded.
    pub smooth: f64,
    /// Whether the chain stops at a vertex where the crease of two curved faces closes
    /// ([`solidcore::query::edge_turn::crease_closings`]): two tubes mitred meet along an
    /// ellipse whose crease closes where they are tangent, and the edges on either side of
    /// that point are blended apart (a round narrows to nothing there, and no blend corner
    /// joins two such rounds).
    pub stop_where_creases_close: bool,
}

impl ChainAngles {
    /// One angle for joining and for smoothness, no stop at closing creases: the walk of
    /// [`crate::blend::tangent_chain`].
    #[must_use]
    pub const fn one(angle: f64) -> Self {
        Self {
            join: angle,
            smooth: angle,
            stop_where_creases_close: false,
        }
    }
}

/// A kernel edge's smoothness, decided once.
struct Smooth {
    known: BTreeMap<EdgeId, Option<Tangency>>,
}

impl Smooth {
    fn of(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        e: EdgeId,
        angle: f64,
    ) -> solidcore::Result<Option<Tangency>> {
        if let Some(t) = self.known.get(&e) {
            return Ok(*t);
        }
        #[cfg(test)]
        tests::DECIDED.with(|n| n.set(n.get() + 1));
        give_trims(k, b, e)?;
        let t = tangent_all_along(k, b, e, angle)?;
        self.known.insert(e, t);
        Ok(t)
    }
}

/// Gives each of edge `e`'s face uses that has no UV trim curve (pcurve) the one the kernel
/// builds from the exact edge and surface (`GetOrCreateUVTrimCurve`), as the smoothness and
/// convexity measures read them: a body a boolean left without trims (it builds them
/// lazily) is walked as one with them. The walks run on a copy, so the caller's body is
/// unchanged.
///
/// # Errors
/// The kernel's, including its status when it cannot build a trim.
fn give_trims(k: &Kernel, b: &mut Brep, e: EdgeId) -> solidcore::Result<()> {
    for eu in edge::edgeuses(b, e, None, None)? {
        if eu1::face(b, eu)?.is_some() && eu1::uv_trim_curve(b, eu)?.0.is_none() {
            eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
        }
    }
    Ok(())
}

/// Whether edges `e` and `f` lie between the same two faces.
fn same_faces(b: &Brep, e: EdgeId, f: EdgeId) -> solidcore::Result<bool> {
    let (mut fe, mut ff) = (edge::faces(b, e, None)?, edge::faces(b, f, None)?);
    fe.sort_unstable();
    fe.dedup();
    ff.sort_unstable();
    ff.dedup();
    Ok(fe.len() == 2 && fe == ff)
}

/// Whether edge `e` lies between two faces, neither of them a plane: where a crease can close
/// (two planes meet at one angle all along their line, and a plane with a curved face does not
/// come to touch it at a point of their edge).
fn between_curved(b: &Brep, e: EdgeId) -> solidcore::Result<bool> {
    let mut faces = edge::faces(b, e, None)?;
    faces.sort_unstable();
    faces.dedup();
    let [a, c] = *faces.as_slice() else {
        return Ok(false);
    };
    let curved = |f: FaceId| -> solidcore::Result<bool> {
        Ok(face::p2::surface(b, f)?.is_some_and(|s| {
            !matches!(s.kind(), solidcore::surface::surface::SurfaceKind::Plane(_))
        }))
    };
    Ok(curved(a)? && curved(c)?)
}

/// An angle a chain takes: finite, strictly between 0 and a right angle.
fn angle_ok(angle: f64) -> bool {
    angle > 0.0 && angle < std::f64::consts::FRAC_PI_2
}

fn index_of<T: PartialEq + Copy>(list: &[T], x: T) -> Option<usize> {
    list.iter().position(|&y| y == x)
}

/// The edge walk of [`crate::blend::tangent_chain`] on `b`, `list` its edges in record order.
pub(crate) fn edge_walk(
    k: &Kernel,
    b: &mut Brep,
    list: &[EdgeId],
    edges: &[usize],
    passed_over: &[usize],
    angles: ChainAngles,
) -> solidcore::Result<Result<Chain>> {
    if edges.is_empty() || !angle_ok(angles.join) || !angle_ok(angles.smooth) {
        return Ok(Err(Error::Argument));
    }
    let mut chain: Vec<EdgeId> = Vec::new();
    for &i in edges {
        match list.get(i) {
            Some(&e) if b.edge_list().contains(&e) => {
                if !chain.contains(&e) {
                    chain.push(e);
                }
            }
            _ => return Ok(Err(Error::Argument)),
        }
    }
    let mut skip: BTreeSet<EdgeId> = BTreeSet::new();
    for &i in passed_over {
        match list.get(i) {
            Some(&e) if b.edge_list().contains(&e) => {
                skip.insert(e);
            }
            _ => return Ok(Err(Error::Argument)),
        }
    }
    // each edge's record index, for the candidates' order
    let index: BTreeMap<EdgeId, usize> = list.iter().enumerate().map(|(i, &e)| (e, i)).collect();
    let mut smooth = Smooth {
        known: BTreeMap::new(),
    };
    let mut undecided: Vec<EdgeId> = Vec::new();
    // the vertices where a crease closes, found the first time a walk asks
    let mut closings: Option<Vec<VertexId>> = None;
    let mut next = 0;
    while let Some(&e) = chain.get(next) {
        next += 1;
        let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
        for v in ends.into_iter().flatten() {
            // the edges at the vertex, in record order
            let mut at: Vec<EdgeId> = vertex::edges(b, v, None)?;
            at.sort_by_key(|f| index.get(f).copied().unwrap_or(usize::MAX));
            at.dedup();
            for f in at {
                if chain.contains(&f) || skip.contains(&f) {
                    continue;
                }
                // the cheap questions first: does it continue this edge, and on the same
                // side; only then is its smoothness certified
                if !turn_at(k, b, e, f, v)?.is_some_and(|turn| turn < angles.join) {
                    continue;
                }
                // the same two faces past a point where they touch: the crease closes there
                if angles.stop_where_creases_close && same_faces(b, e, f)? && between_curved(b, e)?
                {
                    if closings.is_none() {
                        closings = Some(crease_closings(k, b, angles.smooth)?);
                    }
                    if closings.as_ref().is_some_and(|c| c.contains(&v)) {
                        continue;
                    }
                }
                give_trims(k, b, e)?;
                give_trims(k, b, f)?;
                let turns_over = matches!(
                    (convex_at(k, b, e, v, angles.smooth)?, convex_at(k, b, f, v, angles.smooth)?),
                    (Some(a), Some(c)) if a != c
                );
                if turns_over {
                    continue;
                }
                match smooth.of(k, b, f, angles.smooth)? {
                    Some(Tangency::NotTangent) => chain.push(f),
                    Some(Tangency::Undecided { .. }) => {
                        if !undecided.contains(&f) {
                            undecided.push(f);
                        }
                    }
                    None | Some(Tangency::Tangent) => {}
                }
            }
        }
    }
    let indices =
        |of: &[EdgeId]| -> Option<Vec<usize>> { of.iter().map(|&e| index_of(list, e)).collect() };
    Ok(match (indices(&chain), indices(&undecided)) {
        (Some(members), Some(undecided)) => Ok(Chain { members, undecided }),
        _ => Err(Error::Exception),
    })
}

/// Which of the edges `edges` (indices into `list`, the body's edges in record order) a blend of
/// them all reaches only by turning over: each concave one that a convex one of them meets
/// tangentially at a shared vertex, folding back on it (the one turns more than `folded`, which the
/// caller sets to pi less `angle`, from running straight on into the other: the two leave the
/// vertex in one direction, so the face between them narrows to a point there), convex on one side
/// of the vertex and concave on the other, as the kernel's
/// [`solidcore::query::edge_turn::convex_at`] decides at that vertex with `angle` as its smooth
/// angle; then each concave one of them that runs on from one of those within `angle` at a vertex,
/// concave there too, and so on. A slot's convex top rim and the concave foot of a post standing on
/// the slot's rounded end, coaxial with it, meet so where the rim reaches the post: the top face
/// between them ends in a point. One flag per edge of `edges`; `None` for an index past `list` or
/// an edge the body does not have. The edges' faces are given the UV trims they lack
/// ([`give_trims`]), so the caller runs this on a copy.
///
/// # Errors
/// The kernel's, from the measures and the trims it builds.
pub(crate) fn turned_over(
    k: &Kernel,
    b: &mut Brep,
    list: &[EdgeId],
    edges: &[usize],
    angle: f64,
    folded: f64,
) -> solidcore::Result<Option<Vec<bool>>> {
    let mut picked: Vec<EdgeId> = Vec::with_capacity(edges.len());
    for &i in edges {
        match list.get(i) {
            Some(&e) if b.edge_list().contains(&e) => picked.push(e),
            _ => return Ok(None),
        }
    }
    // each picked edge's two ends (one for a closed edge, none for a ring)
    let mut ends: Vec<Vec<VertexId>> = Vec::with_capacity(picked.len());
    for &e in &picked {
        let mut at: Vec<VertexId> = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]
            .into_iter()
            .flatten()
            .collect();
        at.dedup();
        ends.push(at);
    }
    // whether `f` meets `e` at `v` as `pair` asks: folding back on it (turning more than
    // `folded`), `e` convex there and `f` concave, when `pair` is true;
    // running on from it (within the angle), both concave there, when it is false
    let meets = |b: &mut Brep, e: EdgeId, f: EdgeId, v: VertexId, pair: bool| {
        let tangent =
            turn_at(k, b, e, f, v)?.is_some_and(|t| if pair { t > folded } else { t < angle });
        if e == f || !tangent {
            return Ok::<_, SolidError>(false);
        }
        give_trims(k, b, e)?;
        give_trims(k, b, f)?;
        Ok(convex_at(k, b, e, v, angle)? == Some(pair)
            && convex_at(k, b, f, v, angle)? == Some(false))
    };
    let mut second = vec![false; picked.len()];
    for (a, (&e, at)) in picked.iter().zip(&ends).enumerate() {
        for &v in at {
            for (c, (&f, other)) in picked.iter().zip(&ends).enumerate() {
                if c != a && other.contains(&v) && meets(b, e, f, v, true)? {
                    if let Some(s) = second.get_mut(c) {
                        *s = true;
                    }
                }
            }
        }
    }
    // the concave chains they start, along the picked edges
    let mut grown = true;
    while grown {
        grown = false;
        for (a, (&e, at)) in picked.iter().zip(&ends).enumerate() {
            if !second.get(a).copied().unwrap_or(false) {
                continue;
            }
            for &v in at {
                for (c, (&f, other)) in picked.iter().zip(&ends).enumerate() {
                    if second.get(c).copied().unwrap_or(true) || !other.contains(&v) {
                        continue;
                    }
                    if meets(b, e, f, v, false)? {
                        if let Some(s) = second.get_mut(c) {
                            *s = true;
                            grown = true;
                        }
                    }
                }
            }
        }
    }
    Ok(Some(second))
}

/// The edges of `body` at record indices `edges` (through `order`), each once in order, then
/// every edge that continues one of them within `angle` radians at a shared vertex, and so on
/// (module documentation): the curve chain a path, rail or boundary pick stands for. At a
/// vertex where more than one other edge continues the edge arriving there the chain does not
/// go on (a branch). A closed edge (a whole circle) continues nothing. Every measure is the
/// kernel's ([`solidcore::query::edge_turn::turn_at`]). [`Chain::undecided`] stays empty.
///
/// # Errors
/// [`Error::Argument`] for no edges, an angle as for [`crate::blend::tangent_chain`], or an
/// index past the order or naming an edge the body does not have; the kernel's refusals (an
/// edge's curve that cannot be evaluated).
pub fn curve_chain_ordered(
    body: &Body,
    order: &Order,
    edges: &[usize],
    angle: f64,
) -> Result<Chain> {
    if edges.is_empty() || !angle_ok(angle) {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("curve_chain_ordered", &copy, |k, b| {
        let list = mapped.edges.clone();
        let mut chain: Vec<EdgeId> = Vec::new();
        for &i in edges {
            match list.get(i) {
                Some(&e) if b.edge_list().contains(&e) => {
                    if !chain.contains(&e) {
                        chain.push(e);
                    }
                }
                _ => return Ok(Err(Error::Argument)),
            }
        }
        let index: BTreeMap<EdgeId, usize> =
            list.iter().enumerate().map(|(i, &e)| (e, i)).collect();
        let mut next = 0;
        while let Some(&e) = chain.get(next) {
            next += 1;
            let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
            if ends[0].is_some() && ends[0] == ends[1] {
                continue; // a closed edge: no end to run on from
            }
            for v in ends.into_iter().flatten() {
                // the edges at the vertex, in record order
                let mut at: Vec<EdgeId> = vertex::edges(b, v, None)?;
                at.sort_by_key(|f| index.get(f).copied().unwrap_or(usize::MAX));
                at.dedup();
                let mut onward: Vec<EdgeId> = Vec::new();
                for f in at {
                    if f != e && turn_at(k, b, e, f, v)?.is_some_and(|turn| turn < angle) {
                        onward.push(f);
                    }
                }
                if let [f] = onward[..] {
                    if !chain.contains(&f) {
                        chain.push(f);
                    }
                }
            }
        }
        let members: Option<Vec<usize>> = chain.iter().map(|&e| index_of(&list, e)).collect();
        Ok(match members {
            Some(members) => Ok(Chain {
                members,
                undecided: Vec::new(),
            }),
            None => Err(Error::Exception),
        })
    })?
}

/// How far (radians, 0 to pi) the line that `body`'s edges at record indices `edges` (through
/// `order`) draw together turns at its sharpest vertex: at each vertex two or more of them share,
/// how far each turns into the one of the others that continues it best
/// ([`solidcore::query::edge_turn::turn_at`]), and for a closed edge how far it turns where it
/// closes ([`solidcore::query::edge_turn::closing_turn`]). 0 where every one runs on smoothly; pi
/// where an edge has no direction at a vertex. An end no other of the edges shares turns nothing.
///
/// # Errors
/// [`Error::Argument`] for no edges or an index past the order or naming an edge the body does
/// not have; the kernel's refusals (an edge's curve that cannot be evaluated).
pub fn edges_turn_ordered(body: &Body, order: &Order, edges: &[usize]) -> Result<f64> {
    if edges.is_empty() {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("edges_turn_ordered", &copy, |k, b| {
        let mut line: Vec<(EdgeId, [Option<VertexId>; 2])> = Vec::new();
        for &i in edges {
            match mapped.edges.get(i) {
                Some(&e) if b.edge_list().contains(&e) => {
                    if !line.iter().any(|(have, _)| *have == e) {
                        line.push((e, [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]));
                    }
                }
                _ => return Ok(Err(Error::Argument)),
            }
        }
        let unknown = std::f64::consts::PI;
        let mut sharpest = 0.0_f64;
        for &(e, ends) in &line {
            if ends[0].is_some() && ends[0] == ends[1] {
                sharpest = sharpest.max(closing_turn(k, b, e)?.unwrap_or(unknown));
                continue;
            }
            for v in ends.into_iter().flatten() {
                let mut straightest: Option<f64> = None;
                for &(f, others) in &line {
                    if f != e && others.contains(&Some(v)) {
                        let turn = turn_at(k, b, e, f, v)?.unwrap_or(unknown);
                        straightest = Some(straightest.map_or(turn, |s| s.min(turn)));
                    }
                }
                sharpest = sharpest.max(straightest.unwrap_or(0.0));
            }
        }
        Ok(Ok(sharpest))
    })?
}

/// Whether each of `body`'s edges at record indices `edges` (through `order`) is smooth: its
/// faces meet within `angle` all along it, the kernel's exact test
/// ([`solidcore::query::tangent_edge::tangent_all_along`]) as the tangent chains read it.
/// `Some(false)` for an edge not between two face uses, `None` for one the kernel leaves
/// undecided.
///
/// # Errors
/// [`Error::Argument`] for an angle as for [`crate::blend::tangent_chain`] or an index past the
/// order; the kernel's refusals as for [`crate::blend::tangent_chain`].
pub fn edges_smooth_ordered(
    body: &Body,
    order: &Order,
    edges: &[usize],
    angle: f64,
) -> Result<Vec<Option<bool>>> {
    if !angle_ok(angle) {
        return Err(Error::Argument);
    }
    if edges.is_empty() {
        return Ok(Vec::new());
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("edges_smooth_ordered", &copy, |k, b| {
        let mut smooth = Smooth {
            known: BTreeMap::new(),
        };
        let mut out = Vec::with_capacity(edges.len());
        for &i in edges {
            let Some(&e) = mapped.edges.get(i) else {
                return Ok(Err(Error::Argument));
            };
            out.push(match smooth.of(k, b, e, angle)? {
                Some(Tangency::Tangent) => Some(true),
                Some(Tangency::NotTangent) | None => Some(false),
                Some(Tangency::Undecided { .. }) => None,
            });
        }
        Ok(Ok(out))
    })?
}

/// Whether each of `body`'s edges at record indices `edges` (through `order`) is one a blend
/// refuses as smooth, nothing to round ([`crate::Unblendable::Smooth`]): the blend's own test
/// ([`solidcore::topology::edge::blend_edgeuse_or_why`], the faces within half a degree of
/// tangent at its stations along the edge), so the answer is the one a blend of the edge
/// gives. It answers where [`edges_smooth_ordered`], which proves its answer, leaves an edge
/// undecided (a round's definition the proof cannot enclose); it proves nothing itself.
///
/// # Errors
/// [`Error::Argument`] for an index past the order; the kernel's refusals as for
/// [`crate::blend::tangent_chain`].
pub fn blend_finds_smooth_ordered(
    body: &Body,
    order: &Order,
    edges: &[usize],
) -> Result<Vec<bool>> {
    if edges.is_empty() {
        return Ok(Vec::new());
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("blend_finds_smooth_ordered", &copy, |k, b| {
        let mut out = Vec::with_capacity(edges.len());
        for &i in edges {
            let Some(&e) = mapped.edges.get(i) else {
                return Ok(Err(Error::Argument));
            };
            let why = edge::blend_edgeuse_or_why(k, b, e)?;
            out.push(why == Err(edge::NotBlendable::Smooth));
        }
        Ok(Ok(out))
    })?
}

/// The faces of `body` at record indices `faces` (through `order`), then every face across a
/// smooth edge from one of them, and so on (module documentation), at the caller's `angle`.
///
/// # Errors
/// [`Error::Argument`] for no faces, an angle as for [`crate::blend::tangent_chain`], or an
/// index past the order or naming a face the body does not have; the kernel's refusals as for
/// [`crate::blend::tangent_chain`].
pub fn tangent_face_chain_ordered(
    body: &Body,
    order: &Order,
    faces: &[usize],
    angle: f64,
) -> Result<Chain> {
    if faces.is_empty() || !angle_ok(angle) {
        return Err(Error::Argument);
    }
    let (copy, mapped) = body.copy_with_order(order)?;
    with_body("tangent_face_chain_ordered", &copy, |k, b| {
        let face_list = mapped.faces.clone();
        let edge_list = mapped.edges.clone();
        let mut chain: Vec<FaceId> = Vec::new();
        for &i in faces {
            match face_list.get(i) {
                Some(&f) if b.face_list().contains(&f) => {
                    if !chain.contains(&f) {
                        chain.push(f);
                    }
                }
                _ => return Ok(Err(Error::Argument)),
            }
        }
        let index: BTreeMap<EdgeId, usize> =
            edge_list.iter().enumerate().map(|(i, &e)| (e, i)).collect();
        let mut smooth = Smooth {
            known: BTreeMap::new(),
        };
        let mut undecided: Vec<EdgeId> = Vec::new();
        let mut next = 0;
        while let Some(&f) = chain.get(next) {
            next += 1;
            // the face's edges, in record order
            let mut around = face::p4::edges(b, f, None, false, None)?;
            around.sort_by_key(|e| index.get(e).copied().unwrap_or(usize::MAX));
            around.dedup();
            for e in around {
                let across = solidcore::query::edge::edge_faces(b, e)?;
                if across.iter().all(|g| chain.contains(g)) {
                    // every face across it has joined already (a one-face edge's only face
                    // too): smooth or not it adds none, and deciding it is the walk's cost
                    continue;
                }
                match smooth.of(k, b, e, angle)? {
                    Some(Tangency::Tangent) => {}
                    Some(Tangency::Undecided { .. }) => {
                        if !undecided.contains(&e) {
                            undecided.push(e);
                        }
                        continue;
                    }
                    None | Some(Tangency::NotTangent) => continue,
                }
                for g in across {
                    if !chain.contains(&g) {
                        chain.push(g);
                    }
                }
            }
        }
        let members: Option<Vec<usize>> = chain.iter().map(|&f| index_of(&face_list, f)).collect();
        let undecided: Option<Vec<usize>> =
            undecided.iter().map(|&e| index_of(&edge_list, e)).collect();
        Ok(match (members, undecided) {
            (Some(members), Some(undecided)) => Ok(Chain { members, undecided }),
            _ => Err(Error::Exception),
        })
    })?
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers
mod tests {
    use std::cell::Cell;

    use super::tangent_face_chain_ordered;
    use crate::sweep::{extrude, Curve, DraftCorner};

    thread_local! {
        /// Edges [`super::Smooth::of`] decided on this thread (not those it already knew).
        pub(super) static DECIDED: Cell<usize> = const { Cell::new(0) };
    }

    /// A stadium's four walls as a sheet (extruded without caps): two flats and two half
    /// cylinders, each meeting the next across a smooth vertical edge, and eight one-face
    /// edges top and bottom. A pick of one wall joins the other three, and three faces join
    /// across three edges: the fourth vertical edge lies between two walls that have both
    /// joined, and a one-face edge has no face across it, so deciding any of those nine
    /// changes nothing. The walk once decided all twelve.
    #[test]
    fn a_face_walk_decides_only_the_edges_that_can_join_a_face() {
        let half_turn = std::f64::consts::FRAC_PI_2;
        let profile = [
            Curve::Line {
                start: [0.0, 0.0, 0.0],
                end: [20.0, 0.0, 0.0],
            },
            Curve::Arc {
                center: [20.0, 5.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: 5.0,
                start: -half_turn,
                end: half_turn,
            },
            Curve::Line {
                start: [20.0, 10.0, 0.0],
                end: [0.0, 10.0, 0.0],
            },
            Curve::Arc {
                center: [0.0, 5.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: 5.0,
                start: half_turn,
                end: 3.0 * half_turn,
            },
        ];
        let sheet = extrude(
            &profile,
            [0.0, 0.0, 1.0],
            4.0,
            0.0,
            DraftCorner::default(),
            false,
        )
        .unwrap();
        let (record, order) = sheet.to_record().unwrap();
        assert_eq!(record.faces.len(), 4);
        // SolidCraft's smooth-edge angle: half a degree
        let angle = 0.008_726_646_259_971_648;
        DECIDED.with(|n| n.set(0));
        let chain = tangent_face_chain_ordered(&sheet, &order, &[0], angle).unwrap();
        let decided = DECIDED.with(Cell::get);
        let mut members = chain.members.clone();
        members.sort_unstable();
        assert_eq!(members, vec![0, 1, 2, 3], "{chain:?}");
        assert!(chain.undecided.is_empty(), "{chain:?}");
        assert_eq!(decided, 3, "{chain:?}");
    }
}

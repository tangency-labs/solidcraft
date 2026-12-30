//! Finding a face or edge again by the name a feature stored for it.
//!
//! The face with that name is the face (a face its feature made from several of its roles, a
//! side drawn in collinear pieces, has each as a name); else the one face answering to it as
//! exactly: the named piece told apart by the faces around it, which still bound it. Nothing
//! else is: when the named face was split into several pieces, when it was merged into another
//! face, when only a face of the same stem is left, when the name is on several bodies, or when
//! the name was saved before format 14 ([`LEGACY_MARK`]), the name finds nothing and the feature
//! that uses it fails, asking for the reference to be picked again
//! ([`crate::DocError::Reselect`]), or, for a sketch's projection, the sketch fails naming the
//! projections it lost ([`crate::DocError::LostProjections`]). An edge name has two more ways:
//! when no edge's faces answer to it, and one of its faces is gone from a feature still on the
//! body, the reference's point decides (see [`renamed_edge`]); so it does when a face of it is
//! named after neighbours it no longer has, or answers to several faces, and the point lies on
//! one edge between them (see [`resuffixed_edge`]). An extrude's From or To face stands only for
//! where it lies, so a split one is the piece the reference's point lies on (see
//! [`locate_level_face_on_body`], #22281). A face whose name was worked out from
//! geometry, found where the reference's point no longer lies, is reported: only geometry decided.
//! Saved numbered Project links also have a compatibility check for a whole face that
//! contains the saved pick and comes directly from its original construction feature.
//! This check is local to manual sketch projection. A thread alone also finds a round side
//! again that 0.30.1 saved as a numbered piece (`F2:side#2`) or under a later index
//! (`F4:bore:side:1`): see [`locate_thread_face_on_body`] (#16602).

use std::borrow::{Borrow, Cow};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use solidcraft_geom::Mesh;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::midsurface::OutwardPlane;
use solidcraft_values::{Plane, Vec3};

use crate::history_names::{Match, Names};
use crate::naming::{self, closest, face_names, strip_piece};
use crate::persistent_name::{Base, FaceName, Role, Suffix};
use crate::piece_names::strip_edge_number;
use crate::{FeatureKind, ModelBody, ModelState};

/// The mark on a name saved before format 14 (`?F2:top#2`). Those names were worked out from
/// geometry, and some of them name a face that exact history names differently (a tube's outer
/// wall was named after the nearest sketch curve to its centre, its inner circle): such a name
/// finds no face, and the feature using it asks for the face to be picked again, which stores
/// its exact name (a sketch names the projection it lost; repairing it stores the exact name).
pub const LEGACY_MARK: char = '?';

/// Whether a marked name finds nothing for good, or until its design next opens. How many marks a
/// name has says so: to every reader one or more mean that the name finds nothing, builds before
/// this one included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marked {
    /// Saved before format 14.
    Old,
    /// Builds numbered edges or face pieces differently, and nothing saved with the name says
    /// which it is ([`crate::former_names`]).
    Renumbered,
    /// So numbered, on a part of the design that could not be read as it was opened: looked for
    /// again each time the design opens. Which numberings it may have, by its place in
    /// [`crate::former_names`]'s list.
    Waiting(usize),
}

impl Marked {
    /// `name`, which has no mark, marked so.
    pub(crate) fn mark(self, name: &str) -> String {
        let marks = match self {
            Marked::Old => 1,
            Marked::Renumbered => 2,
            Marked::Waiting(set) => 3 + set,
        };
        let mut out: String = std::iter::repeat_n(LEGACY_MARK, marks).collect();
        out.push_str(name);
        out
    }

    /// How `name` is marked (`None`: an exact name).
    pub fn of(name: &str) -> Option<Marked> {
        Some(match name.len() - legacy_name(name)?.len() {
            1 => Marked::Old,
            2 => Marked::Renumbered,
            more => Marked::Waiting(more - 3),
        })
    }

    /// What is wrong with the `what` so marked, after its name.
    pub fn why(self, what: &str) -> String {
        match self {
            Marked::Old => "was named by a build before format 14".into(),
            Marked::Renumbered => {
                format!("was numbered differently by another build, and nothing saved with it says which {what} it is: pick it again")
            }
            Marked::Waiting(_) => {
                "was numbered by another build on a part that could not be read: it is looked for again when the saved design next opens".into()
            }
        }
    }
}

/// A name saved before format 14, or that finds nothing since ([`Marked`]), without its marks
/// (`None`: an exact name).
pub fn legacy_name(name: &str) -> Option<&str> {
    name.strip_prefix(LEGACY_MARK).map(|n| n.trim_start_matches(LEGACY_MARK))
}

/// `name` as it is told to the user: without its marks ([`Marked`]), which only the file keeps.
pub fn plain_name(name: &str) -> &str {
    name.trim_start_matches(LEGACY_MARK)
}

/// Where a stored edge name was found.
#[derive(Clone, Copy, Debug)]
pub struct EdgeHit {
    /// The edge: its index in the body's edge order (a mesh body's, its mesh's edges).
    pub edge: usize,
    /// A point on the edge: the reference's own point when it lies on it, else the edge's middle.
    pub point: Vec3,
    /// Whether the names of the faces it separates follow exact history (and the edge is not
    /// one of several between them, numbered by where they lie).
    pub verified: bool,
    /// Whether the reference's point still lies on the edge.
    pub on_point: bool,
}

/// A body's edge names and face names, worked out once for every edge name looked up on it.
pub(crate) struct BodyEdges {
    pub(crate) view: Arc<EdgeView>,
    edges: Arc<naming::EdgeNameIndex>,
    faces: Arc<Names>,
}

/// A body's edges as the edge lookups read them, by the body's edge order
/// ([`ModelBody::edge_view`]): each edge's polyline at the display chord and the faces it bounds
/// (sorted, each once), from the exact B-rep. They were the display mesh's edges, the same edges
/// in the same order, but making the mesh tessellated every face for them.
#[derive(Debug)]
pub(crate) struct EdgeView {
    pub(crate) edges: Vec<Vec<Vec3>>,
    pub(crate) edge_faces: Vec<Vec<u32>>,
}

/// The edges of a body a stored edge name matches, before a picked point decides between them.
pub(crate) enum EdgeMatch {
    /// The edge with that name, or the one edge between the faces it names.
    Edge(usize),
    /// Pieces of it: the faces it names meet along several edges now, or only a piece of one of
    /// them is left.
    Pieces(Vec<usize>),
}

impl BodyEdges {
    pub(crate) fn new(b: &ModelBody) -> BodyEdges {
        BodyEdges { view: b.edge_view(), edges: naming::edge_name_index(b), faces: naming::names(b) }
    }

    /// Edge `i`'s persistent name.
    pub(crate) fn name(&self, i: usize) -> Option<&str> {
        self.edges.names.get(i).map(String::as_str)
    }

    /// Whether edge `i`'s name follows exact history: the faces it separates do, and it isn't one
    /// of several edges between them, numbered by where they lie.
    pub(crate) fn verified(&self, i: usize) -> bool {
        self.view.edge_faces.get(i).is_some_and(|fs| fs.iter().all(|f| self.faces.verified(*f as usize)))
            && self.edges.names.get(i).is_some_and(|n| strip_edge_number(n).len() == n.len())
    }

    /// What the stored edge name `name` matches: the edge with that name; else the one edge
    /// between the faces it names (followed through splits and merges of those faces); else the
    /// pieces of it. `None` when nothing does.
    pub(crate) fn matching(&self, name: &str) -> Option<EdgeMatch> {
        if let Some(&i) = self.edges.by_name.get(name) {
            return Some(EdgeMatch::Edge(i));
        }
        // By the faces it separates: the best way any edge matches.
        let wanted = strip_edge_number(name);
        let read = WantedEdge::read(wanted);
        let mut best: Option<(Match, Vec<usize>)> = None;
        for (i, fs) in self.view.edge_faces.iter().enumerate() {
            let [fa, fb] = fs.as_slice() else { continue };
            let Some(level) = read.matches(&self.faces, *fa as usize, *fb as usize) else { continue };
            keep_best(&mut best, level, i);
        }
        let Some((level, cands)) = best else {
            // A numbered name needs the reference's point, which there is none of here.
            let unnumbered = wanted.len() == name.len();
            return unnumbered.then(|| edge_by_former_faces(&self.faces, &self.view.edge_faces, wanted)).flatten().map(EdgeMatch::Edge);
        };
        let one = match cands.as_slice() {
            [i] if level >= Match::Piece => Some(*i),
            _ => None,
        };
        Some(one.map_or(EdgeMatch::Pieces(cands), EdgeMatch::Edge))
    }
}

/// The point a pick of the edge `name` at `near` stands for on `b` ([`locate_edge`]), but never a
/// corner of that edge: a change can leave the old point where two edges meet, and there it picks
/// either (#38231), so the edge's middle stands for it.
pub(crate) fn locate_edge_off_corners(b: &ModelBody, name: &str, near: Vec3) -> Result<Vec3, String> {
    let hit = locate_edge(b, name, near)?;
    let reach = pick_reach(b);
    // Only a free edge: at a seam's end the point stands for the free edge it meets there.
    let free = b.body.topology().edge_uses(hit.edge).into_iter().flatten().count() == 1;
    let corner = hit.on_point
        && free
        && b.body
            .topology()
            .edge_vertices(hit.edge)
            .and_then(|[first, last]| Some((b.body.vertex_point(first as usize)?, b.body.vertex_point(last as usize)?)))
            .is_some_and(|(first, last)| {
                // A closed edge's ends are its seam, which no other edge of it meets.
                first.dist(last) > reach && (first.dist(near) < reach || last.dist(near) < reach)
            });
    if !corner {
        return Ok(hit.point);
    }
    LookupEdges::of(b).middle(hit.edge).ok_or_else(|| "edge".into())
}

/// The edge of a body a stored edge name finds: the edge with that name; else the one edge
/// between the faces it names exactly (see [`exactly`]). A numbered name (`~k`) was one of
/// several edges between its faces, told apart only by where they lay, so the one edge left
/// between them is it only where the reference's point still lies on it; where several are left
/// and none has its number, the one the point lies on (see [`retied_piece`]). A name whose faces no
/// edge's faces answer to at all, one of them gone from a feature that is still there, is the edge
/// of the other face the reference's point lies on, clear of its ends (see [`renamed_edge`]).
/// A name with a face named after neighbours it no longer has, or answering to several faces, is
/// the one edge between faces answering to it that the reference's point lies on (see
/// [`resuffixed_edge`]).
/// `Err` explains when there is none: no such edge, the named edge split into several, one of
/// several edges whose faces now bound one edge elsewhere, or a name saved before format 14.
/// It also reports an exact distance query that was stopped.
pub fn locate_edge(b: &ModelBody, name: &str, near: Vec3) -> Result<EdgeHit, String> {
    locate_edge_for(b, name, near, false)
}

/// [`locate_edge`] for a reference that uses the line a straight edge lies on, not which piece of
/// it: a hole's reference edge, a construction plane or axis, a pattern's reference. A piece
/// across a later cut lies on the same line, so it still does.
pub(crate) fn locate_line_edge(b: &ModelBody, name: &str, near: Vec3) -> Result<EdgeHit, String> {
    locate_edge_for(b, name, near, true)
}

fn locate_edge_for(b: &ModelBody, name: &str, near: Vec3, line_only: bool) -> Result<EdgeHit, String> {
    let today = with_own_cap_names(b, name, near);
    let name = today.as_deref().unwrap_or(name);
    let today = naming::names(b).with_same_meshes(name);
    let name = today.as_deref().unwrap_or(name);
    if let Some(marked) = Marked::of(name) {
        return Err(format!("edge `{}` {}", plain_name(name), marked.why("edge")));
    }
    let lookup = LookupEdges::of(b);
    let edges = naming::edge_name_index(b);
    let faces = naming::names(b);
    // Several edges between the same two faces are numbered by where they lie: not exact.
    // So are the numbers of the edge's faces, whatever the faces are named now.
    let by_numbers = split_top_level_bars(strip_edge_number(name)).into_iter().any(|part| naming::is_own_number(b, part));
    let verified = |i: usize| {
        !by_numbers
            && lookup.faces_of(i).is_some_and(|fs| fs.iter().all(|f| faces.verified(*f as usize)))
            && edges.names.get(i).is_some_and(|n| strip_edge_number(n).len() == n.len())
    };
    let on_edge = |i| lookup.near(i, near).map_err(|e| e.to_string());
    let exact = |i: usize, on| -> Result<EdgeHit, String> {
        let point = if on { Some(near) } else { lookup.middle(i) };
        point.map(|point| EdgeHit { edge: i, point, verified: verified(i), on_point: on }).ok_or_else(|| "edge".into())
    };
    let shared = SharedEdge::of(b, &lookup, &faces, name);
    if let Some(i) = edges.find_exact(name) {
        let hit = exact(i, on_edge(i)?)?;
        // The numbers of a sheet's free edges move when one of them is joined to other sheets.
        return match shared.as_ref().filter(|_| !hit.on_point).and_then(|s| s.at(b, &lookup, &faces, near)) {
            Some(j) => exact(j, on_edge(j)?),
            None => Ok(hit),
        };
    }
    if let Some(j) = shared.as_ref().and_then(|s| s.at(b, &lookup, &faces, near)) {
        return exact(j, on_edge(j)?);
    }
    // By the faces it separates: the best way any edge matches.
    let wanted = strip_edge_number(name);
    let read = WantedEdge::read(wanted);
    let (mut best, mut loose): (Option<(Match, Vec<usize>)>, bool) = (None, false);
    let mut answering = Vec::new();
    for (i, fs) in lookup.faces().iter().enumerate() {
        let [fa, fb] = fs.as_slice() else { continue };
        let Some(level) = read.matches(&faces, *fa as usize, *fb as usize) else { continue };
        if exactly(level) {
            keep_best(&mut best, level, i);
            answering.push(i);
        } else {
            loose = true;
        }
    }
    let at_pick = |i: usize| EdgeHit { edge: i, point: near, verified: false, on_point: true };
    let resuffixed = |(i, on_point): (usize, bool)| -> Result<EdgeHit, String> {
        if on_point {
            Ok(at_pick(i))
        } else {
            lookup.middle(i).map(|point| EdgeHit { edge: i, point, verified: verified(i), on_point: false }).ok_or_else(|| "edge".into())
        }
    };
    let numbered = wanted.len() != name.len();
    let Some((_, cands)) = best else {
        // An edge of a blend that was one face and is several now, or the other way round.
        if let Some(i) = blend_strip_edge(b, &lookup, &faces, wanted, near) {
            return Ok(at_pick(i));
        }
        // An edge of the halves of a wall that is one closed wall now.
        if let Some(i) = edge_of_halves(b, &lookup, &faces, wanted, near).map_err(|e| e.to_string())? {
            return Ok(at_pick(i));
        }
        // Its two faces meet on one edge only, with a third.
        if !numbered && let Some(j) = shared.as_ref().and_then(SharedEdge::only) {
            return exact(j, on_edge(j)?);
        }
        if let Some(hit) = recover_numbered_sphere_edge(b, &faces, wanted, near) {
            return hit;
        }
        // Its two faces' names of builds before still say which edge it was.
        if let Some(i) = edge_by_former_faces(&faces, lookup.faces(), wanted) {
            let on = on_edge(i)?;
            if on || !numbered {
                return exact(i, on);
            }
        }
        // A blend face named after its chain's first edge, whose name no face has (decision 33).
        if let Some(hit) = lost_chain_blend_edge(b, name, near) {
            return Ok(hit);
        }
        // A wall named after one copy of a stack, the edge being another copy's (APP-108).
        if let Some(i) = stacked_copy_edge(b, &faces, wanted, near) {
            return Ok(at_pick(i));
        }
        if let Some(hit) = reconverted_edge(b, &faces, wanted, near) {
            return Ok(hit);
        }
        if loose {
            return resuffixed_edge(b, lookup.faces(), &faces, wanted, near, !numbered, line_only)
                .map(resuffixed)
                .unwrap_or_else(|| Err(format!("edge `{name}` no longer exists")));
        }
        return renamed_edge(b, &faces, wanted, near)
            .map(at_pick)
            .map(Ok)
            .or_else(|| resuffixed_edge(b, lookup.faces(), &faces, wanted, near, false, line_only).map(resuffixed))
            .unwrap_or_else(|| Err(format!("edge `{name}` no longer exists")));
    };
    // The pieces of a converted sheet's rim, by the names builds up to 0.51.2 gave them: an edit can
    // hand one piece's name to another.
    let old_rim = crate::history_names::holds_old_rim(&faces, wanted);
    let picked = |among: &[usize]| (old_rim && near.is_finite()).then(|| exact_edge_through(b, near)).flatten().filter(|i| among.contains(i));
    // When the faces of several numbered edges bound one edge now, every one of their names
    // finds the faces of that edge: taking it for each would put them all on one edge (#13332).
    match cands.as_slice() {
        [i] => {
            let on = on_edge(*i)?;
            if !on && !numbered && old_rim && answering.len() > 1 {
                // The name says one piece and the point another: either can be the one meant.
                if picked(&answering).is_some_and(|piece| piece != *i) {
                    return Err(format!("edge `{name}` is another piece now than the one it was picked on"));
                }
                // On none of them, the name decides, and the hit says that it wants a look.
                return exact(*i, on).map(|hit| EdgeHit { verified: false, ..hit });
            }
            if numbered && !on {
                return Err(format!("edge `{name}` was one of several between its faces, and the one left is elsewhere"));
            }
            exact(*i, on)
        }
        _ => picked(&cands)
            .map(|i| Ok(at_pick(i)))
            .or_else(|| resuffixed_edge(b, lookup.faces(), &faces, wanted, near, false, line_only).map(resuffixed))
            .or_else(|| numbered.then(|| retied_piece(b, &faces, &edges.names, &cands, wanted, near)).flatten().map(|i| Ok(at_pick(i))))
            .unwrap_or_else(|| Err(format!("edge `{name}` is no longer one edge"))),
    }
}

/// The edge of a closed wall that was made in two halves (a swept circle's,
/// [`crate::lineage::Traced::with_half_walls`]) that the edge name `wanted` meant, where the saved
/// point lies on it (decision 128): for a name of both halves the wall's seam, for one of a half
/// alone (a sheet's free rim) the whole rim. The halves met on two edges: at the circle's start,
/// where the seam is, and opposite, where there is no edge now; a point there finds nothing. The point
/// is on an edge as [`LookupEdges::near`] says, which measures a seam too.
fn edge_of_halves(b: &ModelBody, lookup: &LookupEdges<'_>, faces: &Names, wanted: &str, near: Vec3) -> solidcraft_kernel::Result<Option<usize>> {
    if b.body.is_mesh() || !near.is_finite() {
        return Ok(None);
    }
    let wall_of = |x: &str| {
        let half = |i: &crate::history_names::FaceInfo| i.synonyms.iter().any(|s| s == x);
        (strip_piece(x) != x).then(|| faces.info.iter().position(half)).flatten()
    };
    let between = wanted.match_indices('|').find_map(|(k, _)| {
        let (x, y) = (wanted.get(..k)?, wanted.get(k + 1..)?);
        wall_of(x).filter(|w| x != y && wall_of(y) == Some(*w))
    });
    let bounds = match between {
        Some(wall) => vec![wall, wall],
        None => match wall_of(wanted) {
            Some(wall) => vec![wall],
            None => return Ok(None),
        },
    };
    let topology = b.body.topology();
    let mut on = None;
    for i in 0..topology.edge_count() {
        let uses: Vec<usize> = topology.edge_uses(i).into_iter().flatten().map(|u| u.face as usize).collect();
        if uses == bounds && lookup.near(i, near)? && on.replace(i).is_some() {
            return Ok(None);
        }
    }
    Ok(on)
}

/// Whether three or more faces meet on edge `edge` of body `b`: sheets joined on one edge.
pub(crate) fn several_sheets_meet(b: &ModelBody, edge: usize) -> bool {
    LookupEdges::of(b).faces_of(edge).is_some_and(|fs| fs.len() > 2)
}

/// A stored edge name read on a body with an edge where three sheets or more meet. solidcore kept
/// two edges lying on each other there, one between two of the sheets and one with the third
/// alone, and a design saved with a pick on either means the edge the sheets share now (scx
/// PF6623). The faces of such a body are numbered in another order too, and the numbers that tell
/// a sheet's free edges apart move when one of them is joined.
struct SharedEdge<'a> {
    names: Vec<&'a str>,
    /// The edges of three faces or more that have every face the name names.
    edges: Vec<usize>,
    /// The one face a name of one face names.
    alone: Option<u32>,
    /// The feature that numbered every face the name names (`F5:face:0`): a number says nothing
    /// of which face was meant once the order changes.
    numbered_by: Option<u64>,
}

impl<'a> SharedEdge<'a> {
    /// `None` on a body where no three sheets meet on one edge.
    fn of(b: &ModelBody, lookup: &LookupEdges<'_>, faces: &Names, name: &'a str) -> Option<Self> {
        if b.body.is_mesh() || !lookup.faces().iter().any(|fs| fs.len() > 2) {
            return None;
        }
        let names = split_top_level_bars(strip_edge_number(name));
        let answers = |f: u32, x: &str| crate::history_names::matches(faces, f as usize, x).is_some_and(exactly);
        let holds = |fs: &[u32]| match names.as_slice() {
            [x] => fs.iter().any(|f| answers(*f, x)),
            [x, y] => fs.iter().any(|f| answers(*f, x) && fs.iter().any(|g| g != f && answers(*g, y))),
            _ => false,
        };
        let edges: Vec<usize> = lookup.faces().iter().enumerate().filter(|(_, fs)| fs.len() > 2 && holds(fs)).map(|(i, _)| i).collect();
        let alone = match names.as_slice() {
            [x] => {
                let mut hits = (0..faces.faces.len()).filter_map(|f| u32::try_from(f).ok()).filter(|f| answers(*f, x));
                hits.next().filter(|_| hits.next().is_none())
            }
            _ => None,
        };
        let numbered_by = numbered_by(names.iter().copied());
        Some(SharedEdge { names, edges, alone, numbered_by })
    }

    /// The edge the picked point `near` lies on, clear of its ends, where the name can mean it: a
    /// shared edge with its faces, another free edge of its one face, or, for a name of faces
    /// told apart by number alone, a shared edge or an edge of as many faces that the same feature
    /// numbered.
    fn at(&self, b: &ModelBody, lookup: &LookupEdges<'_>, faces: &Names, near: Vec3) -> Option<usize> {
        let i = near.is_finite().then(|| exact_edge_through(b, near)).flatten()?;
        let fs = lookup.faces().get(i)?;
        let free = self.alone.is_some() && fs.as_slice() == self.alone.as_slice();
        let renumbered = || {
            self.numbered_by.is_some()
                && (fs.len() > 2 || fs.len() == self.names.len())
                && fs.iter().map(|f| faces.faces.get(*f as usize).map(String::as_str)).collect::<Option<Vec<_>>>().and_then(numbered_by)
                    == self.numbered_by
        };
        (self.edges.contains(&i) || free || renumbered()).then_some(i)
    }

    /// The one shared edge of a name of two faces, wherever it lies now.
    fn only(&self) -> Option<usize> {
        match self.edges.as_slice() {
            [i] if self.names.len() == 2 => Some(*i),
            _ => None,
        }
    }
}

/// What a saved point says of a face name told by its number alone (`F5:face:0`), see [`numbered_sheet`].
pub(crate) enum NumberedSheet {
    /// The one face the feature numbered that the point lies on, and the point on it.
    On(usize, Vec3),
    /// The point lies on several of them (an edge they share), or only on another feature's face.
    Unsure,
    /// The point lies on no face of the body, which changed since: it says nothing.
    OffTheBody,
}

/// The face a name told by its number alone means on a body where three sheets or more share an
/// edge. solidcore numbered the sheets of such a body in another order than scx (scx PF6623), so
/// the number may be another sheet's now and the saved point `p` decides. `None` for any other
/// name or body, or without a point: the number is read as it is.
pub(crate) fn numbered_sheet(b: &ModelBody, names: &Names, name: &str, p: Vec3) -> Option<NumberedSheet> {
    use crate::history_names::instance_suffix;
    let (core, copy) = instance_suffix(name);
    let maker = numbered_by([core])?;
    if !p.is_finite() || b.body.is_mesh() {
        return None;
    }
    let topology = b.body.topology();
    if !(0..topology.edge_count()).any(|e| topology.edge_faces(e).len() > 2) {
        return None;
    }
    let numbered = |face: &usize| {
        names.faces.get(*face).is_some_and(|own| {
            let (core, of) = instance_suffix(own);
            of == copy && numbered_by([core]) == Some(maker)
        })
    };
    // A point just off the edge the sheets share lies on one of them alone: exactly first.
    for tolerance in [saved_point_tolerance(b), (b.body.size() * 1e-3).max(1e-3)] {
        let held = crate::appearance::faces_within(b, p, tolerance);
        if held.is_empty() {
            continue;
        }
        let sheets: Vec<usize> = held.into_iter().filter(numbered).collect();
        let [face] = sheets.as_slice() else { return Some(NumberedSheet::Unsure) };
        return Some(b.body.point_lies_on_face(*face, p, tolerance).ok().flatten().map_or(NumberedSheet::Unsure, |at| NumberedSheet::On(*face, at)));
    }
    Some(NumberedSheet::OffTheBody)
}

/// Whether the saved point leaves open which numbered sheet of `b` was meant ([`numbered_sheet`]): the
/// lookups tried after [`locate_face`] found nothing do not take the number either.
fn sheet_unsure(b: &ModelBody, names: &Names, name: &str, p: Vec3) -> bool {
    matches!(numbered_sheet(b, names, name, p), Some(NumberedSheet::Unsure))
}

/// The Blend Surface face `name` may be of, and the copy it is on, without what tells its pieces apart: a
/// face named by its number (`F3:face:0`) or a side of several (`F3:strip:2of4`, which the last says).
fn blend_part(name: &str) -> Option<(u64, &str, bool)> {
    let (core, copy) = crate::history_names::instance_suffix(strip_piece(name));
    let strip = core.contains(naming::BLEND_STRIP);
    let maker = if strip || crate::history_names::named_by_index(core) { crate::persistent_name::made_by(core) } else { None };
    maker.map(|maker| (maker, copy, strip))
}

/// Whether face `own` of a body is one that the blend face saved as `name` may be now: of the same Blend
/// Surface and copy, which has several faces now or had when `name` was saved.
fn of_same_blend(own: &str, name: &str) -> bool {
    blend_part(own)
        .zip(blend_part(name))
        .is_some_and(|((maker, copy, strip), (was, on, was_strip))| (maker, copy) == (was, on) && (strip || was_strip))
}

/// The face a blend face saved as `name` is now, where the blend has another number of faces than it had:
/// the one the saved point `p` lies on, and the point on it. Builds before made one face of a blend round
/// corners (decision 227). `None` where the point lies on several of them, as at a corner, or on none:
/// then nothing says which was meant.
pub(crate) fn blend_strip_at(b: &ModelBody, names: &Names, name: &str, p: Vec3) -> Option<(usize, Vec3)> {
    if !p.is_finite() || b.body.is_mesh() {
        return None;
    }
    let sides: Vec<usize> = names.faces.iter().enumerate().filter(|(_, own)| of_same_blend(own, name)).map(|(face, _)| face).collect();
    if sides.is_empty() {
        return None;
    }
    // A point just off the edge two sides share lies on one of them alone: exactly first.
    for tolerance in [saved_point_tolerance(b), loose_point_tolerance(b)] {
        let mut on = Vec::new();
        for &face in &sides {
            // A distance that can't be measured leaves it open.
            on.extend(b.body.point_lies_on_face(face, p, tolerance).ok()?.map(|at| (face, at)));
        }
        match on.as_slice() {
            [] => {}
            [one] => return Some(*one),
            _ => return None,
        }
    }
    None
}

/// The edge of such a blend ([`blend_strip_at`]) that the edge name `wanted` (without its number) meant:
/// the one the saved point lies on, clear of its ends, between as many faces, each the one the name has or
/// a face of the same blend.
fn blend_strip_edge(b: &ModelBody, lookup: &LookupEdges<'_>, faces: &Names, wanted: &str, near: Vec3) -> Option<usize> {
    let parts = split_top_level_bars(wanted);
    if !near.is_finite() || !parts.iter().any(|part| faces.faces.iter().any(|own| of_same_blend(own, part))) {
        return None;
    }
    let edge = exact_edge_through(b, near)?;
    let is = |f: &u32, part: &str| {
        let f = *f as usize;
        crate::history_names::matches(faces, f, part).is_some_and(exactly) || faces.faces.get(f).is_some_and(|own| of_same_blend(own, part))
    };
    let same = match (lookup.faces().get(edge)?.as_slice(), parts.as_slice()) {
        ([f], [x]) => is(f, x),
        ([f, g], [x, y]) => (is(f, x) && is(g, y)) || (is(f, y) && is(g, x)),
        _ => false,
    };
    same.then_some(edge)
}

/// The one feature that made every face of `names`, each named by its number alone.
fn numbered_by<'n>(names: impl IntoIterator<Item = &'n str>) -> Option<u64> {
    let mut makers = names.into_iter().map(|n| crate::history_names::named_by_index(n).then(|| crate::persistent_name::made_by(n)).flatten());
    let first = makers.next()??;
    makers.all(|m| m == Some(first)).then_some(first)
}

/// The group a stored face name `lost` is one of: its base and its piece qualifiers (`#[…]`),
/// without the number that tells the group's members apart (a qualifier's tie, or a trailing
/// `#k`), as text (decision 33).
fn qualified_group(lost: &crate::persistent_name::FaceName) -> String {
    use crate::persistent_name::Suffix;
    let mut group = lost.clone();
    match group.suffixes.last_mut() {
        Some(Suffix::Numbered(_)) => {
            group.suffixes.pop();
        }
        Some(Suffix::Piece(q)) => q.tie = None,
        _ => {}
    }
    group.to_string()
}

/// Whether any face of `faces` is a member of `group` (a [`qualified_group`]): the group's face or
/// a piece of it told apart by the faces around it ([`Match::Piece`] or closer). A face that only
/// shares the root stem (the bare base) is not one.
fn group_has_members(faces: &Names, group: &str) -> bool {
    (0..faces.faces.len()).any(|f| crate::history_names::matches(faces, f, group).is_some_and(|m| m >= Match::Piece))
}

/// The edge a blend's stored edge name meant when one of its two faces is a blend face
/// `F{n}:blend(E)…` whose group (its base and piece qualifiers, without the number among them,
/// see [`qualified_group`]) has no member on body `b`, and the other is still one face exactly
/// (decision 33). solidcore named every face of a
/// chained chamfer or round after the chain's first edge (`F20:blend(<first>)#[…]#2`); scx's
/// faces are named after their own edges, so such a name finds nothing although the faces are
/// there. Only the faces feature n made are looked at: of the edges between the kept face and one
/// of them, the one nearest the reference's point `near` (exactly, `kernel::edge_distance`),
/// accepted only within half the band's width there, the distance from `near` to that face's
/// nearest other edge, which a blend's face spans (its distance or radius). Two candidates
/// equally near are not chosen between, and nothing is chosen while any face is still a member of
/// the group: that is a same-named sibling's lookup, which follows its number (#15226). `None` for a
/// mesh body, a point that is not finite, or a name that does not read as two faces.
fn lost_chain_blend_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    use crate::persistent_name::{Base, EdgeName, FaceName};
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let wanted = EdgeName::parse(strip_edge_number(name)).ok()?;
    let [fa, fb] = wanted.faces.as_slice() else { return None };
    let faces = naming::names(b);
    let parsed: Vec<Option<FaceName>> = faces.faces.iter().map(|n| FaceName::parse(n).ok()).collect();
    let mut sides = Vec::new();
    for (kept, lost) in [(fa, fb), (fb, fa)] {
        let Base::Blend { feature, .. } = &lost.base else { continue };
        if group_has_members(&faces, &qualified_group(lost)) {
            continue;
        }
        let kept = kept.to_string();
        let mut hits = (0..faces.faces.len()).filter(|f| crate::history_names::matches(&faces, *f, &kept).is_some_and(exactly));
        let (Some(face), None) = (hits.next(), hits.next()) else { continue };
        sides.push((face, *feature));
    }
    let [(face, feature)] = sides.as_slice() else { return None };
    let made = |f: usize| parsed.get(f).and_then(Option::as_ref).and_then(FaceName::made_by) == Some(*feature);
    // The faces each edge lies between, from the B-rep's own uses (exact topology, no mesh).
    let topology = b.body.topology();
    let edge_faces: Vec<Vec<usize>> = (0..b.body.edge_count())
        .map(|i| {
            let mut fs: Vec<usize> = topology.edge_uses(i).map(|uses| uses.map(|u| u.face as usize).collect()).unwrap_or_default();
            fs.sort_unstable();
            fs.dedup();
            fs
        })
        .collect();
    let distance = |i: usize| solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten();
    let mut candidates: Vec<(f64, usize, usize)> = Vec::new();
    for (i, fs) in edge_faces.iter().enumerate() {
        let [x, y] = fs.as_slice() else { continue };
        let band = match (*x, *y) {
            (x, y) if x == *face && made(y) => y,
            (x, y) if y == *face && made(x) => x,
            _ => continue,
        };
        if let Some(d) = distance(i) {
            candidates.push((d, i, band));
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let &(d, edge, band) = candidates.first()?;
    let reach = pick_reach(b);
    if candidates.get(1).is_some_and(|next| next.0 - d <= reach) {
        return None;
    }
    // The band's width at the pick: from `near` to the blend face's nearest edge but those it
    // shares with the kept face.
    let width = edge_faces
        .iter()
        .enumerate()
        .filter(|(_, fs)| fs.contains(&band) && !fs.contains(face))
        .filter_map(|(j, _)| distance(j))
        .fold(f64::INFINITY, f64::min);
    if !(width.is_finite() && d <= width / 2.0) {
        return None;
    }
    let point = solidcraft_kernel::edge_closest_point(&b.body, edge, near).ok().flatten().unwrap_or(near);
    Some(EdgeHit { edge, point, verified: false, on_point: d <= reach })
}

/// The one edge builds before named `wanted` (without its number), where a face it separates had
/// a name another face has now ([`crate::history_names::Names`] keeps it for edge names only):
/// the two names together still say which edge it was, when exactly one edge's faces had them.
/// Asked only where no edge's faces answer to the name today.
fn edge_by_former_faces(faces: &Names, edge_faces: &[Vec<u32>], wanted: &str) -> Option<usize> {
    if faces.info.iter().all(|i| i.edge_former.is_none()) {
        return None;
    }
    // A face's name as builds before gave it.
    let then = |f: u32| {
        let f = f as usize;
        let info = faces.info.get(f)?;
        info.edge_former.as_deref().or(info.former.as_deref()).or_else(|| faces.faces.get(f).map(String::as_str))
    };
    let lost = |f: u32| faces.info.get(f as usize).is_some_and(|i| i.edge_former.is_some());
    let mut hits = edge_faces.iter().enumerate().filter(|(_, fs)| {
        let [a, b] = fs.as_slice() else { return false };
        let (true, Some(x), Some(y)) = (lost(*a) || lost(*b), then(*a), then(*b)) else { return false };
        wanted.match_indices('|').any(|(k, _)| {
            let (Some(p), Some(q)) = (wanted.get(..k), wanted.get(k + 1..)) else { return false };
            (p, q) == (x, y) || (p, q) == (y, x)
        })
    });
    let (i, _) = hits.next()?;
    hits.next().is_none().then_some(i)
}

/// The piece a numbered edge name (`~k`) meant when its number finds no edge, but several edges
/// still lie between the faces it names exactly (`cands`): the one the reference's point lies
/// on, clear of its ends (see [`exact_edge_through`]), named `wanted` today but for its own number
/// (`names`, the body's edge names). Such pieces were told apart only by where they
/// lay, and how many there are depends on how a build splits the curve they share: a counterbore
/// rim that a build left in fifteen same-named pieces is left in fewer since #22623 merges what a
/// boolean cut apart, so a design saved before names a number past the last. The point was
/// picked on the piece the number was given to, and the piece through it now holds it, whole or
/// as part of a longer one. A point on no piece, at the end of one (where two meet), or on an
/// edge between other faces says nothing, and the name stays lost. So does a piece between
/// faces that only answer to the name's as numbered siblings (`top#2` for a saved `top#1`): the
/// edge's own number told it apart from that one, and the saved number is not its (#22418). A face
/// the name writes by a synonym (a standalone sphere's `F1:face:0`) is that face (#25687).
fn retied_piece(b: &ModelBody, faces: &Names, names: &[String], cands: &[usize], wanted: &str, near: Vec3) -> Option<usize> {
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    exact_edge_through(b, near).filter(|i| cands.contains(i) && names.get(*i).is_some_and(|n| same_faces_named(faces, strip_edge_number(n), wanted)))
}

/// Whether edge name `n` (without its number) is the name `wanted` stored, with each face of the
/// stored one written by its name or by a synonym of it: a standalone sphere's face is `F1:side`,
/// and a design saved before it had roles named it `F1:face:0` (#25687).
fn same_faces_named(faces: &Names, n: &str, wanted: &str) -> bool {
    if n == wanted {
        return true;
    }
    let mut now = split_top_level_bars(n);
    let mut then: Vec<&str> = split_top_level_bars(wanted).into_iter().map(|part| named_now(faces, part)).collect();
    now.sort_unstable();
    then.sort_unstable();
    now == then
}

/// The name of the one face that answers to `part` as a synonym; `part` itself when it is a
/// face's own name or no face, or several, answer to it.
fn named_now<'a>(faces: &'a Names, part: &'a str) -> &'a str {
    if faces.faces.iter().any(|f| f == part) {
        return part;
    }
    let mut owners = faces.faces.iter().zip(&faces.info).filter(|(_, info)| info.synonyms.iter().any(|s| s == part));
    match (owners.next(), owners.next()) {
        (Some((own, _)), None) => own,
        _ => part,
    }
}

/// The face of `b` called `name`, or answering to it as a synonym, as a side made from several
/// sketch lines answers to each (#35622): a pick saves the name of the line under it.
pub fn face_called(b: &ModelBody, name: &str) -> Option<usize> {
    let names = naming::names(b);
    let own = named_now(&names, name);
    names.faces.iter().position(|n| n == own)
}

/// Whether the edge of `b` with the own name `edge` is the one `saved` names, by its faces' names
/// or their synonyms (see [`face_called`]).
pub fn edge_called(b: &ModelBody, edge: &str, saved: &str) -> bool {
    same_faces_named(&naming::names(b), edge, saved)
}

/// Edge name `name` without the numbers that tell its faces apart from others of the same name:
/// those of tied pieces (`F2:side:l1|F2:top#1` is `F2:side:l1|F2:top`), and those of the edges its
/// faces were made from (`F5:top|F6:blend(F5:face:0~2)` is `F5:top|F6:blend(F5:face:0)`). The
/// edge's own number stays. `None` when none of its faces has one, or it does not read as an edge
/// name.
fn without_face_ties(name: &str) -> Option<crate::persistent_name::EdgeName> {
    let mut e = crate::persistent_name::EdgeName::parse(name).ok()?;
    untie_faces(&mut e, 0).then_some(e)
}

/// Whether the edge names, or face names, `a` and `b` differ in nothing but the numbers that tell
/// same-named edges and pieces apart, wherever in the name they are.
pub(crate) fn same_but_for_numbers(a: &str, b: &str) -> bool {
    let bare = |n: &str| {
        let mut e = crate::persistent_name::EdgeName::parse(n).ok()?;
        untie_faces(&mut e, 0);
        e.tie = None;
        Some(e)
    };
    bare(a).is_some_and(|a| bare(b) == Some(a))
}

/// Takes the numbers off the faces of `e`; whether there was one.
fn untie_faces(e: &mut crate::persistent_name::EdgeName, depth: usize) -> bool {
    use crate::persistent_name::{Base, FaceName, Qualifier, Rounds, Suffix};
    fn untie(f: &mut FaceName, depth: usize) -> bool {
        if depth > 32 {
            return false;
        }
        let mut tied = false;
        match &mut f.base {
            Base::Inner { offsets, .. } => tied |= untie(offsets, depth + 1),
            Base::Blend { rounds: Rounds::Edge(edge), .. } => {
                tied |= untie_faces(edge, depth + 1);
                tied |= edge.tie.take().is_some();
            }
            _ => {}
        }
        for suffix in &mut f.suffixes {
            let Suffix::Piece(q) = suffix else { continue };
            let mut around = q.around().to_vec();
            // each one is untied, so no `any`, which would stop at the first
            let mut changed = false;
            for a in &mut around {
                changed |= untie(a, depth + 1);
            }
            if changed {
                around.sort_by_cached_key(ToString::to_string);
                if let Some(now) = Qualifier::new(around, q.tie) {
                    *q = now;
                    tied = true;
                }
            }
        }
        match f.suffixes.last_mut() {
            Some(Suffix::Numbered(_)) => {
                f.suffixes.pop();
                tied = true;
            }
            Some(Suffix::Piece(q)) if q.tie.is_some() => {
                q.tie = None;
                tied = true;
            }
            _ => {}
        }
        tied
    }
    let mut tied = false;
    for f in &mut e.faces {
        tied |= untie(f, depth);
    }
    if tied {
        e.faces.sort_by_cached_key(ToString::to_string);
    }
    tied
}

/// The edge a blend's stored edge name `name` meant when it found edge `found` of body `b` (whose
/// mesh is `m`) and the blend's own pick `near` does not lie on it, or found no edge at all
/// (`found` is `None`): the edge `near` lies on (exactly, clear of its ends, see
/// [`edge_through`]), when its name differs from `name` only in the numbers of its faces. Pieces
/// that nothing else tells apart are numbered along where they lie, and builds have numbered them
/// differently: both caps of an extrude with a start offset are `top`, and since #21762 the one a
/// design saved by 0.47.0 called `top#1` is `top#2` (#22230). Where only one of the caps meets the
/// edge's other face, the name with the other cap's number finds no edge at all: a round 0.43.0
/// saved on a flange's `bottom#1|…~1` edge, the cap that is `bottom#2` now (#22418). The point was
/// picked on the edge the name was given to, so it says which one that is, but only on the body it
/// was picked on: a pick is not updated when an edit moves the body, and then it can lie on the
/// other cap's edge. The caller checks that the body has not moved: its box is the saved one, and
/// no earlier feature places bodies whole.
pub(crate) fn retied_edge(b: &ModelBody, m: &EdgeView, name: &str, found: Option<usize>, near: Vec3) -> Option<usize> {
    if b.body.is_mesh() || !near.is_finite() || found.is_some_and(|found| edge_near(b, &m.edges, found, near)) {
        return None;
    }
    let wanted = without_face_ties(name)?;
    let j = edge_through(b, m, near).filter(|j| Some(*j) != found)?;
    let names = naming::edge_name_index(b);
    let current = names.names.get(j)?;
    // Only when the saved name locates no edge (`found` is `None`): a blend whose
    // old name still finds an edge keeps that edge, so nothing that builds today moves.
    if found.is_none() && old_numbered_cap_edge(b, name, current, near) {
        return Some(j);
    }
    if let Some(current) = without_face_ties(current) {
        // Retied pieces are identified by the exact pick and their unchanged face
        // roles. Their positional numbers need not be verified history names.
        return (current == wanted).then_some(j);
    }
    // Recovering an obsolete piece as a whole wall additionally requires verified
    // faces: unlike retied pieces, the current name carries no piece numbers.
    let current = crate::persistent_name::EdgeName::parse(current).ok()?;
    let faces = naming::names(b);
    (current == wanted && m.edge_faces.get(j)?.iter().all(|f| faces.verified(*f as usize))).then_some(j)
}

/// Older offset cuts called both caps `top#k` and numbered their round wall too.
/// The ordinal cannot select a cap: only an exact, unique edge at the saved pick can.
/// Called only for a blend whose saved body has not moved and whose saved name
/// locates no edge, so a result that builds today never changes.
fn old_numbered_cap_edge(b: &ModelBody, saved: &str, now: &str, near: Vec3) -> bool {
    let Some(parts) = numbered_edge_whole_faces(saved) else { return false };
    let [a, z] = parts.as_slice() else { return false };
    let (side, cap) = if a.contains(":side:") { (*a, *z) } else { (*z, *a) };
    let Some(producer) = side.split_once(":side:").map(|(f, _)| f) else { return false };
    if cap != format!("{producer}:top") || !saved.contains(&format!("{cap}#")) || !saved.contains(&format!("{side}#")) {
        return false;
    }
    let faces = naming::names(b);
    let whole = |name: &str| {
        let mut hits = faces.faces.iter().enumerate().filter(|(_, n)| n.as_str() == name);
        matches!((hits.next(), hits.next()), (Some((i, _)), None) if faces.verified(i))
    };
    let bottom = format!("{producer}:bottom");
    if !whole(side) || !whole(cap) || !whole(&bottom) {
        return false;
    }
    let mut parts = split_top_level_bars(now);
    parts.sort_unstable();
    let matches = [cap, bottom.as_str()].iter().any(|end| {
        let mut wanted = vec![side, *end];
        wanted.sort_unstable();
        parts == wanted
    });
    let reach = pick_reach(b);
    matches
        && (0..b.body.topology().edge_count())
            .filter(|&i| solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach))
            .count()
            == 1
}

/// The edge a blend's stored edge name `name` meant when it names two faces of body `b` by their
/// numbers (`Block:face:1|Block:face:5`: a body past the naming depth limit, #20956) and found
/// edge `found`, which the blend's own pick `near` does not lie on, or found no edge at all
/// (`found` is `None`): the edge `near` lies on (exactly, clear of its ends, see
/// [`edge_through`]), when that edge's faces answer to their numbers too and it runs the way the
/// picked edge ran (`dir`, from the pick's reference; zero, for a curved edge, says nothing). The
/// numbers are only the faces' places in the kernel's order, and builds have ordered the same
/// body's faces otherwise (#26833): by the name one build saved for a block's top round, another
/// build finds a bottom edge, and the bottom round saved after it finds no edge at all. The point
/// was picked on the edge the name was given to, so, as for [`retied_edge`], it says which one
/// that is on the body it was picked on. The caller checks that the body has not moved.
pub(crate) fn renumbered_positional_edge(b: &ModelBody, m: &EdgeView, name: &str, found: Option<usize>, near: Vec3, dir: Vec3) -> Option<usize> {
    if b.body.is_mesh() || !near.is_finite() || !by_face_numbers(b, name) || found.is_some_and(|found| edge_near(b, &m.edges, found, near)) {
        return None;
    }
    let j = edge_through(b, m, near).filter(|j| Some(*j) != found)?;
    let faces = naming::names(b);
    let pair = b.body.topology().edge_face_pair(j)?;
    let answers = |f: u32| crate::history_names::matches(&faces, f as usize, &format!("{}:face:{f}", b.name)) == Some(Match::Exact);
    (pair.into_iter().all(answers) && runs_along(b, j, dir)).then_some(j)
}

/// Whether edge name `name` names two faces of body `b` by their numbers (`<body>:face:<k>`, see
/// [`positional_face`]), whatever the numbers are.
fn by_face_numbers(b: &ModelBody, name: &str) -> bool {
    let faces = split_top_level_bars(strip_edge_number(name));
    let numbered = |f: &&str| {
        f.strip_prefix(b.name.as_str()).and_then(|k| k.strip_prefix(":face:")).is_some_and(|k| !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit()))
    };
    faces.len() == 2 && faces.iter().all(numbered)
}

/// Whether edge `i` of body `b` is a straight line that runs along `dir`, either way (the kernel
/// answers with the edge's exact line). Any edge does when `dir` is zero.
fn runs_along(b: &ModelBody, i: usize, dir: Vec3) -> bool {
    dir.len() < 0.5
        || solidcraft_kernel::datum::edge_line(&b.body, i)
            .ok()
            .is_some_and(|(_, along)| solidcraft_kernel::directions_parallel(along, dir, solidcraft_kernel::PARALLEL_ANGLE))
}

/// The edge a blend's stored edge name `name` meant when it gives a face by its number among the
/// faces a feature made (`F11:face:40|F2:top`), no face has that number now, and the name finds no
/// edge at all. Builds up to 0.63.0 numbered the faces of some pattern copies
/// that history names now (`F11:blend(…)`, #38673). The number was the face's place in the order of
/// the build that saved it and says nothing about today's order, so only the pick `near` tells which
/// edge it was, and the rest of the reference has to agree: the pick lies on one edge alone, clear of
/// its ends (see [`edge_through`]); that edge's face on the numbered side is one the same feature
/// made or copied, and the other answers exactly to the other saved name; and the edge runs along
/// `dir`, or is curved when `dir` is zero, as a curved edge's is saved. As for
/// [`renumbered_positional_edge`], the caller checks that the body has not moved.
///
/// This can still be another copy's edge: a pattern respaced in the same box can put one exactly at
/// the pick, and the reference holds nothing that tells the copies apart when its other face is
/// shared by them all (`F2:top`). So the caller says the edge was found so
/// ([`edge_found_by_geometry`]).
pub(crate) fn renumbered_feature_edge(b: &ModelBody, m: &EdgeView, name: &str, near: Vec3, dir: Vec3) -> Option<usize> {
    use crate::persistent_name::{FaceName, FeatureId};
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let parts = split_top_level_bars(strip_edge_number(name));
    let [x, y] = parts.as_slice() else { return None };
    let numbered: Vec<&str> = [*x, *y].into_iter().filter(|part| numbered_face_feature(part).is_some()).collect();
    if numbered.is_empty() || x == y {
        return None;
    }
    let faces = naming::names(b);
    let answers = |f: usize, saved: &str| crate::history_names::matches(&faces, f, saved).is_some_and(exactly);
    // A number a face still has names that face.
    if (0..faces.faces.len()).any(|f| numbered.iter().any(|part| answers(f, part))) {
        return None;
    }
    let j = edge_through(b, m, near)?;
    let topology = b.body.topology();
    let [p, q] = topology.edge_face_pair(j)?;
    let is = |f: u32, saved: &str| match numbered_face_feature(saved) {
        Some(fid) => faces.faces.get(f as usize).and_then(|own| FaceName::parse(own).ok()?.feature()) == Some(FeatureId(fid)),
        None => answers(f as usize, saved),
    };
    if !((is(p, x) && is(q, y)) || (is(p, y) && is(q, x))) {
        return None;
    }
    let straight = solidcraft_kernel::datum::edge_line(&b.body, j).is_ok();
    if straight == (dir.len() < 0.5) || !runs_along(b, j, dir) {
        return None;
    }
    // One edge alone: another within reach, or one that could not be measured, leaves a doubt. An
    // edge with no distance (a seam, a pole, a curve that can't be read) is asked by its polyline.
    let reach = pick_reach(b);
    let near_too = |i: usize| match solidcraft_kernel::edge_distance(&b.body, i, near) {
        Ok(Some(d)) => d <= reach,
        Ok(None) => edge_near(b, &m.edges, i, near),
        Err(_) => true,
    };
    (0..topology.edge_count()).all(|i| i == j || !near_too(i)).then_some(j)
}

/// Find a saved edge in its body when it may be named with numbered pieces: a Sketch Project edge, or
/// the edge of a fillet or chamfer (#16535). Older designs can name the edge between
/// numbered pieces of faces that now evaluate whole (`F4:side:l6#2|F4:side:l7#2`, now
/// `F4:side:l6|F4:side:l7`). Recover it only when the faces it separates are whole, the saved
/// point lies on it, and its name is exact. A name that ends with the number of the edge a blend
/// replaced is found at its point too (see [`recover_blend_numbered_edge`]), as are the unreliable
/// ordinals once assigned by Align (see [`recover_align_projected_edge`]). Other edge references
/// still require the stored name as picked.
pub(crate) fn locate_projected_edge(b: &ModelBody, name: &str, near: Vec3) -> Result<EdgeHit, String> {
    #[cfg(test)]
    crate::eval::cost_tests::count(|c| c.edge_lookups += 1);
    locate_projected_edge_from(b, &b.name, name, near)
}

/// As [`locate_projected_edge`], retaining the saved source body's name when Project searches
/// surviving bodies after a join. Align ordinals alone never identify which aligned body was picked.
pub(crate) fn locate_projected_edge_from(b: &ModelBody, saved_body: &str, name: &str, near: Vec3) -> Result<EdgeHit, String> {
    locate_edge(b, name, near).or_else(|miss| {
        recover_numbered_projected_edge(b, name, near)
            .or_else(|| recover_numbered_blend_edge(b, name, near))
            .or_else(|| recover_blend_numbered_edge(b, name, near))
            .or_else(|| recover_old_copied_blend_edge(b, name, near))
            .or_else(|| recover_align_projected_edge(b, saved_body, name, near))
            .or_else(|| recover_misnumbered_side_edge(b, name, near))
            .or_else(|| recover_numbered_edge_of_split_face(b, name, near))
            .or_else(|| recover_positional_edge(b, name, near))
            .or_else(|| recover_numbered_rib_edge(b, name, near))
            .or_else(|| recover_index_named_tool_edge(b, name, near))
            .or_else(|| recover_edge_past_coplanar_strip(b, name, near))
            .ok_or(miss)
    })
}

/// As [`locate_projected_edge`], for the edge of a fillet or chamfer: also by the name its wall had
/// before it became part of another face (see [`recover_edge_of_merged_face`]).
pub(crate) fn locate_rounded_edge(b: &ModelBody, name: &str, near: Vec3) -> Result<EdgeHit, String> {
    locate_projected_edge(b, name, near).or_else(|miss| recover_edge_of_merged_face(b, name, near).ok_or(miss))
}

/// A saved edge whose wall has since become part of another face (#37119). A round wall built up
/// by several joined extrudes is one face: 0.18.2 could name it after a later extrude
/// (`F4:side:a1`), where builds now name it after the first and keep the later names as aliases.
/// [`locate_edge`] doesn't read aliases, as the face is more than the one named. The edge is found
/// only when all of these hold: no face answers exactly to the lost name; exactly one edge lies
/// between a face holding that name as an alias and a face answering exactly to the other name;
/// and the saved point lies on that edge, clear of its ends. Where the lost name lists the faces
/// around it, they must still bound the merged face. Two such edges, and the name stays lost.
fn recover_edge_of_merged_face(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let parts = split_top_level_bars(strip_edge_number(name));
    let [x, y] = parts.as_slice() else { return None };
    let faces = naming::names(b);
    let answers = |f: usize, n: &str| crate::history_names::matches(&faces, f, n).is_some_and(exactly);
    let gone = |n: &str| (0..faces.faces.len()).all(|f| !answers(f, n));
    // Which of the two names is the lost one, and which face still answers to the other.
    let (lost, kept) = match (gone(x), gone(y)) {
        (true, false) => (*x, *y),
        (false, true) => (*y, *x),
        _ => return None,
    };
    let fits = |merged: u32, other: u32| crate::history_names::merged_from(&faces, merged as usize, lost) && answers(other as usize, kept);
    let topology = b.body.topology();
    let mut between = (0..topology.edge_count()).filter(|&e| topology.edge_face_pair(e).is_some_and(|[p, q]| fits(p, q) || fits(q, p)));
    let edge = between.next().filter(|_| between.next().is_none())?;
    (exact_edge_through(b, near) == Some(edge)).then_some(EdgeHit { edge, point: near, verified: false, on_point: true })
}

/// The number of face `name` names on body `b` by position (`<body>:face:<k>`): a body past the
/// naming depth limit whose history does not name its faces names them so, and every body past it
/// did in designs saved before (see `naming::names`). `None` for any other name.
fn positional_face(b: &ModelBody, name: &str) -> Option<usize> {
    let k = name.strip_prefix(b.name.as_str())?.strip_prefix(":face:")?;
    if k.is_empty() || !k.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    k.parse().ok().filter(|k| *k < b.body.face_count())
}

/// An edge saved by position (`Cleat:face:0|Cleat:face:2`) on a body that is named from its
/// history now (#20956). The naming depth counts every feature before, so deleting earlier
/// features, even ones that never touched the body, can bring a body named past the limit back
/// under it. The numbers are the faces' places in the kernel's order, which is all such a name
/// ever said: the one exact edge between those two faces that the saved point lies on.
fn recover_positional_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let parts = split_top_level_bars(strip_edge_number(name));
    let [fa, fb] = parts.as_slice() else { return None };
    let (fa, fb) = (positional_face(b, fa)?, positional_face(b, fb)?);
    let reach = pick_reach(b);
    let topology = b.body.topology();
    let mut on = (0..topology.edge_count()).filter(|&i| {
        let Some([p, q]) = topology.edge_face_pair(i) else { return false };
        let (p, q) = (p as usize, q as usize);
        ((p, q) == (fa, fb) || (q, p) == (fa, fb)) && solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach)
    });
    let edge = on.next().filter(|_| on.next().is_none())?;
    Some(EdgeHit { edge, point: near, verified: false, on_point: true })
}

/// A face saved by position (`Cleat:face:3`) on a body named from its history now: face 3 of
/// that body, when the saved point lies on it (see [`recover_positional_edge`]).
fn recover_positional_face(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    if !p.is_finite() {
        return None;
    }
    let (body, b, face) =
        st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()).find_map(|(i, b)| Some((i, b, positional_face(b, name)?)))?;
    let (_, point) = on_face(b, face, p)?;
    Some(FaceHit { body, face, point, verified: false, on_point: true })
}

/// Align used to discard its transform's history and give faces it could not find at the
/// unmoved position names such as `F3:face:0`. rc.4 and 0.45.0 could enumerate those faces
/// differently (#20288). Neither numbering is a persistent identity: recover a saved Project
/// link only on its saved body or its descendant through proven non-copy rigid transforms and
/// joins, at one unique exact edge through its saved point. No mesh or nearest-edge substitution
/// decides this, and another body moved by the same Align gets no fallback.
fn recover_align_projected_edge(b: &ModelBody, saved_body: &str, name: &str, near: Vec3) -> Option<EdgeHit> {
    use crate::persistent_name::{Base, EdgeName, Role};
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let read = EdgeName::parse(name).ok()?;
    if read.tie.is_some()
        || read.faces.len() != 2
        || read.faces.first() == read.faces.get(1)
        || !read.faces.iter().any(|face| matches!(&face.base, Base::Made { role: Role::Index(_), .. }))
    {
        return None;
    }
    let topology = b.body.topology();
    let body_tolerance = b.body.tolerance();
    let mut on = (0..topology.edge_count()).filter(|&i| {
        let tolerance = b.body.edge_tolerance(i).map_or(f64::NAN, |t| body_tolerance.max(t));
        tolerance.is_finite() && solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= tolerance)
    });
    let edge = on.next().filter(|_| on.next().is_none())?;
    if topology.edge_uses(edge)?.len() != 2 {
        return None;
    }
    let mut ancestor = b;
    let mut ancestor_edge = edge;
    let mut from_saved_body = b.name == saved_body;
    let mut align = None;
    // Bound the walk even for an unusually long or damaged naming chain.
    for _ in 0..400 {
        let origin = ancestor.names.origin.as_ref()?;
        if let FeatureKind::Align { bodies, body_features, .. } = &origin.feature.kind
            && (bodies.iter().any(|body| *body == ancestor.name)
                || body_features.iter().any(|id| origin.before.feature_has_body(id.0, &ancestor.name)))
            && read.faces.iter().any(|face| matches!(&face.base, Base::Made { feature, role: Role::Index(_) } if feature.0 == origin.feature.id))
        {
            if !from_saved_body {
                return None;
            }
            align = Some((origin.feature.id, ancestor.body.face_count()));
            break;
        }
        (ancestor, ancestor_edge) = naming::inherited_edge_predecessor(ancestor, ancestor_edge)?;
        from_saved_body |= ancestor.name == saved_body;
    }
    let (align, face_count) = align?;
    let mut numbered = false;
    for face in &read.faces {
        if let Base::Made { feature, role: Role::Index(index) } = &face.base
            && feature.0 == align
        {
            if !face.suffixes.is_empty() || (*index as usize) >= face_count {
                return None;
            }
            numbered = true;
        }
    }
    if !numbered {
        return None;
    }
    let faces = naming::names(b);
    // An ordinary face name, where Align happened to retain one by overlap, must still
    // name an incident face. Only this Align's unreliable ordinals are read at the point.
    let incident = |edge: usize| {
        read.faces.iter().all(|face| match &face.base {
            Base::Made { feature, role: Role::Index(_) } if feature.0 == align => true,
            _ => topology
                .edge_uses(edge)
                .into_iter()
                .flatten()
                .any(|u| crate::history_names::matches(&faces, u.face as usize, &face.to_string()).is_some_and(exactly)),
        })
    };
    if !incident(edge) {
        return None;
    }
    Some(EdgeHit { edge, point: near, verified: false, on_point: true })
}

/// 0.45.0-rc.4 and 0.45.0 could name several faces a feature swept from different curves after
/// one of them, told apart by a number only: a revolve cut after another named both flanks of its
/// groove `F6:side:l1#1` and `F6:side:l1#2`, where earlier and later builds name them
/// `F6:side:l1` and `F6:side:l2` (#21293). A saved edge naming such a numbered side face is found
/// at its saved point: the one exact edge within a pick's reach of it, where the numbered face
/// is a side face the same feature swept from the same profile and the other face is the saved
/// face or a piece of it. No mesh or nearest-edge substitution decides this.
fn recover_misnumbered_side_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    use crate::persistent_name::{Base, EdgeName, FaceName, Role, Suffix};
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let read = EdgeName::parse(name).ok()?;
    let side = |f: &FaceName| match &f.base {
        Base::Made { feature, role: Role::Side { profile, .. } } => Some((*feature, *profile)),
        _ => None,
    };
    let numbered = |f: &FaceName| side(f).is_some() && matches!(f.suffixes.as_slice(), [Suffix::Numbered(_)]);
    let [first, second] = read.faces.as_slice() else { return None };
    // One face numbered: the other, named as saved, ties the edge down. A name whose faces are
    // both numbered pieces (as 0.30.1 saved a revolve's) says nothing that tells the edge apart.
    // The other face carries no piece number at all: one numbered side face is the only
    // misnumbering this reads past.
    let carries_number = |f: &FaceName| f.suffixes.iter().any(|s| matches!(s, Suffix::Numbered(_)));
    if numbered(first) == numbered(second) || (carries_number(first) && carries_number(second)) {
        return None;
    }
    // The numbered face is a cut's flank and the other the face it cut, made earlier: a name
    // whose faces one feature made (a numbered piece of a side beside its own top) is a split
    // face's piece, which the saved number alone can't pick out.
    let (flank, other) = if numbered(first) { (first, second) } else { (second, first) };
    if other.made_by().is_none_or(|other| Some(other) == flank.made_by()) {
        return None;
    }
    let topology = b.body.topology();
    let reach = pick_reach(b);
    let mut on =
        (0..topology.edge_count()).filter(|&i| solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach));
    let edge = on.next().filter(|_| on.next().is_none())?;
    let [p, q] = topology.edge_face_pair(edge)?;
    let faces = naming::names(b);
    let current = |face: u32| faces.faces.get(face as usize).and_then(|n| FaceName::parse(n).ok());
    let (p, q) = (current(p)?, current(q)?);
    let answers = |saved: &FaceName, now: &FaceName| {
        if numbered(saved) {
            side(saved) == side(now) && now.suffixes.iter().all(|s| matches!(s, Suffix::Piece(_)))
        } else {
            now.stem() == saved.stem()
        }
    };
    ((answers(first, &p) && answers(second, &q)) || (answers(first, &q) && answers(second, &p))).then_some(EdgeHit {
        edge,
        point: near,
        verified: false,
        on_point: true,
    })
}

/// A saved edge between faces `X` and `Y` where a flat strip of `Y`'s feature now lies between
/// them (#25835). A sweep saved before `whole_curves` sweeps a wall per profile segment, so two
/// collinear profile lines make two walls on one plane. A join used to take the one beside `X`'s
/// face into it with the strip beyond it, and a design saved then named the edge past the strip
/// `X|Y`. Since the sweep's walls along straight path edges are planes (#24563), the join takes
/// the first wall only and leaves the strip a face of its own: the edge at the saved point is
/// between the strip and `Y`, and the edge between `X` and the strip lies inside what `X` was.
/// So the edge is found at its saved point when all of these hold: the point lies on an exact
/// edge, the nearest, clear of its ends; one of its faces answers exactly to `Y` and the
/// other, the strip, is made by `Y`'s feature; exactly one face answers exactly to `X`; and the
/// strip and that face are flat, on one plane, and share an edge. The strip's other edge, the
/// one beside `X`, has `X` itself as a face, not `Y`, so it is never taken. No mesh or
/// nearest-edge substitution decides this.
fn recover_edge_past_coplanar_strip(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    use crate::persistent_name::FaceName;
    if b.body.is_mesh() || !near.is_finite() || strip_edge_number(name).len() != name.len() {
        return None;
    }
    let parts = split_top_level_bars(name);
    let [x, y] = parts.as_slice() else { return None };
    // The exact edge nearest the point, within a pick's reach and clear of its ends, as
    // [`edge_through`] finds it, read from the B-rep alone; the kernel measures every distance.
    let reach = pick_reach(b);
    let (d, edge) = solidcraft_kernel::comb_edge_near(&b.body, near).ok().flatten()?;
    let topology = b.body.topology();
    let away = |p: Vec3| solidcraft_kernel::points::point_distance(p.into(), near.into()).is_ok_and(|d| d.value > reach);
    let clear_of_ends = topology.edge_vertices(edge)?.iter().all(|v| b.body.vertex_point(*v as usize).is_some_and(away));
    if d > reach || !clear_of_ends {
        return None;
    }
    let [p, q] = topology.edge_face_pair(edge)?;
    let faces = naming::names(b);
    let answers = |f: usize, n: &str| crate::history_names::matches(&faces, f, n).is_some_and(exactly);
    let maker = |n: &str| FaceName::parse(n).ok().and_then(|f| f.made_by());
    let found = |saved_x: &str, saved_y: &str, strip: usize, beyond: usize| -> bool {
        if !answers(beyond, saved_y) || answers(strip, saved_x) {
            return false;
        }
        let strip_maker = faces.faces.get(strip).and_then(|n| maker(n));
        if strip_maker.is_none() || strip_maker != maker(saved_y) {
            return false;
        }
        let mut named = (0..faces.faces.len()).filter(|&f| answers(f, saved_x));
        let Some(face) = named.next().filter(|_| named.next().is_none()) else { return false };
        let (Some(strip_plane), Some(face_plane)) = (b.body.planar_face(strip), b.body.planar_face(face)) else { return false };
        let pair = |e: usize| topology.edge_face_pair(e).map(|[u, v]| (u as usize, v as usize));
        solidcraft_kernel::planar::same_plane(&strip_plane, &face_plane)
            && (0..topology.edge_count()).any(|e| pair(e).is_some_and(|(u, v)| (u, v) == (strip, face) || (v, u) == (strip, face)))
    };
    let (p, q) = (p as usize, q as usize);
    let mut hits =
        [(x, y, p, q), (x, y, q, p), (y, x, p, q), (y, x, q, p)].into_iter().filter(|&(sx, sy, strip, beyond)| found(sx, sy, strip, beyond));
    hits.next().filter(|_| hits.next().is_none())?;
    Some(EdgeHit { edge, point: near, verified: false, on_point: true })
}

/// A saved edge that was one of several between two faces, numbered by where they lay
/// (`F20:side:l7|F34:side:c3~1`), where a face it names has been split into pieces since, each
/// named after the faces around it (`F34:side:c3#[F20:side:a14,F20:side:l7]`): every piece
/// answers to the saved face, so the edges between the other face and those pieces are more than
/// the saved name told apart, and the number, given by where the edges lay, says nothing about
/// which one it was (#22928). The saved point decides: of the B-rep's edges between faces that
/// answer exactly to the two saved faces (see [`exactly`]), at least one of them as a piece, the
/// one whose exact curve the point lies on, within a pick's reach. None or several, and the name
/// asks to be picked again. No mesh or nearest-edge substitution decides this.
fn recover_numbered_edge_of_split_face(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let wanted = strip_edge_number(name);
    if wanted.len() == name.len() {
        return None;
    }
    let parts = split_top_level_bars(wanted);
    let [x, y] = parts.as_slice() else { return None };
    let faces = naming::names(b);
    let level = |f: u32, n: &str| crate::history_names::matches(&faces, f as usize, n).filter(|l| exactly(*l));
    // A piece named after the faces around it. A numbered piece (`F4:top#2`) also answers to a
    // saved sibling (`F4:top#1`) as a piece, but nothing split it: like-named faces told apart only
    // by where they lie, whose edges the saved number still tells apart (#22418). A numbered piece
    // that answers to the saved name as another name of its own is that face, and the saved number
    // counted its edges under that other name: a pipe's middle wall `F4:side#2` is the `F4:face:3`
    // builds before #14897 named it (#12485).
    let split = |f: u32, n: &str| {
        faces.faces.get(f as usize).and_then(|own| crate::piece_names::piece_parts(own)).is_some_and(|(_, around)| !around.is_empty())
            || faces.info.get(f as usize).is_some_and(|info| info.synonyms.iter().any(|s| s == n))
    };
    // Both faces answer exactly, and at least one is a piece of the saved face, split since.
    let between = |p: u32, q: u32| {
        level(p, x).zip(level(q, y)).is_some_and(|(lp, lq)| (lp == Match::Piece && split(p, x)) || (lq == Match::Piece && split(q, y)))
    };
    let reach = pick_reach(b);
    let topology = b.body.topology();
    let mut on = (0..topology.edge_count()).filter(|&i| {
        let Some([p, q]) = topology.edge_face_pair(i) else { return false };
        (between(p, q) || between(q, p)) && solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach)
    });
    let edge = on.next().filter(|_| on.next().is_none())?;
    Some(EdgeHit { edge, point: near, verified: false, on_point: true })
}

/// Find a saved edge between a face and a fillet's or chamfer's face whose name, in the older
/// form, ends with the number of the edge the blend replaced: 0.30.1 saved the top edge of a round
/// that replaced the second of two edges between the same faces as
/// `F2:top|F3:blend:F2:side:c1|F2:side:l1~2` (#14479). The older form reads a trailing `~k` as the
/// whole edge's number, so the name finds no edge as read. Read with `~k` on the blend's edge
/// (`F2:top|F3:blend(F2:side:c1|F2:side:l1~2)`), it can still answer to several faces alike: a
/// blend of several edges between the same two faces names each of its faces after all of them,
/// told apart by a number only. So the saved point decides: the one edge between the other face
/// and a face answering to the blend's name that the point lies on.
fn recover_blend_numbered_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    use crate::persistent_name::{Base, EdgeName, Rounds};
    if b.body.is_mesh() || !near.is_finite() || !crate::persistent_name::in_old_form(name) {
        return None;
    }
    let read = EdgeName::parse(name).ok()?;
    let [face, blend] = read.faces.as_slice() else { return None };
    let (Some(tie), Base::Blend { feature, rounds: Rounds::Edge(edge) }) = (read.tie, &blend.base) else { return None };
    if !blend.suffixes.is_empty() || edge.tie.is_some() {
        return None;
    }
    let rounds = Rounds::Edge(Box::new(EdgeName { faces: edge.faces.clone(), tie: Some(tie) }));
    let blend = crate::persistent_name::FaceName { base: Base::Blend { feature: *feature, rounds }, suffixes: Vec::new() };
    let (face, blend) = (face.to_string(), blend.to_string());
    let faces = naming::names(b);
    // The face exactly (see [`exactly`]); the blend face by its name, a piece of it, or a name
    // merged into it.
    let level = |f: u32, x: &str| crate::history_names::matches(&faces, f as usize, x);
    let between = |p: u32, q: u32| level(p, &face).is_some_and(exactly) && level(q, &blend).is_some_and(|l| l >= Match::Piece);
    let reach = pick_reach(b);
    // Of the B-rep's edges between those faces, the one whose exact curve the point lies on.
    let topology = b.body.topology();
    let mut on = (0..topology.edge_count()).filter(|&i| {
        let Some([p, q]) = topology.edge_face_pair(i) else { return false };
        (between(p, q) || between(q, p)) && solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach)
    });
    let edge = on.next().filter(|_| on.next().is_none())?;
    Some(EdgeHit { edge, point: near, verified: false, on_point: true })
}

/// Before parentheses delimited blend names, a copy suffix was attributed by feature id.
/// Inserting a chamfer before an existing mirror gives the chamfer a *larger* id: the
/// mirror suffix then reads as belonging to the blend's last input face (#9596).
/// Move only that suffix, requiring the other edge face to carry the identical copy,
/// and verify the corrected exact name and the saved point against the B-rep.
fn recover_old_copied_blend_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    use crate::persistent_name::{Base, EdgeName, Rounds, Suffix};
    if b.body.is_mesh() || !near.is_finite() || !crate::persistent_name::in_old_form(name) {
        return None;
    }
    let read = EdgeName::parse(name).ok()?;
    if read.tie.is_some() || read.faces.len() != 2 {
        return None;
    }
    let mut found = None;
    for index in 0..2 {
        let mut candidate = read.clone();
        let other = candidate.faces.get(1 - index)?.suffixes.clone();
        let face = candidate.faces.get_mut(index)?;
        if !face.suffixes.is_empty() {
            continue;
        }
        let Base::Blend { feature, rounds: Rounds::Edge(edge) } = &mut face.base else { continue };
        let Some(last) = edge.faces.last_mut() else { continue };
        let Some(suffix @ Suffix::Copy { feature: copy, .. }) = last.suffixes.last().cloned() else { continue };
        if copy > *feature || other.last() != Some(&suffix) {
            continue;
        }
        last.suffixes.pop();
        face.suffixes.push(suffix);
        let Some(hit) = locate_edge(b, &candidate.to_string(), near).ok().filter(|hit| hit.verified && hit.on_point) else { continue };
        // More than one interpretation is never silently resolved by candidate order.
        if found.is_some() {
            return None;
        }
        found = Some(hit);
    }
    found
}

/// Resolve a construction reference that uses the supporting circle or line, not its extent.
/// A former half-rim may become a full circle; this must never be used by blends or paths.
pub(crate) fn locate_supporting_edge(b: &ModelBody, name: &str, near: Vec3) -> Result<EdgeHit, String> {
    let mut recovered = false;
    let hit = locate_line_edge(b, name, near).or_else(|miss| {
        let whole = numbered_edge_whole_faces(name).ok_or_else(|| miss.clone())?;
        if !whole.iter().all(|face| faces_with_stem(b, face).len() == 1) {
            return Err(miss);
        }
        let hit = locate_line_edge(b, &whole.join("|"), near)?;
        if !hit.verified {
            return Err(miss);
        }
        recovered = true;
        Ok(hit)
    })?;
    // Some kernels store a periodic seam with one use, others with two uses of
    // the same face. The deduplicated face list identifies both representations.
    let topology = b.body.topology();
    let faces = topology.edge_faces(hit.edge);
    if let [face] = faces.as_slice() {
        // Only the actual junction selects a rim. A point just below it still
        // selects the straight seam, even within the display pick tolerance.
        let reach = (b.body.size() * 1e-6).max(1e-6);
        let mut rims = (0..topology.edge_count()).filter(|&edge| {
            let adjacent = topology.edge_faces(edge);
            adjacent.len() == 2
                && adjacent.contains(face)
                && solidcraft_kernel::edge_circle(&b.body, edge).is_some()
                && solidcraft_kernel::edge_distance(&b.body, edge, near).ok().flatten().is_some_and(|d| d.is_finite() && d <= reach)
        });
        if let Some(edge) = rims.next()
            && rims.next().is_none()
        {
            return Ok(EdgeHit { edge, point: near, verified: hit.verified, on_point: true });
        }
    }
    if recovered
        && (solidcraft_kernel::edge_circle(&b.body, hit.edge).is_none()
            || !solidcraft_kernel::edge_distance(&b.body, hit.edge, near).ok().flatten().is_some_and(|d| d.is_finite() && d <= pick_reach(b)))
    {
        return Err(format!("edge `{name}` no longer exists at the pick"));
    }
    Ok(hit)
}

pub(crate) fn recover_numbered_projected_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let whole = numbered_edge_whole_faces(name)?;
    if let Some(hit) = locate_edge(b, &whole.join("|"), near).ok().filter(|hit| hit.verified && hit.on_point)
        // A single obsolete piece must never silently become a whole rim.
        && whole.iter().all(|face| faces_with_stem(b, face).len() == 1)
        && solidcraft_kernel::edge_distance(&b.body, hit.edge, near).ok().flatten().is_some_and(|d| d <= pick_reach(b))
    {
        return Some(hit);
    }
    // Each saved face must now be one whole face. Two whole faces can meet along
    // several edges (a clipped cylinder has two vertical rims), so an edge ordinal
    // is not evidence. Require exactly one edge through the saved point, to the body's own
    // tolerance: where two curved faces meet, the edge's curve is only that close to both.
    let [left, right] = whole.as_slice() else { return None };
    let [left] = faces_with_stem(b, left)[..] else { return None };
    let [right] = faces_with_stem(b, right)[..] else { return None };
    let faces = naming::names(b);
    if !faces.verified(left)
        || !faces.verified(right)
        || faces.faces.get(left).map(String::as_str) != whole.first().copied()
        || faces.faces.get(right).map(String::as_str) != whole.get(1).copied()
    {
        return None;
    }
    let reach = b.body.tolerance().max(1e-8);
    let topology = b.body.topology();
    let mut candidates = (0..topology.edge_count()).filter(|&edge| {
        let Some([a, z]) = topology.edge_face_pair(edge) else { return false };
        ((a as usize == left && z as usize == right) || (a as usize == right && z as usize == left))
            && solidcraft_kernel::edge_distance(&b.body, edge, near).ok().flatten().is_some_and(|distance| distance.is_finite() && distance <= reach)
    });
    let edge = candidates.next().filter(|_| candidates.next().is_none())?;
    Some(EdgeHit { edge, point: near, verified: false, on_point: true })
}

/// Both halves of an old cylindrical rim, selected together, may recover the whole
/// rim. A lone half cannot: its saved operation need not have covered the whole edge.
/// The neighbour-qualified cap remains exact even when other caps share its stem.
pub(crate) fn recover_complete_round_rim(b: &ModelBody, name: &str, near: Vec3, names: &[&str]) -> Option<EdgeHit> {
    let whole = numbered_edge_whole_faces(name)?;
    let saved = split_top_level_bars(name);
    if saved.len() != 2 || whole.len() != 2 {
        return None;
    }
    let changed: Vec<usize> = saved.iter().zip(&whole).enumerate().filter_map(|(i, (a, b))| (a != b).then_some(i)).collect();
    let &[side] = changed.as_slice() else { return None };
    let cap = *saved.get(1 - side)?;
    let stem = *whole.get(side)?;
    let piece = *saved.get(side)?;
    if piece != format!("{stem}#1") && piece != format!("{stem}#2") {
        return None;
    }
    // This historical construction split cylinders into exactly two halves. Do
    // not infer the extent of a conical or otherwise split face from two numbers.
    let &[face] = faces_with_stem(b, whole.get(side)?).as_slice() else { return None };
    if !matches!(b.body.face_exact(face)?, scx_surface::Surface::Cylinder(_)) {
        return None;
    }
    for number in [1, 2] {
        let piece = format!("{}#{number}", whole.get(side)?);
        if !names.iter().any(|n| {
            let parts = split_top_level_bars(n);
            parts.len() == 2 && parts.contains(&piece.as_str()) && parts.contains(&cap)
        }) {
            return None;
        }
    }
    let hit = locate_edge(b, &whole.join("|"), near).ok().filter(|h| h.verified && h.on_point)?;
    solidcraft_kernel::edge_distance(&b.body, hit.edge, near).ok().flatten().filter(|d| *d <= pick_reach(b))?;
    Some(hit)
}

/// Pre-format-14 round walls were split into numbered halves, including in the
/// edge a chamfer names. Read the nesting before removing those obsolete numbers:
/// splitting on `|` cannot distinguish the chamfer's edge from the projected edge.
fn recover_numbered_blend_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    use crate::persistent_name::{Base, EdgeName, FaceName, Rounds, Suffix};
    fn whole(b: &ModelBody, face: &mut FaceName, changed: &mut bool) -> Option<()> {
        if let Base::Blend { rounds: Rounds::Edge(edge), .. } = &mut face.base {
            for nested in &mut edge.faces {
                whole(b, nested, changed)?;
            }
        }
        if face.suffixes.iter().any(|s| matches!(s, Suffix::Numbered(_))) {
            // Only numbered halves, never neighbour-qualified pieces or copies.
            if !face.suffixes.iter().all(|s| matches!(s, Suffix::Numbered(_))) {
                return None;
            }
            face.suffixes.clear();
            let candidates = faces_with_stem(b, &face.to_string());
            let &[index] = candidates.as_slice() else { return None };
            if !naming::face_name_exact(b, index)
                || !matches!(b.body.face_exact(index)?, scx_surface::Surface::Cylinder(_) | scx_surface::Surface::Cone(_))
            {
                return None;
            }
            *changed = true;
        }
        Some(())
    }
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let mut edge = EdgeName::parse(name).ok()?;
    if !edge.faces.iter().any(|face| matches!(face.base, Base::Blend { .. })) {
        return None;
    }
    let mut changed = false;
    for face in &mut edge.faces {
        whole(b, face, &mut changed)?;
    }
    if !changed {
        return None;
    }
    // The exact name must identify the rebuilt edge, and the saved spatial pick
    // must lie on it. No nearest edge or ordinal substitution is permitted.
    let mut hit = locate_edge(b, &edge.to_string(), near).ok().filter(|hit| hit.verified)?;
    // `on_point` uses the interactive picking reach and display polyline. A saved
    // reference must instead lie on the exact curve within rounding tolerance.
    let distance = solidcraft_kernel::edge_distance(&b.body, hit.edge, near).ok()??;
    if distance > saved_point_tolerance(b) {
        return None;
    }
    hit.point = near;
    hit.on_point = true;
    Some(hit)
}

pub(crate) fn numbered_edge_whole_faces(name: &str) -> Option<Vec<&str>> {
    // Each face of the name without its piece number (`F4:side:l6#2` is `F4:side:l6`).
    let mut numbered = false;
    let whole: Vec<&str> = name
        .split('|')
        .map(|part| match part.rsplit_once('#') {
            Some((stem, number))
                if !stem.is_empty()
                    && strip_piece(stem) == stem
                    && !number.is_empty()
                    && !number.starts_with('0')
                    && number.bytes().all(|digit| digit.is_ascii_digit()) =>
            {
                numbered = true;
                stem
            }
            _ => part,
        })
        .collect();
    numbered.then_some(whole)
}

/// The pieces of a saved whole edge that a later feature split by putting a vertex on it
/// (#21997: a whole-turn revolve join's turned seam does): the saved name then answers to the
/// numbered edges between its faces (`…~1`, `…~2`). Every such piece is returned when they join
/// end to end, through the vertices they share in the B-rep, into one unbranched chain. Every
/// edge between the name's faces must belong to that chain: the pieces together are that edge, as
/// a pick made today stores one name per piece of it. A branched chain or another edge between
/// the same faces outside that curve (a second intersection, split or whole) asks to be
/// picked again.
pub(crate) fn recover_split_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<Vec<EdgeHit>> {
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    // A numbered name (`~k`) already names one of several edges: [`resuffixed_edge`] reads those.
    if strip_edge_number(name).len() != name.len() {
        return None;
    }
    let faces = naming::names(b);
    let topology = b.body.topology();
    // The B-rep's edges between the name's faces, each face answering exactly (see [`exactly`]).
    let read = WantedEdge::read(name);
    let mut cands: Vec<usize> = Vec::new();
    for i in 0..topology.edge_count() {
        let Some([p, q]) = topology.edge_face_pair(i) else { continue };
        if read.matches(&faces, p as usize, q as usize).is_some_and(exactly) {
            cands.push(i);
        }
    }
    let reach = pick_reach(b);
    let on_curve = |i: usize| solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach);
    // Exact face names identify the complete chain even when a parameter edit moves it
    // away from the saved point. The connectivity check below must include every candidate.
    let start = *cands.first()?;
    // The pieces that join with it through the vertices they share in the B-rep.
    let mut pieces = vec![start];
    let mut grew = true;
    while grew {
        grew = false;
        for &i in &cands {
            if pieces.contains(&i) {
                continue;
            }
            let shares = pieces
                .iter()
                .any(|&j| topology.edge_vertices(j).zip(topology.edge_vertices(i)).is_some_and(|(a, e)| a.iter().any(|v| e.contains(v))));
            if shares {
                pieces.push(i);
                grew = true;
            }
        }
    }
    // One connected chain, open or closed: internal vertices have degree two and an open
    // chain has exactly two ends. A branch or another chain makes the name ambiguous.
    if pieces.len() < 2 {
        return None;
    }
    let mut ends: Vec<u32> = pieces.iter().filter_map(|&i| topology.edge_vertices(i)).flatten().collect();
    ends.sort_unstable();
    let degrees: Vec<usize> = ends.chunk_by(|a, b| a == b).map(|group| group.len()).collect();
    let tips = degrees.iter().filter(|&&degree| degree == 1).count();
    if degrees.iter().any(|&degree| degree > 2) || !matches!(tips, 0 | 2) {
        return None;
    }
    if cands.iter().any(|i| !pieces.contains(i)) {
        return None;
    }
    // The reference's own point names one piece only: at a vertex two pieces share it, and every
    // piece then takes its own middle, so the blend receives each piece as its own pick.
    // A free end also touches edges outside the chain. Keep the saved point only when
    // it is clear of the chain's degree-one terminals. Closed seams and internal
    // vertices are not free ends, regardless of whether the body's bounds changed.
    let on: Vec<bool> = pieces.iter().map(|&i| on_curve(i)).collect();
    // A closed edge's seam split keeps the saved point on its curve. Without that
    // witness, a pick on another rim must ask for the saved edge again. Open chains
    // can also be recovered after a parameter edit moves them away from the pick.
    if tips == 0 && !on.iter().any(|on| *on) {
        return None;
    }
    let named_by_pick = on.iter().filter(|on| **on).count() == 1;
    let clear_of_terminals = ends
        .chunk_by(|a, b| a == b)
        .filter(|group| group.len() == 1)
        .flatten()
        .all(|v| b.body.vertex_point(*v as usize).is_some_and(|p| p.dist(near) > reach));
    let mut hits = Vec::new();
    for (&i, on_curve_it) in pieces.iter().zip(&on) {
        let on_point = *on_curve_it && named_by_pick && clear_of_terminals;
        let point = if on_point { near } else { solidcraft_kernel::edge_middle(&b.body, i).ok().flatten()? };
        hits.push(EdgeHit { edge: i, point, verified: false, on_point });
    }
    Some(hits)
}

/// The pieces of a saved edge whose second face was cut into pieces told apart by other faces
/// since (hell.sc Fillet5: a chamfer moved, and the edge between the slot wall and the chamfer now
/// runs as three pieces, each qualified by a face the saved name does not list). Read only when
/// the name finds nothing exactly and [`recover_split_edge`] finds nothing either.
///
/// The candidates are the edges between a face the name's one face answers to exactly and a face
/// of the other face's stem, under any qualifier ([`Match::Stem`]), less the edges `taken` (the
/// edges the feature's other picks found: they are blended already). They are grouped into chains
/// through the vertices they share in the B-rep. A chain answers when it is unbranched and either
/// passes within pick reach of the saved point, or is open and each of its two free ends is an end
/// of a taken edge: the saved edge ran from where the feature's other picks end. Exactly one chain
/// must answer; more than one, or none, or a branched group that could have answered (within reach,
/// or touching two taken edges' ends), asks for the edge to be picked again. The chain that answers
/// must have two pieces or more: a saved edge replaced by pieces keeps its pick, but one piece is
/// the whole edge again, and a pick of part of an edge never widens to the whole of it.
pub(crate) fn recover_stem_chain(b: &ModelBody, name: &str, near: Vec3, taken: &[usize]) -> Option<Vec<EdgeHit>> {
    if b.body.is_mesh() || !near.is_finite() || !name.contains("#[") {
        return None;
    }
    if strip_edge_number(name).len() != name.len() {
        return None;
    }
    let faces = naming::names(b);
    let topology = b.body.topology();
    let read = WantedEdge::read(name);
    let mut cands: Vec<usize> = Vec::new();
    for i in 0..topology.edge_count() {
        if taken.contains(&i) {
            continue;
        }
        let Some([p, q]) = topology.edge_face_pair(i) else { continue };
        if read.one_exactly_one_stem(&faces, p as usize, q as usize) {
            cands.push(i);
        }
    }
    let verts = |i: usize| topology.edge_vertices(i);
    let anchors: Vec<u32> = taken.iter().filter_map(|&i| verts(i)).flatten().collect();
    let reach = pick_reach(b);
    let on_curve = |i: usize| solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach);
    // The chains: the candidates grouped through shared vertices.
    let mut left = cands;
    let mut answers: Vec<(Vec<usize>, Vec<bool>)> = Vec::new();
    while let Some(start) = left.pop() {
        let mut chain = vec![start];
        let mut grew = true;
        while grew {
            grew = false;
            let mut k = 0;
            while k < left.len() {
                let i = left[k];
                let shares = chain.iter().any(|&j| verts(j).zip(verts(i)).is_some_and(|(a, e)| a.iter().any(|v| e.contains(v))));
                if shares {
                    chain.push(left.swap_remove(k));
                    grew = true;
                } else {
                    k += 1;
                }
            }
        }
        let mut ends: Vec<u32> = chain.iter().filter_map(|&i| verts(i)).flatten().collect();
        ends.sort_unstable();
        let groups: Vec<&[u32]> = ends.chunk_by(|a, b| a == b).collect();
        let tips: Vec<u32> = groups.iter().filter(|g| g.len() == 1).map(|g| g[0]).collect();
        let on: Vec<bool> = chain.iter().map(|&i| on_curve(i)).collect();
        if groups.iter().any(|g| g.len() > 2) || !matches!(tips.len(), 0 | 2) {
            // Not one run of edges (branched, or with one tip or more than two): it cannot be the
            // saved edge, but if it could have answered (within reach, or touching two taken
            // edges' ends) the saved edge is ambiguous, so nothing answers.
            let touches = groups.iter().filter(|g| anchors.contains(&g[0])).count();
            if on.iter().any(|o| *o) || touches >= 2 {
                return None;
            }
            continue;
        }
        let anchored = tips.len() == 2 && tips.iter().all(|v| anchors.contains(v));
        if on.iter().any(|o| *o) || anchored {
            answers.push((chain, on));
        }
    }
    let [(chain, on)] = <[_; 1]>::try_from(answers).ok()?;
    // One piece is the whole edge again, not pieces of it: a piece's saved name never stands
    // for the whole edge, so that edge is asked for again (the pinned naming tests).
    if chain.len() < 2 {
        return None;
    }
    let named_by_pick = on.iter().filter(|o| **o).count() == 1;
    let mut hits = Vec::new();
    for (&i, &on_it) in chain.iter().zip(&on) {
        // The saved point names a piece only when it lies on that one alone; every other piece
        // takes its own middle, so the blend receives each piece as its own pick.
        let on_point = on_it && named_by_pick;
        let point = if on_point { near } else { solidcraft_kernel::edge_middle(&b.body, i).ok().flatten()? };
        hits.push(EdgeHit { edge: i, point, verified: false, on_point });
    }
    Some(hits)
}

/// Where a stored vertex name was found.
#[derive(Clone, Copy, Debug)]
pub struct VertexHit {
    /// The vertex (its index in the body's B-rep record).
    pub vertex: usize,
    /// The vertex's point in world coordinates.
    pub point: Vec3,
    /// Whether the names of the faces meeting at it follow exact history (and the vertex is not
    /// one of several with the same incident faces, numbered by where they lie).
    pub verified: bool,
    /// Whether the reference's point still lies on the vertex.
    pub on_point: bool,
}

impl VertexHit {
    /// What a feature says about how it found a vertex by its stored name `name` (`None`: exactly).
    pub fn note(&self, name: &str) -> Option<String> {
        if !self.verified && !self.on_point {
            Some(format!("vertex `{}` was found by geometry, not exact history; check it", quoted(name)))
        } else {
            None
        }
    }
}

/// The vertex of a body a stored vertex name finds: the vertex with that name; else the one
/// vertex whose incident faces answer to it cleanly via exact history. A numbered name (`~k`)
/// was one of several vertices with the same incident faces, told apart only by where they lay,
/// so the one vertex left is it only where the reference's point still lies on it.
pub fn locate_vertex(b: &ModelBody, name: &str, near: Vec3) -> Result<VertexHit, String> {
    let today = with_own_cap_names(b, name, near);
    let name = today.as_deref().unwrap_or(name);
    let today = naming::names(b).with_same_meshes(name);
    let name = today.as_deref().unwrap_or(name);
    if let Some(marked) = Marked::of(name) {
        return Err(format!("vertex `{}` {}", plain_name(name), marked.why("vertex")));
    }
    if b.body.is_mesh() {
        return Err(format!("vertex `{name}` cannot be found on a mesh body"));
    }
    let vertices = naming::vertex_name_index(b);
    let incident = &vertices.incident;
    let faces = naming::names(b);
    let reach = pick_reach(b);
    let pos = |v: usize| b.body.vertex_point(v).filter(|p| p.is_finite());
    // The numbers of the vertex's faces say only which places they have, however they are named now.
    let by_numbers = split_top_level_bars(strip_edge_number(name)).into_iter().any(|part| naming::is_own_number(b, part));
    let verified = |v: usize| {
        !by_numbers
            && incident.get(v).is_some_and(|fs| !fs.is_empty() && fs.iter().all(|f| faces.verified(*f as usize)))
            && vertices.names.get(v).is_some_and(|n| strip_edge_number(n).len() == n.len())
    };
    let hit = |v: usize| -> Result<VertexHit, String> {
        let point = pos(v).ok_or_else(|| "vertex".to_string())?;
        let on_point = near.is_finite() && point.dist(near) <= reach;
        Ok(VertexHit { vertex: v, point, verified: verified(v), on_point })
    };
    if let Some(v) = vertices.find_exact(name) {
        return hit(v);
    }
    let (wanted, numbered) = parse_vertex_wanted(name);
    let wanted_parsed: Vec<(String, Option<crate::persistent_name::FaceName>)> =
        wanted.iter().map(|w| (w.clone(), crate::persistent_name::FaceName::parse(w).ok())).collect();
    let (mut best, mut loose): (Option<(Match, Vec<usize>)>, bool) = (None, false);
    for (v, fs) in incident.iter().enumerate() {
        if fs.is_empty() {
            continue;
        }
        let Some(level) =
            vertex_match(fs, &wanted_parsed, |face, (part, parsed)| crate::history_names::matches_read(&faces, face, part, parsed.as_ref()))
        else {
            continue;
        };
        if exactly(level) {
            keep_best(&mut best, level, v);
        } else {
            loose = true;
        }
    }
    let at_pick = |v: usize| -> Option<VertexHit> {
        let point = pos(v)?;
        Some(VertexHit { vertex: v, point, verified: false, on_point: true })
    };
    let Some((_, cands)) = best else {
        if name.contains(":face:")
            && let Some(parts) = numbered_sphere_parts(&faces, &wanted)
        {
            let gone = || format!("vertex `{name}` no longer exists at its saved point");
            if !near.is_finite() || b.body.face_count() > MAX_PROJECTION_RECOVERY_FACES {
                return Err(gone());
            }
            let tolerance = numbered_round_reach(b, &faces, &wanted);
            let mut on = incident.iter().enumerate().filter(|(v, fs)| {
                pos(*v).is_some_and(|p| p.dist(near) <= tolerance)
                    && vertex_match(fs, &parts, |f, candidates| candidates.contains(&f).then_some(Match::Exact)).is_some()
            });
            return on.next().filter(|_| on.next().is_none()).and_then(|(v, _)| at_pick(v)).ok_or_else(gone);
        }
        if let Some(hit) = reconverted_vertex(b, incident, &faces, &wanted, near) {
            return Ok(hit);
        }
        let picked = if loose {
            resuffixed_vertex(&b.body, incident, &faces, &wanted_parsed, reach, near)
        } else {
            renamed_vertex(&b.body, incident, &faces, &wanted, reach, near)
        };
        return picked.and_then(at_pick).ok_or_else(|| format!("vertex `{name}` no longer exists"));
    };
    let vertex_near = |v: usize| pos(v).is_some_and(|p| near.is_finite() && p.dist(near) <= reach);
    match cands.as_slice() {
        [v] if numbered && !vertex_near(*v) => Err(format!("vertex `{name}` was one of several between its faces, and the one left is elsewhere")),
        [v] => {
            let found = hit(*v)?;
            // A corner of a converted sheet's rim, as [`locate_edge`] tells the rim's pieces apart.
            let another = |(other, fs): (usize, &Vec<u32>)| {
                let level = || {
                    vertex_match(fs, &wanted_parsed, |face, (part, parsed)| crate::history_names::matches_read(&faces, face, part, parsed.as_ref()))
                };
                other != *v && !fs.is_empty() && vertex_near(other) && level().is_some_and(exactly)
            };
            if !found.on_point && crate::history_names::holds_old_rim(&faces, name) && incident.iter().enumerate().any(another) {
                return Err(format!("vertex `{name}` is a corner of another piece now than the one it was picked on"));
            }
            Ok(found)
        }
        _ => resuffixed_vertex(&b.body, incident, &faces, &wanted_parsed, reach, near)
            .and_then(at_pick)
            .ok_or_else(|| format!("vertex `{name}` is no longer one vertex")),
    }
}

/// Find a saved Sketch Project vertex in its body, recovering numbered face pieces when the
/// faces around it now evaluate whole at the saved point.
pub(crate) fn locate_projected_vertex(b: &ModelBody, name: &str, near: Vec3) -> Result<VertexHit, String> {
    locate_vertex(b, name, near)
        .or_else(|miss| recover_numbered_projected_vertex(b, name, near).or_else(|| recover_merged_pieces_vertex(b, name, near)).ok_or(miss))
}

/// A saved edge between a face and a face a tool without roles made (a thread's groove), named by
/// that face's place among the feature's faces (`F2:side:l5|F4:face:9`, see
/// `history_names::derive`). The place is the kernel's face order, which says nothing a later
/// build keeps: a kernel that builds the tool with fewer or other faces numbers them differently.
/// The saved point decides: the one exact edge within a pick's reach of it between a face that
/// answers exactly to the other saved face and a face the same feature named by place.
fn recover_index_named_tool_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    use crate::persistent_name::{Base, EdgeName, FaceName, Role};
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let read = EdgeName::parse(name).ok()?;
    let by_place = |f: &FaceName| match &f.base {
        Base::Made { feature, role: Role::Index(_) } if f.suffixes.is_empty() => Some(*feature),
        _ => None,
    };
    let [first, second] = read.faces.as_slice() else { return None };
    let (feature, other) = match (by_place(first), by_place(second)) {
        (Some(f), None) => (f, second.to_string()),
        (None, Some(f)) => (f, first.to_string()),
        _ => return None,
    };
    let faces = naming::names(b);
    let placed = |f: u32| faces.faces.get(f as usize).and_then(|n| FaceName::parse(n).ok()).and_then(|n| by_place(&n)) == Some(feature);
    let answers = |f: u32| crate::history_names::matches(&faces, f as usize, &other).is_some_and(exactly);
    let reach = pick_reach(b);
    let topology = b.body.topology();
    let mut on = (0..topology.edge_count()).filter(|&i| {
        let Some([p, q]) = topology.edge_face_pair(i) else { return false };
        ((answers(p) && placed(q)) || (answers(q) && placed(p)))
            && solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach)
    });
    let edge = on.next().filter(|_| on.next().is_none())?;
    Some(EdgeHit { edge, point: near, verified: false, on_point: true })
}

/// A saved vertex that named two pieces of one face (`F2:side:l2|F2:side:l2#[…]`), where that
/// face is one face now: a kernel that keeps a periodic face whole across its seam has no edge
/// there, so the pieces a seam split are one face. Each stem named more than once is read once,
/// and the saved point decides: the one vertex within a pick's reach of it whose faces answer
/// exactly to the names so read, each merged stem a single face of the body.
fn recover_merged_pieces_vertex(b: &ModelBody, name: &str, near: Vec3) -> Option<VertexHit> {
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let (wanted, _) = parse_vertex_wanted(name);
    let mut merged: Vec<String> = Vec::with_capacity(wanted.len());
    let mut any = false;
    for part in &wanted {
        let stem = strip_piece(part);
        if wanted.iter().filter(|w| strip_piece(w) == stem).count() > 1 {
            any = true;
            if faces_with_stem(b, stem).len() != 1 {
                return None;
            }
            if !merged.iter().any(|m| m == stem) {
                merged.push(stem.to_string());
            }
        } else {
            merged.push(part.clone());
        }
    }
    if !any {
        return None;
    }
    let parsed: Vec<(String, Option<crate::persistent_name::FaceName>)> =
        merged.iter().map(|w| (w.clone(), crate::persistent_name::FaceName::parse(w).ok())).collect();
    let vertices = naming::vertex_name_index(b);
    let faces = naming::names(b);
    let reach = pick_reach(b);
    let mut on = vertices.incident.iter().enumerate().filter(|(v, fs)| {
        b.body.vertex_point(*v).is_some_and(|p| p.is_finite() && p.dist(near) <= reach)
            && vertex_match(fs, &parsed, |face, (part, read)| crate::history_names::matches_read(&faces, face, part, read.as_ref()))
                .is_some_and(exactly)
    });
    let (vertex, _) = on.next().filter(|_| on.next().is_none())?;
    let point = b.body.vertex_point(vertex)?;
    Some(VertexHit { vertex, point, verified: false, on_point: true })
}

/// A saved vertex where two pieces of one face met a second face
/// (`F4:end|F4:side:l1#[F4:side:l2]|F4:side:l1#[F4:side:l4]`), when the feature that made the
/// faces now builds each whole ([`built_whole_by_its_maker`]; #16806: a loft split its wall at a
/// circle's quarter point, and makes one smooth wall now). That vertex is gone: its point lies
/// inside the edge between the two whole faces. The name of that edge, when exactly one edge
/// between them has the saved point `at` on its exact curve, clear of the edge's ends. No vertex
/// is taken for the one that is gone, so the caller keeps the saved point itself.
pub(crate) fn vertex_inside_whole_edge(b: &ModelBody, name: &str, at: Vec3) -> Option<String> {
    if b.body.is_mesh() || !at.is_finite() || b.body.face_count() > MAX_PROJECTION_RECOVERY_FACES || legacy_name(name).is_some() {
        return None;
    }
    let (wanted, numbered) = parse_vertex_wanted(name);
    let [p, q, r] = wanted.as_slice() else { return None };
    if numbered {
        return None;
    }
    // Two different pieces of one face, and one other face.
    let (piece, other_piece, other) = match [p, q, r].map(|part| strip_piece(part)) {
        [a, b, c] if a == b && a != c => (p, q, r),
        [a, b, c] if a == c && a != b => (p, r, q),
        [a, b, c] if b == c && a != b => (q, r, p),
        _ => return None,
    };
    let (split, second) = (strip_piece(piece), strip_piece(other));
    if piece == other_piece || piece == split || other_piece == split {
        return None;
    }
    let names = naming::names(b);
    let whole = |stem: &str| -> Option<u32> {
        let &[face] = faces_with_stem(b, stem).as_slice() else { return None };
        (names.faces.get(face)?.as_str() == stem && built_whole_by_its_maker(b, stem)).then(|| u32::try_from(face).ok()).flatten()
    };
    let (split_face, second_face) = (whole(split)?, whole(second)?);
    let tolerance = saved_point_tolerance(b);
    let topology = b.body.topology();
    let mut found = None;
    for edge in 0..topology.edge_count() {
        let between = topology.edge_face_pair(edge).is_some_and(|pair| pair == [split_face, second_face] || pair == [second_face, split_face]);
        // An edge that cannot be measured may hold the point too: then no edge is the only one.
        if between && solidcraft_kernel::edge_distance(&b.body, edge, at).ok().flatten()? <= tolerance && found.replace(edge).is_some() {
            return None;
        }
    }
    let edge = found?;
    let inside = topology.edge_vertices(edge)?.iter().all(|v| b.body.vertex_point(*v as usize).is_some_and(|end| end.dist(at) > tolerance));
    inside.then(|| format!("{split}|{second}"))
}

fn recover_numbered_projected_vertex(b: &ModelBody, name: &str, near: Vec3) -> Option<VertexHit> {
    if b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let (wanted, _) = parse_vertex_wanted(name);
    let mut numbered = false;
    let whole: Vec<&str> = wanted
        .iter()
        .map(|part| match part.rsplit_once('#') {
            Some((stem, number))
                if !stem.is_empty()
                    && strip_piece(stem) == stem
                    && !number.is_empty()
                    && !number.starts_with('0')
                    && number.bytes().all(|digit| digit.is_ascii_digit()) =>
            {
                numbered = true;
                stem
            }
            _ => part.as_str(),
        })
        .collect();
    if !numbered {
        return None;
    }
    let hit = locate_vertex(b, &whole.join("|"), near).ok().filter(|hit| hit.verified && hit.on_point)?;
    let whole_numbered = whole.iter().all(|face| faces_with_stem(b, face).len() == 1);
    // `on_point` above checks the exact vertex position against the saved pick.
    whole_numbered.then_some(hit)
}

fn parse_vertex_wanted(name: &str) -> (Vec<String>, bool) {
    if let Ok(parsed) = crate::persistent_name::EdgeName::parse(name) {
        return (parsed.faces.iter().map(ToString::to_string).collect(), parsed.tie.is_some());
    }
    let base = strip_edge_number(name);
    (split_top_level_bars(base).into_iter().map(str::to_string).collect(), base.len() != name.len())
}

/// A cap that shared its name with the other cap of its extrude in a design from before format 52
/// ([`crate::old_cap_names`]): its face on `body`, and its name and role (`bottom` or `top`) of today.
struct OldCap<'a> {
    body: &'a ModelBody,
    face: usize,
    name: String,
    role: &'static str,
}

/// The caps on `b` that shared `name`.
fn caps_sharing<'a>(b: &'a ModelBody, name: &str) -> Vec<OldCap<'a>> {
    let (core, copy) = crate::history_names::instance_suffix(name);
    let root = core.split('#').next().unwrap_or(core);
    let Some((feature, role)) = root.split_once(':').filter(|(_, role)| matches!(*role, "top" | "bottom") && !b.body.is_mesh()) else {
        return Vec::new();
    };
    let shared = format!("{feature}:{}{role}{copy}", crate::eval::SHARED_CAP_ROLE);
    let names = naming::names(b);
    let named = names.faces.iter().enumerate().filter(|(f, _)| names.info.get(*f).is_some_and(|i| i.synonyms.contains(&shared)));
    let cap = |(face, name): (usize, &String)| {
        let role = cap_role(strip_piece(name).strip_prefix(feature)?.strip_prefix(':')?);
        let role = ["bottom", "top"].into_iter().find(|known| *known == role)?;
        Some(OldCap { body: b, face, name: name.clone(), role })
    };
    named.filter_map(cap).collect()
}

/// Whether `b` has a cap that shared `name` with the other cap of its extrude ([`caps_sharing`]).
pub(crate) fn shares_cap_name(b: &ModelBody, name: &str) -> bool {
    !caps_sharing(b, &crate::persistent_name::written_now(name)).is_empty()
}

/// Today's name of the cap on one of `bodies` that `name` meant in a design from before format 52,
/// where the two caps of a two-sided extrude lying on one side of its sketch had one name (#37119).
/// `None` for a name the feature being evaluated does not have from then ([`crate::old_cap_names`]).
///
/// The number after the name says it: `F2:bottom#1` was the lower one, `F2:bottom#2` the upper. It holds
/// after an edit that moves the caps, while both are there. A name without one (where the faces around
/// the caps told them apart) is the cap that the saved point lies on, whichever body has it.
pub(crate) fn face_named_as_both_caps<'a>(bodies: impl Iterator<Item = &'a ModelBody> + Clone, name: &str, pick: Option<Vec3>) -> Option<String> {
    let name = &*crate::persistent_name::written_now(name);
    if !crate::old_cap_names::is_old(name) {
        return None;
    }
    let caps: Vec<OldCap<'a>> = bodies.flat_map(|b| caps_sharing(b, name)).collect();
    let (core, copy) = crate::history_names::instance_suffix(name);
    let (root, told) = core.split_at(core.find('#').unwrap_or(core.len()));
    let (number, around) = told.strip_prefix('#').map_or(("", told), |told| told.split_at(told.find('#').unwrap_or(told.len())));
    let numbered = match number {
        "1" => Some("bottom"),
        "2" => Some("top"),
        _ => None,
    }
    .filter(|_| ["bottom", "top"].iter().all(|role| caps.iter().any(|cap| cap.role == *role)));
    let meant: Vec<&OldCap> = caps.iter().filter(|cap| numbered.is_none_or(|role| cap.role == role)).collect();
    let one = |found: Vec<&&OldCap>| {
        let names: std::collections::BTreeSet<&str> = found.into_iter().map(|cap| cap.name.as_str()).collect();
        names.first().filter(|_| names.len() == 1).map(|name| name.to_string())
    };
    if numbered.is_some()
        && let Some(only) = one(meant.iter().collect())
    {
        return Some(only);
    }
    let picked = |cap: &&&OldCap| {
        let on = |p| cap.body.body.point_lies_on_face(cap.face, p, saved_point_tolerance(cap.body));
        pick.filter(|p| p.is_finite()).is_some_and(|p| on(p).is_ok_and(|on| on.is_some()))
    };
    one(meant.iter().filter(picked).collect()).or_else(|| {
        // A piece of the cap the number says, told apart from the others by the faces around it.
        let feature = root.split(':').next()?;
        numbered.filter(|_| !around.is_empty()).map(|role| format!("{feature}:{role}{around}{copy}"))
    })
}

/// A cap's role without the pattern instance after it (`top` of `top@F9.1`).
fn cap_role(role: &str) -> &str {
    role.split('@').next().unwrap_or(role)
}

/// An edge's or vertex's name with each cap in it named as today ([`face_named_as_both_caps`]);
/// `None` when that changes nothing.
fn with_own_cap_names(b: &ModelBody, name: &str, near: Vec3) -> Option<String> {
    let faces = strip_edge_number(name);
    let parts = split_top_level_bars(faces);
    let now: Vec<Option<String>> = parts.iter().map(|part| face_named_as_both_caps(std::iter::once(b), part, Some(near))).collect();
    if now.iter().all(Option::is_none) {
        return None;
    }
    let mut parts: Vec<&str> = parts.iter().zip(&now).map(|(part, now)| now.as_deref().unwrap_or(part)).collect();
    parts.sort_unstable();
    Some(format!("{}{}", parts.join("|"), name.get(faces.len()..).unwrap_or_default()))
}

pub(crate) fn split_top_level_bars(s: &str) -> Vec<&str> {
    let (mut parts, mut start, mut depth) = (Vec::new(), 0usize, 0usize);
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'(' | b'[' => depth = depth.saturating_add(1),
            b')' | b']' => depth = depth.saturating_sub(1),
            b'|' if depth == 0 => {
                parts.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

const MAX_VERTEX_INCIDENT: usize = 64;

/// Best 1-to-1 bottleneck match between a vertex's incident faces `fs` and the wanted face list
/// `wanted`, maximizing the weakest individual face match.
fn vertex_match<T>(fs: &[u32], wanted: &[T], level: impl Fn(usize, &T) -> Option<Match>) -> Option<Match> {
    let k = wanted.len();
    if k == 0 || fs.len() != k || k > MAX_VERTEX_INCIDENT {
        return None;
    }
    let mut rows: Vec<Vec<(usize, Match)>> = Vec::with_capacity(k);
    let mut col_hit = vec![false; k];
    for part in wanted {
        let mut opts = Vec::new();
        for (ci, f) in fs.iter().enumerate() {
            if let Some(m) = level(*f as usize, part) {
                col_hit[ci] = true;
                opts.push((ci, m));
            }
        }
        if opts.is_empty() {
            return None;
        }
        opts.sort_by_key(|a| std::cmp::Reverse(a.1));
        rows.push(opts);
    }
    if col_hit.iter().any(|hit| !*hit) {
        return None;
    }
    // Search fewest-option rows first so high-degree polygon corners resolve in linear time.
    let mut order: Vec<usize> = (0..k).collect();
    order.sort_by_key(|&r| rows[r].len());
    let mut used = vec![false; k];
    let mut best: Option<Match> = None;
    match_assign(&rows, &order, 0, &mut used, None, &mut best);
    best
}

fn match_assign(rows: &[Vec<(usize, Match)>], order: &[usize], depth: usize, used: &mut [bool], cur_min: Option<Match>, best: &mut Option<Match>) {
    if depth == order.len() {
        *best = (*best).max(cur_min);
        return;
    }
    let row = &rows[order[depth]];
    for &(col, level) in row {
        if used[col] {
            continue;
        }
        let next_min = Some(cur_min.map_or(level, |m| m.min(level)));
        if best.is_some_and(|b| next_min.is_some_and(|n| n <= b)) {
            continue;
        }
        used[col] = true;
        match_assign(rows, order, depth + 1, used, next_min, best);
        used[col] = false;
    }
}

fn resuffixed_vertex(
    body: &solidcraft_kernel::Body,
    incident: &[Vec<u32>],
    faces: &Names,
    wanted: &[(String, Option<crate::persistent_name::FaceName>)],
    reach: f64,
    near: Vec3,
) -> Option<usize> {
    if !near.is_finite() || wanted.is_empty() {
        return None;
    }
    let side = |f: usize, (x, x_parsed): &(String, Option<crate::persistent_name::FaceName>)| -> Option<bool> {
        let level = crate::history_names::matches_read(faces, f, x, x_parsed.as_ref())?;
        if exactly(level) {
            let resuffixed = level == Match::Piece && qualified(x) && faces.faces.get(f).is_some_and(|n| !crate::history_names::descends(n, x));
            return Some(resuffixed);
        }
        (level == Match::Stem && qualified(x) && (faces.faces.get(f).is_some_and(|n| qualified(n)) || unique_resuffixed_on_body(faces, x) == Some(f)))
            .then_some(true)
    };
    let mut on = incident.iter().enumerate().filter_map(|(v, fs)| {
        let pt = body.vertex_point(v)?;
        if !pt.is_finite() || pt.dist(near) > reach || fs.len() != wanted.len() || fs.len() > MAX_VERTEX_INCIDENT {
            return None;
        }
        let mut rows: Vec<Vec<(usize, bool)>> = Vec::with_capacity(wanted.len());
        for w in wanted {
            let opts: Vec<(usize, bool)> = fs.iter().enumerate().filter_map(|(ci, f)| side(*f as usize, w).map(|r| (ci, r))).collect();
            if opts.is_empty() {
                return None;
            }
            rows.push(opts);
        }
        let mut used = vec![false; fs.len()];
        fn can_assign(rows: &[Vec<(usize, bool)>], depth: usize, used: &mut [bool], saw_resuffixed: bool) -> bool {
            if depth == rows.len() {
                return saw_resuffixed;
            }
            for &(col, r) in &rows[depth] {
                if !used[col] {
                    used[col] = true;
                    let ok = can_assign(rows, depth + 1, used, saw_resuffixed || r);
                    used[col] = false;
                    if ok {
                        return true;
                    }
                }
            }
            false
        }
        can_assign(&rows, 0, &mut used, false).then_some(v)
    });
    on.next().filter(|_| on.next().is_none())
}

fn renamed_vertex(body: &solidcraft_kernel::Body, incident: &[Vec<u32>], faces: &Names, wanted: &[String], reach: f64, near: Vec3) -> Option<usize> {
    if !near.is_finite() || wanted.len() < 2 {
        return None;
    }
    let count = faces.faces.len();
    let found = |x: &str| {
        let mut hits = (0..count).filter(|f| crate::history_names::matches(faces, *f, x).is_some_and(exactly));
        hits.next().filter(|_| hits.next().is_none())
    };
    let lost = |y: &str| {
        crate::persistent_name::made_by(y)
            .filter(|id| faces.faces.iter().any(|f| crate::persistent_name::made_by(f) == Some(*id)))
            .filter(|_| (0..count).all(|f| crate::history_names::matches(faces, f, y).is_none()))
    };
    // Exactly one face is lost while its feature still exists on the body, and all remaining faces are found.
    let mut kept_faces: Vec<usize> = Vec::with_capacity(wanted.len() - 1);
    let mut lost_by: Option<u64> = None;
    for w in wanted {
        if let Some(f) = found(w)
            && !kept_faces.contains(&f)
        {
            kept_faces.push(f);
        } else if lost_by.is_none()
            && let Some(id) = lost(w)
        {
            lost_by = Some(id);
        } else {
            return None;
        }
    }
    let lost_by = lost_by?;
    let made_by = |f: usize| faces.faces.get(f).and_then(|name| crate::persistent_name::made_by(name));
    let mut on = incident.iter().enumerate().filter_map(|(v, fs)| {
        let pt = body.vertex_point(v)?;
        if !pt.is_finite() || pt.dist(near) > reach || fs.len() != wanted.len() {
            return None;
        }
        let bounds_kept = kept_faces.iter().all(|k| fs.iter().any(|f| *f as usize == *k));
        let replaced = fs.iter().any(|f| !kept_faces.contains(&(*f as usize)) && made_by(*f as usize) == Some(lost_by));
        (bounds_kept && !replaced).then_some(v)
    });
    on.next().filter(|_| on.next().is_none())
}

/// Whether a face found at `level` is exactly the face a name named: the very name (or another
/// name of that very face: a face its feature made from several roles has each), or the named
/// piece told apart by the faces around it. A face the named one was merged into, or a face of
/// the same stem, is not.
fn exactly(level: Match) -> bool {
    matches!(level, Match::Exact | Match::Piece)
}

/// How far from an edge a picked point may lie and still be on it.
pub fn pick_reach(b: &ModelBody) -> f64 {
    (b.body.size() * 2e-3).max(1e-3)
}

/// A body's edges as [`locate_edge`] reads them, by their index in the body's edge order: the
/// faces each separates, whether a point lies on one, and its middle. A B-rep's come from its
/// exact topology, the one its edge names are built from ([`naming::edge_names_from`]), and its
/// exact curves, so the answer does not depend on how the display mesh draws them. An imported
/// mesh body has no exact edges: its edges are its mesh's, whose polylines its names follow.
struct LookupEdges<'a> {
    b: &'a ModelBody,
    /// A mesh body's mesh (`None` for a B-rep).
    mesh_body: Option<Arc<Mesh>>,
    /// A B-rep's edge faces ([`LookupEdges::faces`]), read once a name needs them all.
    brep_faces: std::cell::OnceCell<Vec<Vec<u32>>>,
}

impl<'a> LookupEdges<'a> {
    fn of(b: &'a ModelBody) -> Self {
        LookupEdges { b, mesh_body: mesh_body_edges(b), brep_faces: std::cell::OnceCell::new() }
    }

    /// The faces edge `i` separates, each once, in the order of the edge's uses; `None` past the
    /// edges.
    fn faces_of(&self, i: usize) -> Option<Vec<u32>> {
        if let Some(m) = &self.mesh_body {
            return m.edge_faces.get(i).cloned();
        }
        let topology = self.b.body.topology();
        (i < topology.edge_count()).then(|| topology.edge_faces(i).into_iter().filter_map(|f| u32::try_from(f).ok()).collect())
    }

    /// The faces of every edge, as [`LookupEdges::faces_of`] gives them.
    fn faces(&self) -> &[Vec<u32>] {
        if let Some(m) = &self.mesh_body {
            return &m.edge_faces;
        }
        self.brep_faces.get_or_init(|| (0..self.b.body.topology().edge_count()).filter_map(|i| self.faces_of(i)).collect())
    }

    /// Whether the picked point `near` lies on edge `i`, within a pick's reach ([`pick_reach`]):
    /// on a B-rep, of its exact curve as [`solidcraft_kernel::edge_distance`] measures it, and of
    /// its display polyline if the kernel gives no distance or refuses the query
    /// ([`unmeasured_edge_near`]); on a mesh body, of its polyline. A stopped query ends the lookup.
    fn near(&self, i: usize, near: Vec3) -> solidcraft_kernel::Result<bool> {
        match self.measured_near(i, near) {
            Err(e) if !matches!(e, solidcraft_kernel::KernelError::Stopped(_)) => self.near_polyline(i, near),
            measured => measured,
        }
    }

    /// [`LookupEdges::near`], but a query the kernel refuses is its error, not the polyline's answer.
    fn measured_near(&self, i: usize, near: Vec3) -> solidcraft_kernel::Result<bool> {
        match &self.mesh_body {
            Some(m) => Ok(edge_near(self.b, &m.edges, i, near)),
            None => match solidcraft_kernel::edge_distance(&self.b.body, i, near)? {
                Some(d) => Ok(d < pick_reach(self.b)),
                None => self.near_polyline(i, near),
            },
        }
    }

    /// [`unmeasured_edge_near`], unless the lookup was cancelled.
    fn near_polyline(&self, i: usize, near: Vec3) -> solidcraft_kernel::Result<bool> {
        if solidcraft_kernel::stop_token().is_some_and(|token| token.is_cancelled())
            || solidcraft_kernel::watch::cancelled()
            || crate::progress::cancelled()
        {
            return Err(solidcraft_kernel::KernelError::Stopped("edge lookup cancelled".into()));
        }
        Ok(unmeasured_edge_near(self.b, i, near))
    }

    /// The middle of edge `i`: on a B-rep, the middle of its parameter interval on its exact curve
    /// (the curve the kernel holding the body gives), so an operation handed this point finds the
    /// edge exactly; the middle of the display polyline stands off a curved edge by up to the
    /// mesh's chord. A mesh body's edge, along its polyline.
    fn middle(&self, i: usize) -> Option<Vec3> {
        match &self.mesh_body {
            Some(m) => edge_mid(&m.edges, i),
            None => solidcraft_kernel::edge_middle(&self.b.body, i).ok().flatten(),
        }
    }
}

/// Whether [`locate_edge`] takes the picked point `near` to lie on edge `i` of body `b`; `None`
/// where that could not be measured.
pub(crate) fn pick_on_edge(b: &ModelBody, i: usize, near: Vec3) -> Option<bool> {
    LookupEdges::of(b).measured_near(i, near).ok()
}

/// An imported mesh body's mesh, whose edges are the body's edges; `None` for a B-rep.
pub(crate) fn mesh_body_edges(b: &ModelBody) -> Option<Arc<Mesh>> {
    b.body.is_mesh().then(|| b.mesh())
}

/// Whether the picked point `near` lies within a pick's reach of the display polyline of edge `i`
/// of B-rep `b`, when [`solidcraft_kernel::edge_distance`] gives no distance or refuses the query.
/// This preserves the lookup's earlier answer for seams, poles and failed measurements. A stopped
/// or cancelled query skips this fallback.
fn unmeasured_edge_near(b: &ModelBody, i: usize, near: Vec3) -> bool {
    let reach = pick_reach(b);
    b.edge_view().edges.get(i).is_some_and(|e| e.windows(2).any(|w| near.dist_to_segment(w[0], w[1]) < reach))
}

/// Whether the picked point `near` lies on edge `i` of body `b`, whose edges' polylines are
/// `edges`: then a reference keeps it.
fn edge_near(b: &ModelBody, edges: &[Vec<Vec3>], i: usize, near: Vec3) -> bool {
    edges.get(i).is_some_and(|e| e.windows(2).any(|w| near.dist_to_segment(w[0], w[1]) < pick_reach(b)))
}

/// The edge of body `b` whose exact curve passes through the picked point `near` (see
/// [`exact_edge_through`]), by its index in the body's edge view `m`: its edges are the B-rep's,
/// in its order, and the edge's faces are checked too.
fn edge_through(b: &ModelBody, m: &EdgeView, near: Vec3) -> Option<usize> {
    let i = exact_edge_through(b, near)?;
    let sorted = |mut fs: Vec<u32>| {
        fs.sort_unstable();
        fs.dedup();
        fs
    };
    let same_faces = sorted(b.body.topology().edge_uses(i)?.map(|u| u.face).collect()) == sorted(m.edge_faces.get(i)?.clone());
    same_faces.then_some(i)
}

/// The edge of body `b` whose exact curve passes through the picked point `near`, by its index
/// in the body's edge order. A point at an end of the edge is on the edges that meet there as
/// well, so it names none. `None` too for a mesh body, a point that is not finite, or a point a
/// pick's reach from every edge but a periodic face's seam or a pole.
fn exact_edge_through(b: &ModelBody, near: Vec3) -> Option<usize> {
    let reach = pick_reach(b);
    let (d, i) = solidcraft_kernel::comb_edge_near(&b.body, near).ok().flatten()?;
    let ends = b.body.topology().edge_vertices(i)?;
    let clear_of_ends = ends.iter().all(|v| b.body.vertex_point(*v as usize).is_some_and(|p| p.dist(near) > reach));
    (d <= reach && clear_of_ends).then_some(i)
}

/// The edge a stored edge name `wanted` (without its number) meant when no edge's faces answer to
/// it at all: one of its two faces is still found exactly, the other finds no face although the
/// feature that named it still made faces of body `b`, and the reference's point `near` lies on an
/// edge of the face still found, clear of its ends (see [`exact_edge_through`]). Then the point says
/// which edge this is: that feature may have named the face differently once (a design saved when
/// a round wall took the name of a later join's face), and the face may also be gone while the
/// feature stays (a shorter tab); either way the edge the pick lies on is taken. Not where that
/// edge's other face is one the same feature made: its face there was replaced (a sketch line
/// swapped for another), and the reference asks again. A face whose feature made nothing on the
/// body was removed with it, and so is the name. The point must be the
/// reference's own pick: a caller that passes a point on another edge cannot take what this finds.
/// Whether feature `fid` that made/modified body `b` is a revolve feature.
fn feature_is_revolve(b: &ModelBody, fid: u64) -> bool {
    history_feature(b, fid).is_some_and(|f| matches!(f.kind, FeatureKind::Revolve { .. } | FeatureKind::SurfaceRevolve { .. }))
}

/// Whether feature `fid` that made/modified body `b` is a sheet metal feature.
fn feature_is_sheet(b: &ModelBody, fid: u64) -> bool {
    history_feature(b, fid).is_some_and(|f| f.kind.is_sheet())
}

/// Feature `fid` in the history of body `b`: the features that made or changed it, latest first.
fn history_feature(b: &ModelBody, fid: u64) -> Option<&crate::Feature> {
    history_origin(b, fid).map(|o| &o.feature)
}

/// [`history_feature`] with the model just before the feature.
fn history_origin(b: &ModelBody, fid: u64) -> Option<&naming::NamingOrigin> {
    let mut origin = b.names.origin.as_deref();
    while let Some(o) = origin {
        if o.feature.id == fid {
            return Some(o);
        }
        origin = o
            .before
            .bodies
            .iter()
            .find(|prev| prev.name == b.name)
            .and_then(|prev| prev.names.origin.as_deref())
            .or_else(|| o.before.bodies.iter().find_map(|prev| prev.names.origin.as_deref()));
    }
    None
}

fn renamed_edge(b: &ModelBody, faces: &Names, wanted: &str, near: Vec3) -> Option<usize> {
    let count = faces.faces.len();
    let found = |x: &str| {
        let mut hits = (0..count).filter(|f| crate::history_names::matches(faces, *f, x).is_some_and(exactly));
        hits.next().filter(|_| hits.next().is_none())
    };
    let lost = |y: &str| {
        let id = crate::persistent_name::made_by(y)?;
        let has_feature = faces.faces.iter().any(|f| crate::persistent_name::made_by(f) == Some(id));
        if !has_feature {
            return None;
        }
        let is_revolve = feature_is_revolve(b, id);
        let lost_face = if is_revolve {
            (0..count).all(|f| !crate::history_names::matches(faces, f, y).is_some_and(exactly))
        } else {
            (0..count).all(|f| crate::history_names::matches(faces, f, y).is_none())
        };
        lost_face.then_some(id)
    };
    // Every way the name splits into two face names (a face name may hold `|` itself); they must
    // agree on the face still found.
    let mut kept: Vec<(usize, u64, &str)> = Vec::new();
    for (x, y) in face_splits(wanted) {
        for (x, y) in [(x, y), (y, x)] {
            if let Some((hit_f, hit_id)) = found(x).filter(|f| kept.iter().all(|(k, _, _)| k != f)).zip(lost(y)) {
                kept.push((hit_f, hit_id, y));
            }
        }
    }
    let &[(face, lost_by, lost_name)] = kept.as_slice() else { return None };
    let edge = exact_edge_through(b, near)?;
    let uses: Vec<usize> = b.body.topology().edge_uses(edge)?.map(|u| u.face as usize).collect();
    let made_by = |f: usize| faces.faces.get(f).and_then(|name| crate::persistent_name::made_by(name));
    let bounds_face = uses.contains(&face);
    let other = uses.iter().copied().find(|&f| f != face);
    let same_feature = other.and_then(made_by) == Some(lost_by);
    let is_revolve = feature_is_revolve(b, lost_by);
    let side_migration =
        same_feature && is_revolve && (qualified(lost_name) || other.and_then(|f| faces.faces.get(f)).is_some_and(|n| n.contains(":side:")));
    let replaced = same_feature && !side_migration;
    (bounds_face && !replaced).then_some(edge)
}

/// The edge a stored edge name `wanted` (without its number) meant when the walls of joined copies
/// were one face named after one of the copies (`F2:side:s1@F4.1` for the walls of `@F4.1` and
/// `@F4.1@F5.1`) and each copy's wall is a face of its own now (APP-108): the edge the reference's
/// point `near` lies on, clear of its ends (see [`exact_edge_through`]), where one of its faces is
/// the name's other face exactly and the other is the named wall on that face's own copy (see
/// [`wall_on_copy_of`]). Only the saved point's own edge is taken, never one elsewhere.
fn stacked_copy_edge(b: &ModelBody, faces: &Names, wanted: &str, near: Vec3) -> Option<usize> {
    let name = crate::persistent_name::EdgeName::parse(wanted).ok()?;
    let [x, y] = name.faces.as_slice() else { return None };
    let edge = exact_edge_through(b, near)?;
    let [f, g] = b.body.topology().edge_face_pair(edge)?;
    let meant = |kept: &crate::persistent_name::FaceName, wall: &crate::persistent_name::FaceName, f: u32, g: u32| {
        crate::history_names::matches(faces, f as usize, &kept.to_string()).is_some_and(exactly)
            && faces
                .faces
                .get(g as usize)
                .and_then(|n| crate::persistent_name::FaceName::parse(n).ok())
                .is_some_and(|now| wall_on_copy_of(wall, &now, kept))
    };
    [(x, y), (y, x)].into_iter().any(|(kept, wall)| meant(kept, wall, f, g) || meant(kept, wall, g, f)).then_some(edge)
}

/// Whether face `now` is the face `wall` names, on the copy that `kept` is on: the same face of
/// the same feature, `wall` on an earlier copy of it (or on none). A blend's face is, when the edge
/// it rounds has one face the same in both names and the other is such a wall beside it.
fn wall_on_copy_of(wall: &crate::persistent_name::FaceName, now: &crate::persistent_name::FaceName, kept: &crate::persistent_name::FaceName) -> bool {
    use crate::persistent_name::{Base, FaceName, Rounds, Suffix};
    let (wall, now) = (wall.stem(), now.stem());
    let copies = |n: &FaceName| {
        let copy = |s: &Suffix| match s {
            Suffix::Copy { feature, instance } => Some((*feature, *instance)),
            Suffix::Piece(_) | Suffix::Numbered(_) => None,
        };
        n.suffixes.iter().filter_map(copy).collect::<Vec<_>>()
    };
    let pieces = |n: &FaceName| n.suffixes.iter().filter(|s| !matches!(s, Suffix::Copy { .. })).cloned().collect::<Vec<_>>();
    if wall.base == now.base {
        // One face of several copies' walls has the first copy's name, so only an earlier copy's name
        // can stand for a later one's wall: never the other way (copies moved apart can bring another
        // copy's edge under the saved point), nor beside a face of no copy (a patterned hole's rim on
        // a plate).
        let on = copies(kept);
        return pieces(&wall) == pieces(&now) && copies(&wall) < copies(&now) && copies(&now) == on;
    }
    let (Base::Blend { feature: a, rounds: Rounds::Edge(was) }, Base::Blend { feature: b, rounds: Rounds::Edge(is) }) = (&wall.base, &now.base)
    else {
        return false;
    };
    let ([p, q], [r, t]) = (was.faces.as_slice(), is.faces.as_slice()) else { return false };
    let beside = |same: &FaceName, other: &FaceName, face: &FaceName, wall_now: &FaceName| same == face && wall_on_copy_of(other, wall_now, same);
    a == b && wall.suffixes == now.suffixes && (beside(p, q, r, t) || beside(p, q, t, r) || beside(q, p, r, t) || beside(q, p, t, r))
}

/// The edge that took the place of a stored edge name's edge once that edge is gone although
/// both its faces are still there: an upstream edit moved a cut so that one of them no longer
/// meets the other (a window in a wall moved up off the floor it used to open onto: its corner
/// there now lies between two of its own sides). A blend of that corner means the corner, not
/// whatever the old pick `near` now lies on (often a vertex where three edges meet, or a long
/// edge nearby). The edge taken is a straight crease between two flat faces, one of them a face
/// the name gives exactly ([`exactly`]) and the other made by the same feature, running along
/// `dir` (the picked edge's direction), not one of `taken` (the edges the blend's other references
/// found), and nearest `near`, within a quarter of the body's size. `None` for a curved edge (`dir`
/// zero), a name saved before format 14, a mesh body, a name one of whose faces no longer exists
/// (that is [`renamed_edge`]'s), two faces that still meet somewhere (a split edge's pieces), or an
/// edge another feature covered: never an edge against another feature's face. Never a seam where
/// a round meets a wall tangent (#775). The caller says the name moved.
pub fn successor_edge(b: &ModelBody, name: &str, near: Vec3, dir: Vec3, taken: &[usize]) -> Option<EdgeHit> {
    // A curved edge's `dir` is zero, which is parallel to nothing, not even itself.
    let parallel = |a: Vec3, b: Vec3| solidcraft_kernel::directions_parallel(a, b, 1e-3);
    if !parallel(dir, dir) || legacy_name(name).is_some() || b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let topology = b.body.topology();
    let faces = naming::names(b);
    let count = faces.faces.len();
    let wanted = strip_edge_number(name);
    let answers = |f: usize, x: &str| crate::history_names::matches(&faces, f, x).is_some_and(exactly);
    // The ways the name splits into two face names that are both still on the body (a face name
    // may hold `|` itself).
    let mut pairs: Vec<(&str, &str)> = Vec::new();
    for (x, y) in face_splits(wanted) {
        if (0..count).any(|f| answers(f, x)) && (0..count).any(|f| answers(f, y)) {
            pairs.push((x, y));
        }
    }
    // The two faces still meet: the edge was split, or is numbered among others between them, and
    // which of those the blend meant is not this guess's to make (#13332).
    let between = |fa: u32, fb: u32, (x, y): (&str, &str)| {
        (answers(fa as usize, x) && answers(fb as usize, y)) || (answers(fa as usize, y) && answers(fb as usize, x))
    };
    let still_meet = (0..topology.edge_count()).any(|i| topology.edge_face_pair(i).is_some_and(|[fa, fb]| pairs.iter().any(|&p| between(fa, fb, p))));
    if pairs.is_empty() || still_meet {
        return None;
    }
    // Face `f` answers to a face of the name, and face `g` was made by the same feature: the
    // edge between them is that feature's own corner, never one against another feature's face.
    let made_by = |f: u32| faces.faces.get(f as usize).and_then(|n| crate::persistent_name::made_by(n));
    let own = |f: u32, g: u32| {
        pairs
            .iter()
            .flat_map(|&(x, y)| [x, y])
            .any(|x| answers(f as usize, x) && made_by(g).is_some_and(|m| crate::persistent_name::made_by(x) == Some(m)))
    };
    let named = |fa: u32, fb: u32| own(fa, fb) || own(fb, fa);
    let plane = |f: u32| match solidcraft_kernel::face_surface(&b.body, f as usize) {
        Some(solidcraft_kernel::FaceSurface::Plane { normal, .. }) => Some(Vec3::from(normal)),
        _ => None,
    };
    let crease = |fa: u32, fb: u32| plane(fa).zip(plane(fb)).is_some_and(|(na, nb)| !parallel(na, nb));
    let reach = (b.body.size() * 0.25).max(1e-3);
    let mut best: Option<(f64, usize)> = None;
    for i in 0..topology.edge_count() {
        let Some([fa, fb]) = topology.edge_face_pair(i) else { continue };
        if taken.contains(&i) || !named(fa, fb) || !crease(fa, fb) {
            continue;
        }
        // A straight edge along `dir`, read from its exact curve.
        let Ok((_, d)) = solidcraft_kernel::datum::edge_line(&b.body, i) else { continue };
        if !parallel(d, dir) {
            continue;
        }
        let Some(dist) = solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten() else { continue };
        if dist <= reach && best.is_none_or(|(bd, _)| dist < bd) {
            best = Some((dist, i));
        }
    }
    let (_, i) = best?;
    let point = solidcraft_kernel::edge_middle(&b.body, i).ok().flatten()?;
    Some(EdgeHit { edge: i, point, verified: false, on_point: false })
}

/// The faces sharing an edge with a wall that a later feature made and that the qualifier of face
/// name `x` leads to: a listed face and the faces of its feature joined to it (a slot's other wall,
/// through its floor, but not another slot of the same feature).
fn beside_listed_walls(faces: &Names, edge_faces: &[Vec<u32>], x: &str) -> std::collections::HashSet<usize> {
    use crate::history_names::instance_suffix;
    use crate::persistent_name::{made_by, written_now};
    let mut beside = std::collections::HashSet::new();
    let written = written_now(x);
    let (core, at) = instance_suffix(&written);
    let Some((_, listed)) = crate::piece_names::piece_parts(core) else { return beside };
    let mut next_to: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for fs in edge_faces {
        if let [a, b] = fs.as_slice() {
            next_to.entry(*a as usize).or_default().push(*b as usize);
            next_to.entry(*b as usize).or_default().push(*a as usize);
        }
    }
    let own = made_by(x);
    for entry in listed {
        let (entry_core, entry_at) = instance_suffix(entry);
        let maker = made_by(entry_core);
        // The split face's own feature is not a cut across it: every piece borders its sides.
        if maker == own {
            continue;
        }
        let mut todo: Vec<usize> = (0..faces.faces.len())
            .filter(|&f| {
                faces.faces.get(f).is_some_and(|n| {
                    let today = written_now(n);
                    let (face_core, face_at) = instance_suffix(&today);
                    strip_piece(face_core) == strip_piece(entry_core) && (face_at == entry_at || face_at == at)
                })
            })
            .collect();
        let mut joined: std::collections::HashSet<usize> = todo.iter().copied().collect();
        while let Some(wall) = todo.pop() {
            for &g in next_to.get(&wall).into_iter().flatten() {
                beside.insert(g);
                if faces.faces.get(g).is_some_and(|n| made_by(n) == maker) && joined.insert(g) {
                    todo.push(g);
                }
            }
        }
    }
    beside
}

/// The edge a stored edge name `wanted` (without its number) meant when one of its faces is named
/// with the faces around it (`F44:top#[F43:side:l7]`) and those are now others: the face is still
/// there under its stem, but its qualifier changed, dropped off (became bare stem, numbered tie,
/// or whole again when an unrelated neighbour elsewhere on the face was edited or deleted), or
/// several faces answer to it (a join over another extrude's footprint names the walls it joins
/// differently, and can leave two faces of that stem). The candidates are the edges between faces
/// answering to the name's two faces (`edge_faces` holds each edge's faces, by its index in the
/// body's edge order): each exactly (see [`exactly`]) or, for a face named with its qualifier, by
/// its stem when:
/// - the face is still split into multiple pieces on the body (whether qualified, bare stem, or
///   numbered tie),
/// - the face still carries a qualifier or uniquely matches by neighbour overlap,
/// - the qualifier lists only indices and the face still borders an unverified index-named
///   face or a sphere side that used to have such a name (#19455), or
/// - the face became whole again without un-splitting this edge: no missing entry is a Split Face
///   role or index-only qualifier, and either the edge's other face itself was listed in the
///   qualifier (with at least one surviving neighbour) or the edge's other face was created after
///   this face and after every missing qualifier face (so the missing neighbour came from an
///   earlier unrelated split of this face before the other face existed), or
/// - the face became a unique verified whole cylinder or cone with the same stem and pattern
///   instance. Missing blend neighbours then need not survive, but the saved point must still
///   lie on the exact edge; this case alone never supports a moved pick (#9267).
///
/// At least one side must answer by a qualifier that is not that face's own (a piece of the named
/// face split since is not a renamed face: the edge split with it and the name asks again). Of
/// those candidates, the one edge whose exact curve the reference's point `near` lies on (within
/// the pick reach, as [`solidcraft_kernel::edge_distance`] measures it) is taken; when `near` lies
/// on none and `allow_moved` is set, a single unique candidate backed by surviving qualifier
/// context is taken so upstream edits that shift the edge also preserve it. None or several, and
/// the name finds nothing.
fn resuffixed_edge(
    b: &ModelBody,
    edge_faces: &[Vec<u32>],
    faces: &Names,
    wanted: &str,
    near: Vec3,
    allow_moved: bool,
    line_only: bool,
) -> Option<(usize, bool)> {
    if b.body.is_mesh() || (!allow_moved && !near.is_finite()) {
        return None;
    }
    let beside_index = beside_index_named(b, faces);
    let mut resuffixed_cache: std::collections::HashMap<&str, Option<usize>> = std::collections::HashMap::new();
    let mut stem_counts: std::collections::HashMap<(String, String), usize> = std::collections::HashMap::new();
    for own in faces.faces.iter() {
        let today = crate::persistent_name::written_now(own);
        let (core, at) = crate::history_names::instance_suffix(&today);
        *stem_counts.entry((strip_piece(core).to_string(), at.to_string())).or_default() += 1;
    }
    let splits = face_splits(wanted);
    // The (face name, other face name) pairs whose listed neighbours all still border faces
    // that answer to the name (what told the piece apart is all accounted for), each with the
    // faces beside the listed cuts' walls.
    let mut bordered: std::collections::HashMap<(&str, &str), std::collections::HashSet<usize>> = std::collections::HashMap::new();
    for &(x, y) in &splits {
        for (part, other) in [(x, y), (y, x)] {
            if qualified(part) {
                resuffixed_cache.entry(part).or_insert_with(|| unique_resuffixed_on_body(faces, part));
                let unmet = (0..faces.faces.len())
                    .filter_map(|f| crate::history_names::qualifier_status(faces, f, part, other))
                    .map(|s| s.missing)
                    .reduce(|mut unmet, missing| {
                        unmet.retain(|m| missing.contains(m));
                        unmet
                    });
                if unmet.is_some_and(|unmet| unmet.is_empty()) {
                    bordered.insert((part, other), beside_listed_walls(faces, edge_faces, part));
                }
            }
        }
    }
    let whole_edge_context = |status: &crate::history_names::QualifierStatus, x: &str, other_face: &str| -> Option<bool> {
        if told_apart_by_index_only(x) || status.missing.iter().any(|m| crate::history_names::is_piece_role(m)) {
            return None;
        }
        if status.lists_other && status.matched > 0 {
            return Some(true);
        }
        let x_maker = crate::persistent_name::made_by(x)?;
        let other_maker = crate::persistent_name::made_by(other_face)?;
        if other_maker > x_maker
            && !status.missing.is_empty()
            && status.missing.iter().all(|m| crate::persistent_name::made_by(m).is_some_and(|mid| mid < other_maker))
        {
            return Some(status.matched > 0);
        }
        None
    };
    // Older kernels split a round wall at neighbouring blend faces. When those
    // pieces now form one verified wall, their old qualifiers no longer have
    // neighbours to match (#9267). Keep the pattern instance, discard only
    // piece suffixes, and require the saved pick on one exact edge below.
    // This is deliberately unsupported for a moved pick.
    let whole_round = |f: usize, x: &str| -> Option<(bool, bool)> {
        use crate::persistent_name::{FaceName, Suffix};
        let today = crate::persistent_name::written_now(faces.faces.get(f)?);
        let mut saved = FaceName::parse(x).ok()?;
        saved.suffixes.retain(|s| matches!(s, Suffix::Copy { .. }));
        let stem = saved.to_string();
        if stem != today || !faces.verified(f) || faces_with_stem(b, &stem).as_slice() != [f] {
            return None;
        }
        matches!(
            solidcraft_kernel::face_surface(&b.body, f)?,
            solidcraft_kernel::FaceSurface::Cylinder { .. } | solidcraft_kernel::FaceSurface::Cone { .. }
        )
        .then_some((true, false))
    };
    // How face `f` answers to face name `x` on an edge shared with `other_face`:
    // `Some((resuffixed, context_supported))`, where `resuffixed` is true when `f` answered by a
    // qualifier that is not its own, and `context_supported` is true when surviving qualifier
    // neighbours (or an exact/descending match) back it even if the edge moved.
    let side = |f: usize, x: &str, other_face: &str, any_piece: bool| -> Option<(bool, bool)> {
        let Some(level) = crate::history_names::matches(faces, f, x) else {
            // A copy's wall split after it was copied (`F2:side@F3.1#[…]`) has its copy before the
            // piece, so the whole wall (`F2:side@F3.1`) doesn't answer to it at all.
            return qualified(x).then(|| whole_round(f, x)).flatten();
        };
        if exactly(level) {
            let resuffixed = level == Match::Piece && qualified(x) && faces.faces.get(f).is_some_and(|n| !crate::history_names::descends(n, x));
            return Some((resuffixed, true));
        }
        if level != Match::Stem || !qualified(x) {
            return None;
        }
        let own = faces.faces.get(f)?;
        let today = crate::persistent_name::written_now(own);
        let (core, at) = crate::history_names::instance_suffix(&today);
        let is_split = stem_counts.get(&(strip_piece(core).to_string(), at.to_string())).copied().unwrap_or(0) > 1;
        let status = crate::history_names::qualifier_status(faces, f, x, other_face);
        let has_overlap = status.as_ref().is_some_and(|s| s.matched > 0 && !s.missing.iter().any(|m| crate::history_names::is_piece_role(m)));
        let unqualified_piece = || told_apart_by_index_only(x) && beside_index.get(f).copied().unwrap_or(false);
        if is_split {
            // A piece beside none of the listed neighbours, while the others are beside all of
            // them, is across a cut when it borders another wall of that cut: the pick alone
            // would cross to the far side. One that borders no such wall is a middle piece
            // that later cuts left on the picked side.
            let across = bordered.get(&(x, other_face)).is_some_and(|beside| beside.contains(&f));
            let elsewhere = !any_piece && across && status.as_ref().is_some_and(|s| s.matched == 0);
            return (!elsewhere).then_some((true, has_overlap));
        }
        if qualified(own) || resuffixed_cache.get(x).copied().flatten() == Some(f) {
            return Some((true, has_overlap));
        }
        if unqualified_piece() {
            return Some((true, false));
        }
        status.as_ref().and_then(|s| whole_edge_context(s, x, other_face)).map(|supported| (true, supported)).or_else(|| whole_round(f, x))
    };
    let mut cands: Vec<(usize, bool)> = Vec::new();
    for (i, fs) in edge_faces.iter().enumerate() {
        let [fa, fb] = fs.as_slice() else { continue };
        let mut matched: Option<bool> = None;
        // A caller that only needs the line takes a straight piece wherever it lies.
        let any_piece = line_only && solidcraft_kernel::edge_line(&b.body, i).is_some();
        for &(x, y) in &splits {
            for (p, q) in [(*fa, *fb), (*fb, *fa)] {
                if let Some(((sx, cx), (sy, cy))) = side(p as usize, x, y, any_piece).zip(side(q as usize, y, x, any_piece))
                    && (sx || sy)
                {
                    let supported = cx && cy;
                    matched = Some(matched.map_or(supported, |prev| prev || supported));
                }
            }
        }
        if let Some(supported) = matched {
            cands.push((i, supported));
        }
    }
    if near.is_finite() {
        let reach = pick_reach(b);
        let mut on =
            cands.iter().copied().filter(|&(i, _)| solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach));
        if let Some((first, _)) = on.next() {
            return on.next().is_none().then_some((first, true));
        }
    }
    if allow_moved && let &[(only, true)] = cands.as_slice() {
        return Some((only, false));
    }
    None
}

/// Whether face name `x` names its face with the faces around it (`F2:top#[F4:side:l1]`,
/// including on a pattern copy `F2:top#[F4:side:l1]@F9.1`).
fn qualified(x: &str) -> bool {
    let (core, _) = crate::history_names::instance_suffix(x);
    crate::piece_names::piece_parts(core).is_some_and(|(_, around)| !around.is_empty())
}

/// Whether face name `x` is told apart only by faces named by their index
/// (`F5:side:l1#[F2:face:6,F3:face:7]`, a sphere's faces). Names saved before unverified faces
/// named by their index stopped telling pieces apart hold them; the piece they named can be named
/// without them now.
fn told_apart_by_index_only(x: &str) -> bool {
    crate::piece_names::piece_parts(x)
        .is_some_and(|(_, around)| !around.is_empty() && around.iter().all(|a| crate::history_names::named_by_index(strip_piece(a))))
}

/// Whether each face borders a neighbour whose index once qualified its pieces (#18481).
/// A sphere's side has a role now, but old picks beside it need the same recovery.
/// Read from the B-rep's edges and the faces each edge's uses lie on.
fn beside_index_named(b: &ModelBody, faces: &Names) -> Vec<bool> {
    let mut beside = vec![false; faces.faces.len()];
    let by_index = |g: usize| {
        faces
            .faces
            .get(g)
            .zip(faces.info.get(g))
            .is_some_and(|(n, info)| !crate::history_names::qualifies_neighbours(strip_piece(n), info.verified, &info.synonyms))
    };
    let topology = b.body.topology();
    for e in 0..topology.edge_count() {
        let uses: Vec<u32> = topology.edge_uses(e).into_iter().flatten().map(|u| u.face).collect();
        for &p in &uses {
            if uses.iter().any(|&q| q != p && by_index(q as usize))
                && let Some(slot) = beside.get_mut(p as usize)
            {
                *slot = true;
            }
        }
    }
    beside
}

/// The one face among `faces` (each answering to the stored name `name` as a piece, on body `b`)
/// that is the piece the name told apart, when that piece lost its qualifier: a design saved before
/// faces named by their index stopped telling pieces apart (#18481) named the piece after neighbours
/// that still bound it, and the piece is now named by its bare stem because the faces that told it
/// apart from its siblings had only an index. Such a sibling still answers to the name too
/// (it is a piece of the same stem bounded by the same faces). The piece is the face named by the
/// name's bare stem that still borders such a neighbour and that the reference's
/// point `p` lies on (exactly, within the pick reach); none or several, and the name finds nothing
/// (#20027).
fn unqualified_piece(b: &ModelBody, names: &Names, faces: &[usize], name: &str, p: Vec3) -> Option<(usize, Vec3)> {
    let (stem, around) = crate::piece_names::piece_parts(name)?;
    if around.is_empty() || !p.is_finite() {
        return None;
    }
    let beside = beside_index_named(b, names);
    let mut on = faces.iter().filter_map(|&f| {
        let bare = names.faces.get(f).is_some_and(|own| own == stem);
        (bare && beside.get(f).copied().unwrap_or(false)).then(|| on_face(b, f, p)).flatten()
    });
    on.next().filter(|_| on.next().is_none())
}

/// The point of face `face` of body `b` nearest `p`, and how far it is: on the exact face
/// (`Body::closest_to_point`), so a reference found again keeps its point on the true surface,
/// not on a facet of the display mesh a chord inside it (decisions 47 and 58; sc-911 G21 [214]).
/// A mesh body, which has no exact faces, answers from its own triangles.
fn nearest_on_body_face(b: &ModelBody, face: usize, p: Vec3) -> Option<(f64, Vec3)> {
    if b.body.is_mesh() {
        return nearest_on_face(&b.mesh(), face, p);
    }
    let near = b.body.closest_to_point(&[face], &[], [p.x, p.y, p.z]).ok()??;
    let point = Vec3::new(near.to[0], near.to[1], near.to[2]);
    let distance = point.dist(p);
    (distance.is_finite() && point.is_finite()).then_some((distance, point))
}

/// The point of face `face` of a mesh nearest `p`, and how far it is.
fn nearest_on_face(m: &Mesh, face: usize, p: Vec3) -> Option<(f64, Vec3)> {
    let mut best: Option<(f64, Vec3)> = None;
    for (t, f) in m.triangles.iter().zip(&m.tri_face) {
        if *f as usize != face {
            continue;
        }
        let Some([a, b, c]) = m.tri(t) else { continue };
        let q = closest(p, a, b, c);
        let d = q.dist(p);
        // A non-finite candidate must never become the best: nothing compares less than NaN.
        if d.is_finite() && best.is_none_or(|x| d < x.0) {
            best = Some((d, q));
        }
    }
    best
}

/// The middle of edge `i` of a mesh (along its polyline).
fn edge_mid(edges: &[Vec<Vec3>], i: usize) -> Option<Vec3> {
    let e = edges.get(i)?;
    let total: f64 = e.windows(2).map(|w| w[0].dist(w[1])).sum();
    let mut acc = 0.0;
    for w in e.windows(2) {
        let l = w[0].dist(w[1]);
        if acc + l >= total / 2.0 {
            let t = if l > 0.0 { (total / 2.0 - acc) / l } else { 0.0 };
            return Some(w[0] + (w[1] - w[0]) * t);
        }
        acc += l;
    }
    e.first().copied()
}

/// The most text, in bytes, that an edge name's splits hold together when it is split at every `|`.
const MAX_SPLIT_TEXT: usize = 1 << 16;

/// The ways the stored edge name `wanted` (without its own number) splits into two face names: at every
/// `|`, as a face name may hold `|` itself (a fillet face is named after its edge). Every split is read
/// and compared with the faces of a body, so that takes a time that grows with the square of the name's
/// length: a long name, as of a face engraved with text, splits only where both halves read as a face,
/// which a few readings of it tell, however long it is.
fn face_splits(wanted: &str) -> Vec<(&str, &str)> {
    let bars = wanted.bytes().filter(|b| *b == b'|').count();
    if bars > 1 && wanted.len().saturating_mul(bars) > MAX_SPLIT_TEXT {
        return read_splits(wanted).collect();
    }
    every_split(wanted).collect()
}

/// `name` split at each `|` in turn.
fn every_split(name: &str) -> impl Iterator<Item = (&str, &str)> {
    name.match_indices('|').filter_map(|(at, _)| split_around(name, at))
}

/// `name` split at each `|` that has the name of a face on both sides.
fn read_splits(name: &str) -> impl Iterator<Item = (&str, &str)> {
    crate::persistent_name::EdgeName::splits(name).into_iter().filter_map(|at| split_around(name, at))
}

/// The text of `name` before the `|` at byte `at`, and the text after it.
fn split_around(name: &str, at: usize) -> Option<(&str, &str)> {
    Some((name.get(..at)?, name.get(at + 1..)?))
}

/// A stored edge name (without its own number) split into two face names ([`face_splits`]), each half
/// read once: a lookup compares the name with every edge of a body, and reading it per edge took most of
/// the time.
struct WantedEdge<'a> {
    splits: Vec<[(&'a str, Option<crate::persistent_name::FaceName>); 2]>,
}

impl<'a> WantedEdge<'a> {
    fn read(wanted: &'a str) -> Self {
        let read = |n: &'a str| (n, crate::persistent_name::FaceName::parse(n).ok());
        Self { splits: face_splits(wanted).into_iter().map(|(x, y)| [read(x), read(y)]).collect() }
    }

    /// Whether, by some split of the name, one of faces `a` and `b` is exactly its face
    /// ([`exactly`]) and the other a face of its other face's stem under any qualifier.
    fn one_exactly_one_stem(&self, faces: &Names, a: usize, b: usize) -> bool {
        self.splits.iter().any(|[(x, xr), (y, yr)]| {
            [(a, b), (b, a)].into_iter().any(|(p, q)| {
                let m1 = crate::history_names::matches_read(faces, p, x, xr.as_ref());
                let m2 = crate::history_names::matches_read(faces, q, y, yr.as_ref());
                (m1.is_some_and(exactly) && m2.is_some()) || (m2.is_some_and(exactly) && m1.is_some())
            })
        })
    }

    /// How well the name names the edge between faces `a` and `b`: the weaker of its two faces'
    /// matches, the best over its splits.
    fn matches(&self, faces: &Names, a: usize, b: usize) -> Option<Match> {
        let mut best = None;
        for [(x, xr), (y, yr)] in &self.splits {
            for (p, q) in [(a, b), (b, a)] {
                if let (Some(m1), Some(m2)) =
                    (crate::history_names::matches_read(faces, p, x, xr.as_ref()), crate::history_names::matches_read(faces, q, y, yr.as_ref()))
                {
                    best = best.max(Some(m1.min(m2)));
                }
            }
        }
        best
    }
}

/// Keep `item` among the best matches so far.
fn keep_best<T>(best: &mut Option<(Match, Vec<T>)>, level: Match, item: T) {
    match best {
        Some((b, items)) if *b == level => items.push(item),
        Some((b, _)) if *b > level => {}
        _ => *best = Some((level, vec![item])),
    }
}

/// Where a stored face name was found.
#[derive(Clone, Copy, Debug)]
pub struct FaceHit {
    /// The body (its index in the model's bodies).
    pub body: usize,
    /// The face (its index in the body).
    pub face: usize,
    /// The point on the face nearest the reference's point.
    pub point: Vec3,
    /// Whether the face's name follows exact history.
    pub verified: bool,
    /// Whether the reference's point still lies on the face (so a name worked out from geometry
    /// and the pick agree).
    pub on_point: bool,
}

/// Why a stored face name finds no face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Miss {
    /// No face has the name, or only a face it was merged into or a face of the same stem is
    /// left, or the name was saved before format 14.
    Gone,
    /// Several faces answer to it as well: the pieces of a split face, or the same face on
    /// several bodies.
    Several,
}

impl FaceHit {
    /// What a feature says about how it found a face by its stored name `name` (`None`: exactly).
    pub fn note(&self, name: &str) -> Option<String> {
        if !self.verified && !self.on_point { Some(found_by_geometry(name)) } else { None }
    }
}

/// What a feature says of the face or edge stored as `name` when only where it lies decided which it is.
pub(crate) fn found_by_geometry(name: &str) -> String {
    if split_top_level_bars(name).len() > 1 {
        return edge_found_by_geometry(name);
    }
    format!("face `{}` was found by geometry, not exact history; check it", quoted(name))
}

impl FaceHit {
    /// Where the line through `p` along `dir` meets the face found (the hit nearest `p`, on
    /// either side of it), `None` when the line misses the face or runs along it, or the body
    /// is gone; `Err` when the kernel fails to meet them. A place on a face follows the face
    /// this way, along its own axis, instead of sliding sideways to [`point`](Self::point), the
    /// face's nearest point. Decided on the face's exact surface and trim
    /// ([`solidcraft_kernel::Body::face_line_hit`]), never its display mesh: from a facet of a
    /// curved face a hole would start inside the surface (#20741).
    pub fn along(&self, st: &ModelState, p: Vec3, dir: Vec3) -> solidcraft_kernel::Result<Option<Vec3>> {
        let Some(b) = st.bodies.get(self.body) else { return Ok(None) };
        b.body.face_line_hit(self.face, p, dir)
    }

    /// A point that picks the face found again by itself: a point of the face near `p` that keeps
    /// clear of every edge of it (the nearest one past an edge or a square corner), the face's
    /// point nearest `p` when that is clear already. The nearest point of a face the
    /// reference's point no longer lies on is on the face's boundary (a parameter moved the face
    /// away from the pick), where a pick by point finds the face beside it as well (#2531).
    /// Clear means a few pick tolerances from the face's edges, or less on a face narrower than
    /// that, decided on the exact surface, trims and edges
    /// ([`solidcraft_kernel::Body::face_point_clear_of_edges`]), never the display mesh (#33408).
    /// [`point`](Self::point) when the exact query finds none, or the body is gone.
    /// Past a round edge the point keeps the margin but lies some way round the edge from straight
    /// in from `p`, as solidcore's did (PF5539).
    pub fn pick_point(&self, st: &ModelState, p: Vec3) -> Vec3 {
        let Some(b) = st.bodies.get(self.body) else { return self.point };
        let reach = 4.0 * (b.body.size() * 1e-3).max(1e-3);
        match b.body.face_point_clear_of_edges(self.face, p, reach) {
            Ok(Some(point)) => point,
            _ => self.point,
        }
    }

    /// Where a pick `p` that stands for a place on the face found again lies now, on the exact
    /// trimmed face: `p` itself while it lies on the face within the body's modelling tolerance (the
    /// face did not move, or the pick was made on one of its edges); else the face's point nearest
    /// `p`, so a move of any size is followed. A nearest point on an edge of the face (the face
    /// moved off the pick sideways, or shrank) picks the face beside it as well: then the point of
    /// an exact interior point of the trimmed face. `None` for a mesh
    /// body or when the exact query refuses.
    pub fn exact_pick(&self, st: &ModelState, p: Vec3) -> Option<Vec3> {
        exact_pick_on(st.bodies.get(self.body)?, self.face, p)
    }
}

/// [`FaceHit::exact_pick`] for face `face` of body `b`.
pub(crate) fn exact_pick_on(b: &ModelBody, face: usize, p: Vec3) -> Option<Vec3> {
    use solidcraft_kernel::{Members, point_closest};
    let topology = b.body.topology();
    let tolerance = on_tolerance(b);
    let nearest = point_closest(p, &b.body, Members::Faces(&[face])).ok()??;
    if nearest.distance <= tolerance {
        return Some(p);
    }
    let edges: Vec<usize> =
        (0..topology.edge_count()).filter(|&e| topology.edge_uses(e).is_some_and(|mut uses| uses.any(|u| u.face as usize == face))).collect();
    let clear = edges.is_empty() || point_closest(nearest.to, &b.body, Members::Edges(&edges)).ok()??.distance > tolerance;
    if clear { Some(nearest.to) } else { b.body.point_inside_face(face).ok() }
}

/// How near an exact face or edge of body `b` a pick lies for it to be on it: the body's own tolerance
/// (the record's intersection tolerance, to which the kernel meets its faces in its edges), and no less than
/// 1e-7. [`FaceHit::exact_pick`] keeps a pick this near its face and moves one this near an edge of it clear
/// of the edge; the extrude's edge pick reads a pick this near an edge as on it, so the two agree.
pub(crate) fn on_tolerance(b: &ModelBody) -> f64 {
    b.body.tolerance().max(1e-7)
}

/// A stored name as a message quotes it: whole up to about 80 characters, else its start and
/// end around an ellipsis. Generated names grow with the history (a split edge's name holds both
/// its faces' names), and a chamfer's warning that quoted fourteen of them in full ran to 122,701
/// characters (#8541).
pub(crate) fn quoted(name: &str) -> String {
    const HEAD: usize = 48;
    const TAIL: usize = 24;
    let n = name.chars().count();
    if n <= HEAD + TAIL + 8 {
        return name.to_string();
    }
    let head: String = name.chars().take(HEAD).collect();
    let tail: String = name.chars().skip(n - TAIL).collect();
    format!("{head}…{tail}")
}

/// What a feature says of the edge stored as `name` when only where it lies decided which it is.
pub(crate) fn edge_found_by_geometry(name: &str) -> String {
    format!("edge `{}` was found by geometry, not exact history; check it", quoted(name))
}

impl EdgeHit {
    /// What a feature says about how it found an edge by its stored name `name` (`None`: exactly).
    pub fn note(&self, name: &str) -> Option<String> {
        if !self.verified && !self.on_point { Some(edge_found_by_geometry(name)) } else { None }
    }
}

/// An axis depends on the supporting round surface, not on a former trimmed piece.
/// Reuse the exact, unique round-face recovery used for threads.
pub(crate) fn locate_axis_face(st: &ModelState, body: Option<&str>, name: &str, p: Vec3) -> Option<FaceHit> {
    if let Some(hit) = locate_face_on_body(st, body, name, p) {
        return Some(hit);
    }
    let normalized = numbered_name_now(name);
    let name = normalized.as_deref().unwrap_or(name);
    let hit = locate_thread_face_on_body(st, body, name, p)?;
    // Threads may project a stale diameter pick onto the recovered wall. An axis
    // needs evidence that its saved pick still lies on that wall.
    let owner = st.bodies.get(hit.body)?;
    on_face(owner, hit.face, p)?;
    Some(hit)
}

/// A numbered face name in the colon spelling, written as names are now; `None` for any other.
/// There the ordinal belongs to the source cylinder side: `F4:inner:F3:side#1`. It is taken off
/// before the nested name is parsed. For an axis either old half has the same supporting cylinder
/// as the unique whole wall.
fn numbered_name_now(name: &str) -> Option<String> {
    let (stem, number) = name.rsplit_once('#').filter(|(stem, _)| crate::persistent_name::in_old_form(stem))?;
    Some(format!("{}#{number}", crate::persistent_name::written_now(stem)))
}

/// The body and face of a wall saved as a numbered piece, or under an old index, that is one whole
/// face now, as [`locate_axis_face`] recovers it. That one asks for the only body with it, which a
/// part placed twice never has. Here it is the one `p` lies on, within [`pick_reach`], and is nearest
/// to: on the body `on` alone where one is given.
pub(crate) fn recovered_axis_face_at<'a>(st: &'a ModelState, on: Option<&str>, name: &str, p: Vec3) -> Option<(&'a ModelBody, usize)> {
    if legacy_name(name).is_some() {
        return None;
    }
    let normalized = numbered_name_now(name);
    let name = normalized.as_deref().unwrap_or(name);
    let bodies = st.bodies.iter().filter(|b| !b.body.is_mesh() && on.is_none_or(|on| b.name == on));
    let found = bodies.filter_map(|b| {
        let (face, _) = recover_numbered_projected_face(b, name, p).or_else(|| recover_round_face(b, name, p))?;
        let distance = face_distance(b, face, p).filter(|distance| *distance <= pick_reach(b))?;
        Some((b, face, distance))
    });
    found.min_by(|a, b| a.2.total_cmp(&b.2)).map(|(b, face, _)| (b, face))
}

/// Whether body `b` still has some of the face saved as `name`: that face, one it was merged into, or any
/// piece of it, whatever number or index the name gives the piece.
pub(crate) fn has_part_of_face(b: &ModelBody, name: &str) -> bool {
    /// The wall of a round tool that a name gives an index (`F4:bore:side` of `F4:bore:side:1`), which
    /// can have changed ([`recover_renumbered_round_face`]).
    fn indexed_wall(name: &str) -> Option<&str> {
        let (wall, index) = strip_piece(name).rsplit_once(':')?;
        (wall.ends_with(":side") && !index.is_empty() && index.bytes().all(|digit| digit.is_ascii_digit())).then_some(wall)
    }
    if legacy_name(name).is_some() {
        return false;
    }
    let normalized = numbered_name_now(name);
    let name = normalized.as_deref().unwrap_or(name);
    let wanted = crate::persistent_name::FaceName::parse(name).ok();
    let wall = indexed_wall(name);
    let names = naming::names(b);
    (0..names.faces.len()).any(|face| {
        crate::history_names::matches_read(&names, face, name, wanted.as_ref()).is_some()
            || (wall.is_some() && names.faces.get(face).is_some_and(|own| indexed_wall(own) == wall))
    })
}

/// The face a stored face name finds, on any body: the face with that name, or the named piece
/// told apart by the faces around it, or a numbered piece of a face that is whole now (see
/// [`recover_numbered_face_in`]). `None` when no face does, or several do.
pub fn locate_face(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    locate_face_with(st, name, p, false)
}

/// Resolve a mesh body's facet group for a saved sketch attachment.
/// Other face consumers still require B-rep faces.
pub(crate) fn locate_mesh_facet(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    locate_in(st.bodies.iter().enumerate().filter(|(_, b)| b.body.is_mesh()), name, Some(p)).ok()
}

fn locate_face_with(st: &ModelState, name: &str, p: Vec3, round: bool) -> Option<FaceHit> {
    // A `sheet:<body>:<panel>:<side>` name a design saved before keeps finds no face: no sheet
    // names a face so now (see [`crate::sheet::sheet_face_name`]).
    if crate::sheet::split_sheet_face_name(name).is_some() || legacy_name(name).is_some() {
        return None;
    }
    // Every body's names are read below: work out the ones not known yet on all cores first
    // (each body's names are its own, whichever thread works them out).
    naming::warm_names(st.bodies.iter().filter(|b| !b.body.is_mesh()));
    match locate_in(st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()), name, Some(p)) {
        // A rib's number another face holds now is not the saved face (#33935).
        // Nor is a Midsurface's (#39192).
        Ok(hit) => match (!hit.on_point).then(|| renumbered_rib_face(st, name, p, &hit)).flatten() {
            Some(found) => Some(found),
            None => settled_midsurface_face(st, name, p, hit),
        },
        Err(Miss::Gone) => recover_numbered_face_in(st, name, p, round)
            .or_else(|| replaced_side_line(st, name, p))
            .or_else(|| numbered_sheet_face(st, name, p))
            .or_else(|| numbered_rib_face(st, name, p, false))
            .or_else(|| recover_positional_face(st, name, p))
            .or_else(|| face_of_combine(st, name, p))
            .or_else(|| lost_chain_blend_face(st, name, p)),
        Err(Miss::Several) => None,
    }
}

/// The face a stored blend face name `F{n}:blend(E)…` meant when its group (see
/// [`qualified_group`]) has no member on any body (decision 33, as [`lost_chain_blend_edge`]
/// for an edge): solidcore named every face of a chained chamfer or round after the chain's first
/// edge, scx names each after its own. Only the faces feature n made are looked at: the one face
/// of them the saved point `p` lies on (within the pick's reach, see [`on_face`]). A point on none
/// of them, or on two, finds nothing.
fn lost_chain_blend_face(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    use crate::persistent_name::{Base, FaceName};
    if !p.is_finite() {
        return None;
    }
    let lost = FaceName::parse(name).ok()?;
    let Base::Blend { feature, .. } = &lost.base else { return None };
    let mut found: Option<FaceHit> = None;
    for (bi, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let names = naming::names(b);
        if group_has_members(&names, &qualified_group(&lost)) {
            return None;
        }
        let parsed: Vec<Option<FaceName>> = names.faces.iter().map(|n| FaceName::parse(n).ok()).collect();
        for (face, own) in parsed.iter().enumerate() {
            if own.as_ref().and_then(FaceName::made_by) != Some(*feature) {
                continue;
            }
            let Some((_, point)) = on_face(b, face, p) else { continue };
            if found.is_some() {
                return None;
            }
            found = Some(FaceHit { body: bi, face, point, verified: false, on_point: true });
        }
    }
    found
}

/// The `F2` of a face named by its number among the faces feature `F2` made (`F2:face:1`): `None`
/// for any other name.
fn numbered_face_name(name: &str) -> Option<&str> {
    let (stem, k) = name.split_once(":face:")?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    (stem.strip_prefix('F').is_some_and(digits) && digits(k)).then_some(stem)
}

/// A face of a sheet saved by its number among the faces its feature made (`F2:face:1`), as builds
/// before the sheet was made from surfaces (#6748) named every face of a sheet feature. A sheet
/// feature names its faces after what made each now (`F2:top`, `F2:side:l1`,
/// `F3:far:F2:side:l1`), and numbers none, so the stored name names nothing. The stored point
/// still lies on the face it was: that face, when it is the one face of a sheet body that the same
/// feature made and the point lies on. A point on no face of that feature, or on two, finds
/// nothing, as before; so does a name of a feature that still numbers a face of the body. A name
/// saved with the faces around it (`F2:face:0#[F4:face:4,F4:face:5]`, as builds up to 0.44.1 saved
/// a hole on a face that earlier holes had cut, #18807) is read the same way: its neighbours are
/// named by numbers no face has now, so only the saved point decides.
fn numbered_sheet_face(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    let whole = name.split_once('#').map_or(name, |(whole, _)| whole);
    let stem = numbered_face_name(whole)?;
    if !p.is_finite() {
        return None;
    }
    let made = |own: &str| own.split_once(':').is_some_and(|(s, _)| s == stem);
    let sheet = |b: &ModelBody| st.surface_sheets.iter().any(|s| s.body == b.name);
    let mut found: Option<FaceHit> = None;
    for (bi, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh() && sheet(b) && b.body.face_count() <= MAX_PROJECTION_RECOVERY_FACES)
    {
        let names = naming::names(b);
        if names.faces.iter().any(|own| numbered_face_name(own) == Some(stem)) {
            continue;
        }
        for (face, own) in names.faces.iter().enumerate() {
            if !made(own.as_str()) {
                continue;
            }
            let Some((_, point)) = on_face(b, face, p) else { continue };
            if found.is_some() {
                return None;
            }
            found = Some(FaceHit { body: bi, face, point, verified: names.verified(face), on_point: true });
        }
    }
    found
}

/// The id of the feature a face is numbered among the faces of (`F7:face:2` is 7): `None` for any
/// other name.
pub(crate) fn numbered_face_feature(name: &str) -> Option<u64> {
    numbered_face_name(name)?.strip_prefix('F')?.parse().ok()
}

/// Before a sphere's or a torus's tool carried face history, its face in a boolean was numbered
/// among the result's faces (`F3:face:20`), at its place in the kernel's face order. Only a side
/// of that same primitive under the saved pick can stand for it: each is one face, so every
/// number it had names its side (APP-6).
fn numbered_sphere_faces(names: &Names, fid: u64) -> Vec<usize> {
    let side = format!("F{fid}:side");
    let markers = crate::lineage::ROUND_MARKERS.map(|m| format!("F{fid}:{m}"));
    // Only a sphere or a torus supplies the second role. A standalone one also carries its real
    // numbered synonym, and never needs its face identified by a former boolean result index.
    names
        .faces
        .iter()
        .zip(&names.info)
        .enumerate()
        .filter_map(|(face, (own, info))| {
            // A standalone torus keeps its place name as its face's own (`F1:face:0`, decision 104):
            // the pin split that face in two (`F1:face:0#1`, `#2`) where scx keeps it whole, so a
            // saved piece of it is also found under its point.
            let own = strip_piece(own);
            let placed = numbered_face_feature(own) == Some(fid);
            ((own == side || placed)
                && info.synonyms.iter().any(|s| markers.contains(s))
                && (placed || !info.synonyms.iter().any(|s| numbered_face_feature(s) == Some(fid))))
            .then_some(face)
        })
        .collect()
}

fn recover_numbered_sphere_face<'a>(bodies: impl Iterator<Item = (usize, &'a ModelBody)>, name: &str, pick: Option<Vec3>) -> Result<FaceHit, Miss> {
    // A piece of the numbered face (`F3:face:20#2`, the sphere or a later feature split it) is
    // found as the face is, the saved point telling the pieces apart.
    let fid = numbered_face_feature(strip_piece(name)).ok_or(Miss::Gone)?;
    let p = pick.filter(|p| p.is_finite()).ok_or(Miss::Gone)?;
    let mut found = None;
    for (bi, b) in bodies.filter(|(_, b)| !b.body.is_mesh() && b.body.face_count() <= MAX_PROJECTION_RECOVERY_FACES) {
        let names = naming::names(b);
        for face in numbered_sphere_faces(&names, fid) {
            if let Some(point) = b.body.point_lies_on_face(face, p, saved_point_tolerance(b)).map_err(|_| Miss::Several)? {
                if found.is_some() {
                    return Err(Miss::Several);
                }
                found = Some(FaceHit { body: bi, face, point, verified: false, on_point: true });
            }
        }
    }
    found.ok_or(Miss::Gone)
}

/// An edge touching a sphere face saved by its old boolean result index. If the name has such
/// a side, both sides and the saved point must match; a different edge of the other face is unsafe.
fn recover_numbered_sphere_edge(b: &ModelBody, names: &Names, wanted: &str, near: Vec3) -> Option<Result<EdgeHit, String>> {
    if !wanted.contains(":face:") {
        return None;
    }
    let parts = split_top_level_bars(wanted);
    let candidates = numbered_sphere_parts(names, &parts)?;
    let [a, other] = candidates.as_slice() else { return None };
    let gone = || format!("edge `{wanted}` no longer exists at its saved point");
    if !near.is_finite() || b.body.is_mesh() || b.body.face_count() > MAX_PROJECTION_RECOVERY_FACES {
        return Some(Err(gone()));
    }
    let hit = edge_at_saved_pick(b, a, other, near, numbered_round_reach(b, names, &parts));
    Some(hit.ok_or_else(gone))
}

/// How near its edge or vertex a point saved with a numbered sphere or torus name must lie. A
/// sphere meets a plane or a cylinder in circles the pin made exactly, so its saved points lie on
/// the edge but for rounding ([`saved_point_tolerance`]). A torus meets them in curves the pin fitted,
/// so an edge's or a vertex's saved point lies off the exact curve by that fit: case 13's rim points lie
/// 3.3e-6 mm off the torus. Those take the reach of a pick ([`pick_reach`]); only one edge or
/// vertex between the named faces may still lie within it.
fn numbered_round_reach(b: &ModelBody, names: &Names, parts: &[impl AsRef<str>]) -> f64 {
    let torus = parts.iter().filter_map(|part| numbered_face_feature(strip_piece(part.as_ref()))).any(|fid| {
        let marker = format!("F{fid}:torus");
        names.info.iter().any(|info| info.synonyms.contains(&marker))
    });
    if torus { pick_reach(b) } else { saved_point_tolerance(b) }
}

/// Incident faces of an edge or vertex with a former sphere result ordinal in its name.
/// Every other incident face must still answer to its own name.
fn numbered_sphere_parts(names: &Names, parts: &[impl AsRef<str>]) -> Option<Vec<Vec<usize>>> {
    if parts.len() > MAX_VERTEX_INCIDENT {
        return None;
    }
    let mut candidates: Vec<_> = parts
        .iter()
        .map(|part| numbered_face_feature(strip_piece(part.as_ref())).map(|fid| numbered_sphere_faces(names, fid)).unwrap_or_default())
        .collect();
    if candidates.iter().all(Vec::is_empty) {
        return None;
    }
    for (part, faces) in parts.iter().zip(&mut candidates) {
        if faces.is_empty() {
            faces.extend((0..names.faces.len()).filter(|&face| crate::history_names::matches(names, face, part.as_ref()).is_some_and(exactly)));
        }
    }
    Some(candidates)
}

/// The features whose faces a face numbered among feature `fid`'s (`F7:face:2`) may be on body
/// `b`: the rib `fid` itself; or a pattern or mirror `fid` with the ribs it copies, directly or
/// through further patterns and mirrors. Empty when `fid` reaches no rib.
fn rib_face_makers(b: &ModelBody, fid: u64) -> Vec<u64> {
    let mut seen = vec![fid];
    let mut ribs = Vec::new();
    let mut next = 0;
    while let Some(&id) = seen.get(next) {
        next += 1;
        match history_feature(b, id).map(|f| &f.kind) {
            Some(FeatureKind::Rib { .. }) => ribs.push(id),
            Some(FeatureKind::Pattern { features, .. } | FeatureKind::Mirror { features, .. }) => {
                for f in features {
                    if !seen.contains(&f.0) {
                        seen.push(f.0);
                    }
                }
            }
            _ => {}
        }
    }
    if !ribs.is_empty() && !ribs.contains(&fid) {
        ribs.push(fid);
    }
    ribs
}

/// The faces of body `b` (named `names`) named after one of the features `makers`, copies of
/// them included (`F5:end@F6.1`).
fn rib_faces<'a>(names: &'a Names, makers: &[u64]) -> impl Iterator<Item = usize> + 'a {
    let stems: Vec<String> = makers.iter().map(|fid| format!("F{fid}:")).collect();
    names.faces.iter().enumerate().filter(move |(_, own)| stems.iter().any(|stem| own.starts_with(stem.as_str()))).map(|(face, _)| face)
}

/// The faces of body `b` that a numbered rib name `name` may mean and that the saved point `p`
/// lies on, each with the point on it. A plain rib's name is read at the reach it always was
/// ([`on_face`]); a pattern's or mirror's, and every name when `exact`, within
/// [`saved_point_tolerance`].
fn rib_faces_at(b: &ModelBody, name: &str, p: Vec3, exact: bool) -> Vec<(usize, Vec3)> {
    let Some(fid) = numbered_face_feature(name) else { return Vec::new() };
    if b.body.is_mesh() || !p.is_finite() || b.body.face_count() > MAX_PROJECTION_RECOVERY_FACES {
        return Vec::new();
    }
    let makers = rib_face_makers(b, fid);
    if makers.is_empty() {
        return Vec::new();
    }
    let exact = exact || makers != [fid];
    let on = |face| {
        if exact { Some((face, b.body.point_lies_on_face(face, p, saved_point_tolerance(b)).ok()??)) } else { on_face(b, face, p) }
    };
    rib_faces(&naming::names(b), &makers).filter_map(on).collect()
}

/// A face of a rib saved by its number among the faces the rib made (`F7:face:2`), as builds
/// before #20622 named every face of a rib, or among the faces a pattern or mirror of the rib
/// made (#33935). The number follows the kernel's face order, so an edit or a kernel change can
/// leave the stored name naming nothing, or another face. The stored point still lies on the face
/// it was: that face, when it is the one face of those features ([`rib_face_makers`]) that the
/// point lies on ([`rib_faces_at`]). A point on none, or on two, finds nothing.
fn numbered_rib_face(st: &ModelState, name: &str, p: Vec3, exact: bool) -> Option<FaceHit> {
    let mut found: Option<FaceHit> = None;
    for (bi, b) in st.bodies.iter().enumerate() {
        for (face, point) in rib_faces_at(b, name, p, exact) {
            if found.is_some() {
                return None;
            }
            found = Some(FaceHit { body: bi, face, point, verified: false, on_point: true });
        }
    }
    found
}

/// The faces of body `b` that Combine `fid` left on it: all but those a later feature made. `None`
/// when `fid` is no Combine that `b` came from, or still numbers a face of `b`.
fn faces_after_combine(b: &ModelBody, names: &Names, fid: u64) -> Option<Vec<usize>> {
    let mut later = Vec::new();
    let mut origin = b.names.origin.as_deref();
    loop {
        let o = origin?;
        if o.feature.id == fid {
            if !matches!(o.feature.kind, FeatureKind::Combine { .. }) {
                return None;
            }
            break;
        }
        later.push(o.feature.id);
        origin = o.before.body(&b.name).and_then(|before| before.names.origin.as_deref());
    }
    if names.faces.iter().any(|own| numbered_face_feature(own) == Some(fid)) {
        return None;
    }
    let made_later = |own: &str| crate::persistent_name::made_by(own).is_some_and(|maker| later.contains(&maker));
    Some((0..names.faces.len()).filter(|&face| names.faces.get(face).is_some_and(|own| !made_later(own))).collect())
}

/// A face a Combine made of several (the level tops of the bodies it joined), saved under a name it
/// no longer has (#40981). Up to 0.30.1 such a face was named from geometry: by its number among
/// the Combine's faces (`F8:face:5`), or after the largest of the faces it was made of (`F2:top`).
/// It is named after the first of them now, and the others are aliases, which [`locate_in`] doesn't
/// read. A number answers to any face the Combine left, a name to a face it is an alias of. The
/// saved point says which: the one such face, on all bodies, that it lies on. On none or on several,
/// the face is to be picked again.
fn face_of_combine(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    if !p.is_finite() {
        return None;
    }
    let combine = numbered_face_feature(name.split_once('#').map_or(name, |(whole, _)| whole));
    let mut found: Option<FaceHit> = None;
    for (bi, b) in st.bodies.iter().enumerate() {
        if b.body.is_mesh() || b.body.face_count() > MAX_PROJECTION_RECOVERY_FACES {
            continue;
        }
        let names = naming::names(b);
        let faces = match combine {
            Some(fid) => faces_after_combine(b, &names, fid).unwrap_or_default(),
            None if history_combines(b) => (0..names.faces.len()).filter(|&f| crate::history_names::merged_from(&names, f, name)).collect(),
            None => continue,
        };
        for face in faces {
            let Some(point) = b.body.point_lies_on_face(face, p, saved_point_tolerance(b)).ok().flatten() else { continue };
            if found.is_some() {
                return None;
            }
            found = Some(FaceHit { body: bi, face, point, verified: false, on_point: true });
        }
    }
    found
}

/// Whether a Combine is among the features body `b` came from.
fn history_combines(b: &ModelBody) -> bool {
    let mut origin = b.names.origin.as_deref();
    while let Some(o) = origin {
        if matches!(o.feature.kind, FeatureKind::Combine { .. }) {
            return true;
        }
        origin = o.before.body(&b.name).and_then(|before| before.names.origin.as_deref());
    }
    false
}

/// The face that stands for a rib's numbered name whose face `hit` no longer holds the saved
/// point `p`: the face exactly at the point, when it is of another shape, so the number moved to
/// another face. `None` keeps `hit`: with no face at the point an edit moved the named face
/// (a rib's line), and with a face of the same shape there it moved another pattern copy to the
/// old place (a respaced pattern, as [`locate_in`] reads a numbered piece).
fn renumbered_rib_face(st: &ModelState, name: &str, p: Vec3, hit: &FaceHit) -> Option<FaceHit> {
    let found = numbered_rib_face(st, name, p, true)?;
    let (held, there) = (st.bodies.get(hit.body)?, st.bodies.get(found.body)?);
    differs_in_shape(held, hit.face, there, found.face).then_some(found)
}

/// What the saved point of a Midsurface's sheet says of the sheet its number finds.
#[derive(Clone, Copy, Debug)]
enum SheetNow {
    /// Nothing against it.
    Same,
    /// It is another sheet: this one.
    Other(FaceHit),
    /// It is another sheet, and the point does not tell which.
    Several,
    /// An edit moved the walls or changed their order, and which of the two cannot be told.
    Unsure,
}

/// How a sheet lies to a saved point: how far its surface is from the point, and whether the
/// sheet itself reaches the place on it nearest the point.
#[derive(Clone, Copy, Debug)]
struct SheetAt {
    gap: f64,
    reaches: bool,
}

fn sheet_at(b: &ModelBody, face: usize, p: Vec3) -> Option<SheetAt> {
    let (foot, _) = solidcraft_kernel::datum::surface_foot_and_normal(solidcraft_kernel::face_surface(&b.body, face)?, p).ok()?;
    let reaches = b.body.point_lies_on_face(face, foot, saved_point_tolerance(b)).ok()?.is_some();
    Some(SheetAt { gap: p.dist(foot), reaches })
}

/// The Midsurface that numbered the sheet `name` (`F3:face:0`) finds as `hit`, and what the saved
/// point `p` says of that sheet. The number is the sheet's place in the kernel's face order, which
/// an edit of the part can change (a plate made longer came after its rib, #39192). `None` for
/// any other name.
///
/// Where the numbered sheet no longer holds the point, another sheet at the point is the one picked
/// when
/// - the two are at an angle: a wall that moves stays parallel to where it was, and only by chance
///   would another then pass through a point picked anywhere on the first;
/// - the numbered one is not in its plane and does not even reach as far as the point: it would
///   have to have moved and been cut shorter as well.
///
/// A parallel sheet at the point is no such sign: ribs moved by their spacing, or swapped, put one
/// where the other was, and the number is right. Nor is one no farther from the point than the
/// numbered sheet. Those are told ([`moved_sheet_note`]), not refused.
fn midsurface_sheet_now<'a>(st: &'a ModelState, name: &str, p: Vec3, hit: &FaceHit) -> Option<(&'a crate::Feature, SheetNow)> {
    let fid = numbered_face_feature(name)?;
    let b = st.bodies.get(hit.body)?;
    if !p.is_finite() || b.body.is_mesh() || b.body.face_count() > MAX_PROJECTION_RECOVERY_FACES {
        return None;
    }
    let maker = history_feature(b, fid).filter(|f| matches!(f.kind, FeatureKind::SurfaceMidsurface { .. }))?;
    let tol = saved_point_tolerance(b);
    let numbered = sheet_at(b, hit.face, p)?;
    if numbered.reaches && numbered.gap <= tol {
        return Some((maker, SheetNow::Same));
    }
    let names = naming::names(b);
    let of_maker = |own: &String| numbered_face_feature(own) == Some(fid);
    let others: Vec<(usize, SheetAt)> = (0..names.faces.len())
        .filter(|&face| face != hit.face && names.faces.get(face).is_some_and(of_maker))
        .filter_map(|face| Some((face, sheet_at(b, face, p)?)))
        .filter(|(_, at)| at.reaches)
        .collect();
    let there: Vec<usize> = others.iter().filter(|(_, at)| at.gap <= tol).map(|(face, _)| *face).collect();
    let cut_off = !numbered.reaches && numbered.gap > tol;
    let picked = |face: usize| differs_in_shape(b, hit.face, b, face) && (cut_off || flat_and_not_parallel(b, hit.face, face));
    let now = match there.as_slice() {
        [face] if picked(*face) => match b.body.point_lies_on_face(*face, p, tol).ok()? {
            Some(point) => SheetNow::Other(FaceHit { body: hit.body, face: *face, point, verified: false, on_point: true }),
            None => SheetNow::Unsure,
        },
        [_, _, ..] if there.iter().all(|face| picked(*face)) => SheetNow::Several,
        _ if others.iter().any(|(_, at)| cut_off || at.gap <= numbered.gap + tol) => SheetNow::Unsure,
        _ => SheetNow::Same,
    };
    Some((maker, now))
}

/// The sheet a Midsurface's numbered name stands for, which `hit` found by its number
/// ([`midsurface_sheet_now`]): `None` when it is another and the saved point `p` does not tell
/// which, so it is to be picked again. Any other name keeps `hit`.
fn settled_midsurface_face(st: &ModelState, name: &str, p: Vec3, hit: FaceHit) -> Option<FaceHit> {
    match midsurface_sheet_now(st, name, p, &hit) {
        Some((_, SheetNow::Other(found))) => Some(found),
        Some((_, SheetNow::Several)) => None,
        _ => Some(hit),
    }
}

/// What a feature on the Midsurface's sheet `hit` says when an edit put another of its sheets at
/// the saved point `p`, or no farther from it, and the number alone chose between them.
pub(crate) fn moved_sheet_note(st: &ModelState, name: &str, p: Vec3, hit: &FaceHit) -> Option<String> {
    match midsurface_sheet_now(st, name, p, hit)? {
        (maker, SheetNow::Unsure) => Some(doubtful_sheet(&maker.name, name)),
        _ => None,
    }
}

/// What is said of the sheet `name` of the Midsurface called `maker` where only its number was
/// left to find it by.
pub(crate) fn doubtful_sheet(maker: &str, name: &str) -> String {
    format!(
        "the sheets of {maker} moved, and more than one of them can be the one where `{}` was picked: check that this is still on the right sheet, and select the sheet again if it is not",
        quoted(name)
    )
}

/// The body with the sheets of the Midsurface that made the face `name` (`F3:face:0`), its place in
/// `st` and those faces; `body` where the pick names it. `None` where none or several have some.
fn sheets_beside<'a>(st: &'a ModelState, body: Option<&str>, name: &str) -> Option<(usize, &'a ModelBody, Vec<usize>)> {
    let fid = numbered_face_feature(name)?;
    let of_maker = |b: &ModelBody| -> Vec<usize> {
        let names = naming::names(b);
        (0..names.faces.len()).filter(|&f| names.faces.get(f).is_some_and(|own| numbered_face_feature(own) == Some(fid))).collect()
    };
    let small = |b: &ModelBody| !b.body.is_mesh() && b.body.face_count() <= MAX_PROJECTION_RECOVERY_FACES;
    let mut holders = st
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| small(b) && body.is_none_or(|owner| b.name == owner))
        .map(|(i, b)| (i, b, of_maker(b)))
        .filter(|(_, _, sheets)| !sheets.is_empty());
    holders.next().filter(|_| holders.next().is_none())
}

/// The plane of the flat face `face` of `b`; `None` for any other face.
fn sheet_plane(b: &ModelBody, face: usize) -> Option<OutwardPlane> {
    match solidcraft_kernel::face_surface(&b.body, face) {
        Some(solidcraft_kernel::FaceSurface::Plane { normal, point }) => {
            Some(OutwardPlane { point: point.into(), outward: Vec3::from(normal).into() })
        }
        _ => None,
    }
}

/// How far `q` is above the plane `on`, the way that faces; negative below it.
fn above(on: &OutwardPlane, q: Vec3) -> Option<f64> {
    solidcraft_kernel::midsurface::along_axis_to_plane(on, q.into(), on.outward).ok().flatten().map(|down| -down)
}

/// Whether the face `face` of `b`, in the plane `on`, is across from `q`.
fn is_across(b: &ModelBody, face: usize, on: &OutwardPlane, q: Vec3) -> bool {
    solidcraft_kernel::midsurface::onto_plane(on, q.into())
        .is_ok_and(|foot| b.body.point_lies_on_face(face, foot.into(), saved_point_tolerance(b)).ok().flatten().is_some())
}

/// The sheet `face` of the body at `at` in its state, `b`, at its point nearest `p`.
fn sheet_hit(b: &ModelBody, (at, face): (usize, usize), p: Vec3, verified: bool) -> Option<FaceHit> {
    let near = b.body.closest_to_point(&[face], &[], p.into()).ok()??;
    let point = Vec3::from(near.to);
    Some(FaceHit { body: at, face, point, verified, on_point: point.dist(p) <= saved_point_tolerance(b) })
}

/// How well the sheet `face` of `b` fits between the two walls `pair` of a Midsurface, or `None` where
/// it does not lie flat halfway between them or is across from neither. `walls` are the names of the
/// Midsurface's walls and `now` the points on them, two of each a sheet. A wall it is across from
/// counts more where no other sheet has it: the parts of a plate that ribs cut share its underside.
fn fits_between(b: &ModelBody, face: usize, pair: usize, (walls, now): (&[String], &[Vec3])) -> Option<usize> {
    let tol = saved_point_tolerance(b);
    let (own, [a, c]) = (walls.as_chunks::<2>().0.get(pair)?, *now.as_chunks::<2>().0.get(pair)?);
    let on = sheet_plane(b, face)?;
    let (up, down) = (above(&on, a)?, above(&on, c)?);
    if up.abs() <= tol || (up + down).abs() > tol {
        return None;
    }
    let counts = |wall: &String| if walls.iter().filter(|w| *w == wall).count() == 1 { 3 } else { 1 };
    let fit = own.iter().zip([a, c]).filter(|(_, q)| is_across(b, face, &on, *q)).map(|(wall, _)| counts(wall)).sum::<usize>();
    (fit > 0).then_some(fit)
}

/// The two walls that the sheet `name` of a Midsurface lies halfway between, by the names in `walls`
/// and the points on them, two of each a sheet. `None` where no pair of them has it, or several
/// have, or its walls have no names.
pub(crate) fn midsurface_walls_of(st: &ModelState, body: Option<&str>, name: &str, (walls, now): (&[String], &[Vec3])) -> Option<[String; 2]> {
    let (b, face) = sheet_of_number(st, body, name)?;
    walls_beside(b, face, (walls, now))
}

/// The sheet that has the number in `name` now, on its body.
fn sheet_of_number<'a>(st: &'a ModelState, body: Option<&str>, name: &str) -> Option<(&'a ModelBody, usize)> {
    let (_, b, sheets) = sheets_beside(st, body, name)?;
    let names = naming::names(b);
    sheets.into_iter().find(|&f| names.faces.get(f).is_some_and(|own| own == name)).map(|face| (b, face))
}

/// The two walls of the sheet that the pick `name` at `p` is on, in a design that does not say
/// ([`midsurface_sheet_by_walls`]), and whether another sheet could be the one picked. Where the
/// walls do not tell, it is the sheet the point is on: the one with the number, or, as builds number
/// the sheets differently, the only other. `None` where that does not tell.
pub(crate) fn midsurface_walls_in_use(
    st: &ModelState,
    body: Option<&str>,
    name: &str,
    p: Vec3,
    (saved, walls): (&[Vec3], &[String]),
    now: &[Vec3],
) -> Option<([String; 2], bool)> {
    let (b, face, unsure) = match midsurface_sheet_by_walls(st, body, name, p, (saved, walls), now) {
        Some((hit, doubtful)) => (st.bodies.get(hit.body)?, hit.face, doubtful),
        None => {
            let (_, b, sheets) = sheets_beside(st, body, name)?;
            let tol = saved_point_tolerance(b);
            let held: Vec<usize> = sheets.into_iter().filter(|&f| b.body.point_lies_on_face(f, p, tol).ok().flatten().is_some()).collect();
            let numbered = sheet_of_number(st, body, name).map(|(_, face)| face).filter(|face| held.contains(face));
            match (numbered, held.as_slice()) {
                (Some(face), _) => (b, face, false),
                (None, [face]) => (b, *face, true),
                _ => return None,
            }
        }
    };
    Some((walls_beside(b, face, (walls, now))?, unsure))
}

/// The two walls that the sheet `face` of `b` lies halfway between ([`midsurface_walls_of`]).
fn walls_beside(b: &ModelBody, face: usize, (walls, now): (&[String], &[Vec3])) -> Option<[String; 2]> {
    let of_sheet: Vec<(usize, &[String; 2])> =
        walls.as_chunks::<2>().0.iter().enumerate().filter_map(|(pair, own)| Some((fits_between(b, face, pair, (walls, now))?, own))).collect();
    let most = of_sheet.iter().map(|(fit, _)| *fit).max()?;
    let mut best = of_sheet.iter().filter(|(fit, _)| *fit == most);
    let (_, walls) = best.next().filter(|_| best.next().is_none())?;
    walls.iter().all(|w| !w.is_empty()).then(|| (*walls).clone())
}

/// The sheet of a Midsurface picked as `name` at `p`, by the two walls it was between then
/// ([`crate::SheetWalls`]): the one between them now, wherever they went and whatever its number.
/// `walls` are the names of the Midsurface's walls, `saved` the points on them it was made with, and
/// `now` where those are. `None` where it has those walls no more, or that does not tell.
///
/// Pieces of one sheet can fit between its walls alike. Of those it is the one that has the number and
/// is across from `p`. Where these are two, it is the one across from `p`
/// while no wall has moved, so that the pieces are where they were; else the one with the number, and
/// the boolean says that it could be the other.
pub(crate) fn midsurface_sheet_between(
    st: &ModelState,
    body: Option<&str>,
    name: &str,
    p: Vec3,
    between: &[String; 2],
    (saved, walls): (&[Vec3], &[String]),
    now: &[Vec3],
) -> Option<(FaceHit, bool)> {
    let (at, b, sheets) = sheets_beside(st, body, name)?;
    let tol = saved_point_tolerance(b);
    let mut pairs = walls.as_chunks::<2>().0.iter().enumerate().filter(|(_, own)| *own == between);
    let (pair, _) = pairs.next().filter(|_| pairs.next().is_none())?;
    let found: Vec<(usize, usize)> = sheets.into_iter().filter_map(|f| Some((f, fits_between(b, f, pair, (walls, now))?))).collect();
    let most = found.iter().map(|(_, fit)| *fit).max()?;
    let found: Vec<usize> = found.into_iter().filter(|(_, fit)| *fit == most).map(|(f, _)| f).collect();
    let (face, doubtful) = match found.as_slice() {
        [face] => (*face, false),
        several => {
            let names = naming::names(b);
            let numbered = several.iter().copied().find(|&f| names.faces.get(f).is_some_and(|own| own == name));
            let across = |f: &usize| sheet_plane(b, *f).is_some_and(|on| is_across(b, *f, &on, p));
            let mut reached = several.iter().copied().filter(across);
            let reached = reached.next().filter(|_| reached.next().is_none());
            let unmoved = saved.len() == now.len()
                && saved.as_chunks::<2>().0.iter().zip(now.as_chunks::<2>().0).all(|([a, c], [a_now, c_now])| {
                    // Each wall by its own plane, square to the way through the two.
                    let still = |was: &Vec3, is: &Vec3| {
                        above(&OutwardPlane { point: (*was).into(), outward: (*a - *c).into() }, *is).is_some_and(|moved| moved.abs() <= tol)
                    };
                    still(a, a_now) && still(c, c_now)
                });
            match (numbered, reached) {
                (_, Some(reached)) if unmoved => (reached, false),
                (Some(numbered), reached) => (numbered, reached != Some(numbered)),
                (None, reached) => (reached?, true),
            }
        }
    };
    // The names of the walls tell, not the place: that is as certain as a face's own name.
    Some((sheet_hit(b, (at, face), p, true)?, doubtful))
}

/// The sheet of a Midsurface saved as `name` (`F3:face:0`) at the point `p`, found by its walls:
/// `saved` are the two points on the walls of each sheet that the Midsurface was made with, and
/// `now` where those are in this state, the walls found again by their own names. `None` where
/// that does not tell, and the number and the point have to.
///
/// Both `saved` and `p` are of the design as it was drawn, whatever was edited since, so the sheet
/// picked is the one halfway between the two walls that `p` was halfway between (#39192). The
/// number, its place in the kernel's face order, may be another sheet's by now, and so may the
/// place where `p` is. Two ribs in line have one halfway plane: of those, the one that the point
/// went to with its walls. So have the parts of a plate parted by a rib, which have a wall in common
/// (`walls` are the names of the two walls of each sheet): there the rib may have moved past the
/// point, so the number stands when it is of one of the parts, and the boolean says that the point
/// went to another.
///
/// The number stands as well where its sheet still holds `p`: the sheet may have been picked after
/// an edit had moved the walls. Where the walls are another sheet's, that and a parallel sheet of the
/// number both fit what was saved, and the boolean says so. The same goes where neither holds `p` and
/// both reach across from it, once a wall has moved.
pub(crate) fn midsurface_sheet_by_walls(
    st: &ModelState,
    body: Option<&str>,
    name: &str,
    p: Vec3,
    (saved, walls): (&[Vec3], &[String]),
    now: &[Vec3],
) -> Option<(FaceHit, bool)> {
    let (at, b, sheets) = sheets_beside(st, body, name)?;
    if !p.is_finite() || saved.len() != now.len() {
        return None;
    }
    let tol = saved_point_tolerance(b);
    let on = |face: usize, q: Vec3| b.body.point_lies_on_face(face, q, tol).ok().flatten().is_some();
    let names = naming::names(b);
    let numbered = sheets.iter().copied().find(|&f| names.faces.get(f).is_some_and(|own| own == name));
    // Each sheet halfway between the walls the point was halfway between, and whether it reaches
    // the place the point went to with them.
    let mut found: Vec<(usize, bool, usize)> = Vec::new();
    for &face in &sheets {
        let Some(plane) = sheet_plane(b, face) else { continue };
        let Some(up) = above(&plane, p) else { continue };
        for (pair, (was, is)) in saved.as_chunks::<2>().0.iter().zip(now.as_chunks::<2>().0).enumerate() {
            let [Some(a), Some(c), Some(a_now), Some(c_now)] = [was[0], was[1], is[0], is[1]].map(|q| above(&plane, q)) else { continue };
            let between = a_now.abs() > tol && (a_now + c_now).abs() <= tol;
            let picked = (2.0 * up - a - c).abs() <= 2.0 * tol;
            if between && picked && is.iter().any(|q| is_across(b, face, &plane, *q)) {
                found.push((face, is_across(b, face, &plane, p), pair));
                break;
            }
        }
    }
    let hit = |face: usize| sheet_hit(b, (at, face), p, names.verified(face)).map(|hit| FaceHit { on_point: false, ..hit });
    // Whether two pairs of walls have one in common: two parts of one plate.
    let parted = |i: usize, k: usize| {
        let of = |pair: usize| walls.get(2 * pair..2 * pair + 2).unwrap_or_default();
        of(i).iter().any(|w| !w.is_empty() && of(k).iter().any(|v| strip_piece(v) == strip_piece(w)))
    };
    let mut reached = found.iter().filter(|(_, reaches, _)| *reaches);
    let (first, second) = (reached.next(), reached.next());
    let own = numbered.and_then(|f| found.iter().find(|(face, ..)| *face == f));
    if let Some(f) = numbered.filter(|&f| on(f, p)) {
        return if own.is_some() || found.is_empty() { None } else { Some((hit(f)?, true)) };
    }
    // Whether the walls of the sheet found, and all beside it, are where they were: then none can
    // have stood where another was when the point was picked.
    let unmoved = |face: usize| {
        let Some(plane) = sheet_plane(b, face) else { return false };
        saved.as_chunks::<2>().0.iter().zip(now.as_chunks::<2>().0).all(|(was, is)| {
            let [Some(a), Some(c), Some(a_now), Some(c_now)] = [was[0], was[1], is[0], is[1]].map(|q| above(&plane, q)) else { return false };
            (a_now - c_now).abs() < 0.5 * is[0].dist(is[1]) || (a_now - a).abs() <= tol && (c_now - c).abs() <= tol
        })
    };
    // The number's own sheet, where it is beside the one found and reaches across from the point: the
    // point may have been picked on that, after its walls had moved to where the others were. Unless
    // the sheet found holds the point, or no wall moved, that one stands.
    let beside = |face: usize| {
        numbered
            .filter(|&f| own.is_none() && !flat_and_not_parallel(b, f, face))
            .filter(|&f| sheet_plane(b, f).is_some_and(|plane| is_across(b, f, &plane, p)))
    };
    let (face, doubtful) = match (own, found.as_slice(), first, second) {
        (Some((own, false, i)), _, Some((face, _, k)), None) => {
            if parted(*i, *k) {
                (own, true)
            } else {
                (face, false)
            }
        }
        (Some((own, reaches, _)), ..) => (own, !reaches && first.is_some()),
        (None, [(face, ..)], ..) | (None, _, Some((face, ..)), None) => match beside(*face) {
            Some(f) if !on(*face, p) && !unmoved(*face) => return Some((hit(f)?, true)),
            other => (face, other.is_some()),
        },
        _ => return None,
    };
    Some((hit(*face)?, doubtful))
}

/// Whether faces `f` and `g` of `b` both lie in planes, and those are not parallel.
fn flat_and_not_parallel(b: &ModelBody, f: usize, g: usize) -> bool {
    sheet_plane(b, f).zip(sheet_plane(b, g)).is_some_and(|(f, g)| solidcraft_kernel::midsurface::planes_angle(&f, &g).is_ok_and(|a| !a.parallel))
}

/// Whether two faces are certainly no rigid copies of each other: surfaces of different kinds,
/// or different areas.
fn differs_in_shape(a: &ModelBody, fa: usize, b: &ModelBody, fb: usize) -> bool {
    let kind = |body: &ModelBody, face| body.body.face_exact(face).map(|f| std::mem::discriminant(&f));
    let kinds = matches!((kind(a, fa), kind(b, fb)), (Some(x), Some(y)) if x != y);
    let areas = matches!((a.body.face_area(fa), b.body.face_area(fb)), (Ok(Some(x)), Ok(Some(y))) if (x - y).abs() > 1e-6 * x.max(y));
    kinds || areas
}

/// An edge of a rib's face saved by the face's number (`F7:face:2|F3:+z`, see
/// [`numbered_rib_face`]), on either side of the name or both. A side named so answers to any face
/// rib `F7` made; any other side, to the face with that name, or, when none has it, to the pieces
/// of the face it is a piece of: a piece told apart by the faces around it names the rib's faces
/// the old way too (`F2:inner(F1:-z)#[F2:inner(F1:+x),F7:face:2]`). The edge is the one exact edge
/// between such faces that the saved point lies on, as [`recover_positional_edge`] finds one. A
/// sheet feature's faces saved by their numbers (`F3:face:7|F3:face:8`, as builds before #6748
/// named them, see [`numbered_sheet_face`]) answer the same way, unless the feature still numbers
/// a face of the body; so do the faces a Combine numbered ([`face_of_combine`]), at the exact point.
fn recover_numbered_rib_edge(b: &ModelBody, name: &str, near: Vec3) -> Option<EdgeHit> {
    if b.body.is_mesh() || !near.is_finite() || b.body.face_count() > MAX_PROJECTION_RECOVERY_FACES {
        return None;
    }
    let parts = split_top_level_bars(strip_edge_number(name));
    let [fa, fb] = parts.as_slice() else { return None };
    let names = naming::names(b);
    let numbers = |fid: u64| names.faces.iter().any(|own| numbered_face_feature(own) == Some(fid));
    let of_rib = |fid: u64| !rib_face_makers(b, fid).is_empty();
    let combined = |fid: u64| faces_after_combine(b, &names, fid);
    let renamed = |fid: u64| of_rib(fid) || (feature_is_sheet(b, fid) && !numbers(fid)) || combined(fid).is_some();
    let rib = |part: &str| numbered_face_feature(part).filter(|fid| renamed(*fid) && !names.faces.iter().any(|own| own == part));
    if rib(fa).is_none() && rib(fb).is_none() {
        return None;
    }
    let side = |part: &str| -> Vec<usize> {
        match rib(part) {
            Some(fid) => {
                if let Some(faces) = combined(fid) {
                    return faces;
                }
                let makers = rib_face_makers(b, fid);
                // A sheet's feature reaches no rib: its own faces stand for the number.
                rib_faces(&names, if makers.is_empty() { std::slice::from_ref(&fid) } else { &makers }).collect()
            }
            None => {
                let exact: Vec<usize> = names.faces.iter().enumerate().filter(|(_, own)| own.as_str() == part).map(|(face, _)| face).collect();
                let whole = strip_piece(part);
                if !exact.is_empty() || whole == part {
                    return exact;
                }
                names.faces.iter().enumerate().filter(|(_, own)| strip_piece(own) == whole).map(|(face, _)| face).collect()
            }
        }
    };
    let (sa, sb) = (side(fa), side(fb));
    // A pattern's, mirror's or Combine's numbers are new to this recovery: their point is exact. A plain
    // rib's and a sheet's keep the reach they had.
    let copied = |fid: u64| {
        let makers = rib_face_makers(b, fid);
        (!makers.is_empty() && makers != [fid]) || combined(fid).is_some()
    };
    let reach = if [fa, fb].iter().any(|part| rib(part).is_some_and(copied)) { saved_point_tolerance(b) } else { pick_reach(b) };
    edge_at_saved_pick(b, &sa, &sb, near, reach)
}

/// The one B-rep edge between the two sets of faces whose curve passes through the saved pick.
fn edge_at_saved_pick(b: &ModelBody, sa: &[usize], sb: &[usize], near: Vec3, reach: f64) -> Option<EdgeHit> {
    let topology = b.body.topology();
    let mut on = (0..topology.edge_count()).filter(|&i| {
        let Some([p, q]) = topology.edge_face_pair(i) else { return false };
        let (p, q) = (p as usize, q as usize);
        ((sa.contains(&p) && sb.contains(&q)) || (sa.contains(&q) && sb.contains(&p)))
            && solidcraft_kernel::edge_distance(&b.body, i, near).ok().flatten().is_some_and(|d| d <= reach)
    });
    let edge = on.next().filter(|_| on.next().is_none())?;
    Some(EdgeHit { edge, point: near, verified: false, on_point: true })
}

/// The `F2` and the number of a side face named after a sketch line (`F2:side:l1`): `None` for any
/// other name (a numbered piece, a face between neighbours, an arc's side).
fn side_line_name(name: &str) -> Option<(&str, &str)> {
    let (stem, id) = name.split_once(":side:l")?;
    (!stem.is_empty() && !stem.contains(':') && !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit())).then_some((stem, id))
}

/// A side face whose sketch line was replaced (#16661): the line was deleted and another drawn
/// where it was, so the new line's side face has a new name (`F2:side:l5`) and the stored one
/// (`F2:side:l1`) names nothing. The stored point still lies on the face of the line now there:
/// that face, when it is the one side face of the same feature the point lies on. A line drawn
/// anywhere else leaves the point on no side face, and the name finds nothing, as before.
fn replaced_side_line(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    let (stem, _) = side_line_name(name)?;
    if !p.is_finite() {
        return None;
    }
    let mut found: Option<FaceHit> = None;
    for (bi, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh() && b.body.face_count() <= MAX_PROJECTION_RECOVERY_FACES) {
        let names = naming::names(b);
        for (face, own) in names.faces.iter().enumerate() {
            if side_line_name(own).is_none_or(|(s, _)| s != stem) {
                continue;
            }
            let Some((_, point)) = on_face(b, face, p) else { continue };
            if found.is_some() {
                return None;
            }
            found = Some(FaceHit { body: bi, face, point, verified: names.verified(face), on_point: true });
        }
    }
    found
}

/// A numbered piece of a round face (`F2:side:c1#2`, from an older kernel) on whichever
/// one body recovers it as its whole face (#13252): see [`recover_numbered_projected_face`] for
/// when that is safe. `None` when no body, or more than one, does.
fn recover_numbered_face_in(st: &ModelState, name: &str, p: Vec3, round: bool) -> Option<FaceHit> {
    if !name.contains('#') && !(round && name.contains(":side:")) {
        return None;
    }
    let mut found = None;
    for (body, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let recovered = recover_numbered_projected_face(b, name, p).or_else(|| if round { recover_round_face(b, name, p) } else { None });
        if let Some((face, point)) = recovered {
            if found.is_some() {
                return None;
            }
            // Recovery may project a stale diameter pick onto the wall.
            let on_point = on_face(b, face, p).is_some();
            found = Some(FaceHit { body, face, point, verified: true, on_point });
        }
    }
    found
}

/// The one body of `st` with a face the stored face name finds, as [`locate_face`] looks for it.
/// `None` when no body has one, several do, or the name is one saved before format 14.
pub(crate) fn face_body<'a>(st: &'a ModelState, name: &str) -> Option<&'a ModelBody> {
    if let Some((body, _)) = crate::sheet::split_sheet_face_name(name) {
        return st.bodies.iter().find(|b| b.name == body && !b.body.is_mesh());
    }
    if name.is_empty() || legacy_name(name).is_some() {
        return None;
    }
    let solids = || st.bodies.iter().filter(|b| !b.body.is_mesh());
    naming::warm_names(solids());
    let mut exact = solids().filter(|b| body_has_exact_face_named(b, name));
    match (exact.next(), exact.next()) {
        (Some(b), None) => return Some(b),
        (Some(_), Some(_)) => return None,
        (None, _) => {}
    }
    let mut fallback = solids().filter(|b| unique_resuffixed_on_body(&naming::names(b), name).is_some());
    match (fallback.next(), fallback.next()) {
        (Some(b), None) => Some(b),
        _ => None,
    }
}

/// The one body of `st` with a single direct match for `name`. A level pick whose name
/// needs piece selection, recovery, or a fallback to its point may read other bodies.
pub(crate) fn exact_level_face_body<'a>(st: &'a ModelState, name: &str, p: Vec3) -> Option<&'a ModelBody> {
    let body = face_body(st, name)?;
    let names = naming::names(body);
    let mut faces = (0..names.faces.len()).filter_map(|i| crate::history_names::matches(&names, i, name).filter(|m| exactly(*m)));
    (faces.next() == Some(Match::Exact) && faces.next().is_none()).then_some(())?;
    let bi = st.bodies.iter().position(|b| std::ptr::eq(b, body))?;
    face_resolved_on_body(st, bi, name, p).then_some(body)
}

/// [`locate_face`] for a feature that works on the faces of the body called `body` (a shell, a
/// draft…): the face of that body the name finds, found without working out the names of every
/// other body (a body named from geometry is meshed for it: seconds in a large model). When
/// that body has no such face, as [`locate_face`] over every body: the name moved to another
/// body (a combine took the face). The same face on another body (a copy of this one) does not
/// make this body's face ambiguous.
pub fn locate_face_on_body(st: &ModelState, body: Option<&str>, name: &str, p: Vec3) -> Option<FaceHit> {
    locate_face_on_body_with(st, body, name, p, false)
}

/// Offset may recover the whole wall of an unchanged standalone cylinder.
/// The boolean records whether a numbered piece was recovered as the whole wall. Keep this
/// separate from general face lookup: removing that wall in a shell would remove
/// material outside the old numbered piece.
pub(crate) fn locate_offset_face_on_body(doc: &crate::Document, st: &ModelState, body: Option<&str>, name: &str, p: Vec3) -> Option<(FaceHit, bool)> {
    if let Some(hit) = locate_face_on_body(st, body, name, p) {
        return Some((hit, false));
    }
    let mut found = None;
    for (i, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh() && body.is_none_or(|owner| b.name == owner)) {
        // The body's last feature is the Cylinder that made it as a new body, so nothing has
        // changed it since. This reads the design alone, so a body detached for the cache
        // qualifies too and no body is kept out of the cache for it.
        let Some(producer) = doc.feature(b.feature) else { continue };
        if !matches!(producer.kind, crate::FeatureKind::Cylinder { operation: crate::Operation::NewBody, .. }) {
            continue;
        }
        let Some((face, stem)) = numbered_whole_face(b, name, p) else { continue };
        if stem != format!("F{}:side", producer.id) || !naming::names(b).verified(face) {
            continue;
        }
        let Some((face, point)) = on_face(b, face, p) else { continue };
        if found.is_some() {
            return None;
        }
        found = Some((FaceHit { body: i, face, point, verified: true, on_point: true }, true));
    }
    found
}

/// Look up a face strictly on its recorded owner. A missing or split face cannot be replaced
/// by a face of a different body that inherited the same name.
pub(crate) fn locate_owned_face(st: &ModelState, body: &str, name: &str, p: Vec3) -> Option<FaceHit> {
    let owner = st.bodies.iter().enumerate().find(|(_, b)| b.name == body && !b.body.is_mesh())?;
    locate_in(std::iter::once(owner), name, Some(p)).ok()
}

/// [`locate_face_on_body`] with the recovery of a thread's face: a round side (cylinder or cone) saved by
/// 0.30.1 as a numbered piece (`F1:side#2`) or a round tool's wall under a later index
/// (`F4:bore:side:1`) is found as the whole face it is now, when it is the only face of its stem
/// and the saved pick lies on it (#16602). A thread wants the whole
/// face whatever piece it was saved on. Offset has a separate, constructor-proven recovery;
/// features such as Shell must not take in material the old piece never covered.
pub fn locate_thread_face_on_body(st: &ModelState, body: Option<&str>, name: &str, p: Vec3) -> Option<FaceHit> {
    locate_face_on_body_with(st, body, name, p, true)
}

/// A groove can split a shaft's wall into many crests and leave the other end intact.
/// A thread picked on the whole wall can still use the one verified piece at its pick,
/// but only if every piece belongs to the same cylinder on one body.
pub(crate) fn split_thread_face(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    let (core, _) = crate::history_names::instance_suffix(name);
    if !p.is_finite() || strip_piece(core) != core {
        return None;
    }
    let (body, pieces) = split_face_pieces(st, name)?;
    let b = st.bodies.get(body)?;
    let cylinder = |face| solidcraft_kernel::face_surface(&b.body, face).filter(|s| matches!(s, solidcraft_kernel::FaceSurface::Cylinder { .. }));
    let wall = cylinder(*pieces.first()?)?;
    // A click on a display chord can lie just inside the cylinder. Allow that deviation
    // only towards the wall, never past the trimmed edges of a piece.
    let (foot, _) = solidcraft_kernel::datum::surface_foot_and_normal(wall, p).ok()?;
    let tol = on_tolerance(b);
    if p.dist(foot) > b.display_tol().max(tol) {
        return None;
    }
    let region = b.body.exact_bounds().ok()?;
    let mut hit = None;
    for face in pieces {
        if !solidcraft_kernel::same_surface(&wall, &cylinder(face)?, tol, &region) {
            return None;
        }
        if let Some(point) = b.body.point_lies_on_face(face, foot, tol).ok()? {
            if hit.is_some() || !naming::names(b).verified(face) {
                return None;
            }
            hit = Some(FaceHit { body, face, point, verified: true, on_point: true });
        }
    }
    hit
}

/// Whether [`locate_face_on_body`] resolves `name` directly on `st.bodies[body_index]` without
/// falling back to scanning other bodies in `st`.
pub(crate) fn face_resolved_on_body(st: &ModelState, body_index: usize, name: &str, p: Vec3) -> bool {
    if crate::sheet::split_sheet_face_name(name).is_some() || legacy_name(name).is_some() {
        return false;
    }
    let Some(b) = st.bodies.get(body_index).filter(|b| !b.body.is_mesh()) else {
        return false;
    };
    locate_in(std::iter::once((body_index, b)), name, Some(p)).is_ok()
}

/// The one body of `st` (not a mesh) with a face named `name` exactly or as a piece, when `name`
/// also resolves on that body alone: then a lookup of `name` with no body named
/// ([`locate_face_on_body`], [`locate_level_face_on_body`]) finds it on that body and nowhere
/// else, whatever the other bodies are. `None` for a legacy or sheet name, a name no body or
/// several bodies hold, or one found on its body only by a fallback.
pub(crate) fn sole_exact_face_body(st: &ModelState, name: &str, p: Vec3) -> Option<usize> {
    if crate::sheet::split_sheet_face_name(name).is_some() || legacy_name(name).is_some() {
        return None;
    }
    let mut owner = None;
    for (i, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let names = naming::names(b);
        if (0..names.faces.len()).any(|face| crate::history_names::matches(&names, face, name).is_some_and(exactly)) && owner.replace(i).is_some() {
            return None;
        }
    }
    let i = owner?;
    face_resolved_on_body(st, i, name, p).then_some(i)
}

/// [`locate_face_on_body`] for a face that stands only for where it lies: an extrude's From or To
/// face, or a hole's start or To face. When the named face is now split into pieces (a letter with
/// a closed hole cut into it leaves an island of it, #22281), every piece lies on the face's own
/// surface, so the piece the saved point lies on stands for the face as well as the face did: see
/// [`split_face_piece`]. Likewise, when a neighbour-qualified piece name (`F3:link:<hash>#[…]`)
/// loses an unrelated neighbour (e.g. a distant cut deleted in a linked component makes the face
/// whole again, or a re-split leaves sibling pieces sharing inherited neighbours), the face of
/// that stem with surviving context that the saved point lies on stands for the same surface: see
/// [`resuffixed_level_face`]. A feature that works on the face's material (a shell, an offset
/// face, a draft) still uses [`locate_face_on_body`] and refuses split or un-split faces.
pub fn locate_level_face_on_body(st: &ModelState, body: Option<&str>, name: &str, p: Vec3) -> Option<FaceHit> {
    locate_face_on_body(st, body, name, p)
        .or_else(|| split_face_piece(st, name, p))
        .or_else(|| resuffixed_level_face(st, body, name, p))
        .or_else(|| numbered_level_face(st, body, name, p))
}

/// For an extrude's To or From face whose name several bodies' faces carry, when an edit moved the
/// face it was picked on off the saved point `p`: the one of them `p` stands straight above or
/// below (its nearest point to `p` lies along its normal there). A face moved along that normal (a
/// height edited) still holds the point's foot, and a same-named face beside it does not (#31231).
/// `None` when a face still holds the point, or when no face or several stand under it.
pub fn face_moved_along_normal(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    if !p.is_finite() || name.is_empty() || legacy_name(name).is_some() {
        return None;
    }
    let mut under = None;
    for (bi, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let names = naming::names(b);
        if sheet_unsure(b, &names, name, p) {
            return None;
        }
        let tolerance = on_tolerance(b);
        for face in (0..names.faces.len()).filter(|&f| crate::history_names::matches(&names, f, name).is_some_and(exactly)) {
            let nearest = solidcraft_kernel::point_closest(p, &b.body, solidcraft_kernel::Members::Faces(&[face])).ok()??;
            let (distance, point) = (nearest.distance, nearest.to);
            if distance <= tolerance {
                return None;
            }
            if b.body
                .face_normal_at(face, point)
                .ok()
                .flatten()
                .is_some_and(|n| solidcraft_geom::measure::distance_to_line(point.into(), n.into(), p.into()) <= tolerance)
            {
                if under.is_some() {
                    return None;
                }
                under = Some(FaceHit { body: bi, face, point, verified: names.verified(face), on_point: false });
            }
        }
    }
    under
}

/// For a hole's start face saved under a name that several bodies' faces carry exactly at the
/// saved point `p`: the one face the hole's `axis` enters, its outward normal against the
/// drilling direction. A Combine that keeps its tool leaves such a pair (#25379): the cut body's
/// new face and the tool's face it came from lie on each other and keep the tool face's name,
/// facing opposite ways, so the point alone cannot tell them apart ([`locate_in`] refuses it).
/// `None` without a finite point and axis, or when not exactly one such face is entered.
pub fn hole_entry_face(st: &ModelState, name: &str, p: Vec3, axis: Vec3) -> Option<FaceHit> {
    if !p.is_finite() || !axis.is_finite() || name.is_empty() || legacy_name(name).is_some() {
        return None;
    }
    let axis = crate::unit_direction(axis)?;
    let mut entered = st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()).flat_map(|(bi, b)| {
        let names = naming::names(b);
        let sure = !sheet_unsure(b, &names, name, p);
        (0..names.faces.len())
            .filter(|_| sure)
            .filter(|&f| crate::history_names::matches(&names, f, name).is_some_and(exactly))
            .filter_map(|f| on_face(b, f, p))
            .filter(|&(face, point)| b.body.face_normal_at(face, point).ok().flatten().is_some_and(|n| n.dot(axis) < -1e-6))
            .map(|(face, point)| FaceHit { body: bi, face, point, verified: names.verified(face), on_point: true })
            .collect::<Vec<_>>()
    });
    let hit = entered.next()?;
    entered.next().is_none().then_some(hit)
}

/// For an extrude's To or From face, or a revolve's To face, saved under a name that several
/// bodies' faces carry exactly at the saved point `p`: the first of them, when every one is flat
/// and all lie on one plane. The halves of a split both keep the cut face's name (#31138). An
/// extrude's end stands only for where its face lies, and a revolve's for the point on it: the
/// same on either half. `None` without a finite
/// point, when fewer than two faces hold the point, or when one of them is curved or on another
/// plane.
pub fn coplanar_level_face(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    if !p.is_finite() || name.is_empty() || legacy_name(name).is_some() {
        return None;
    }
    let held: Option<Vec<_>> = st
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| !b.body.is_mesh())
        .flat_map(|(bi, b)| {
            let names = naming::names(b);
            let sure = !sheet_unsure(b, &names, name, p);
            (0..names.faces.len())
                .filter(|&f| sure && crate::history_names::matches(&names, f, name).is_some_and(exactly))
                .filter_map(|f| on_face(b, f, p))
                .map(|(face, point)| (FaceHit { body: bi, face, point, verified: names.verified(face), on_point: true }, b.body.planar_face(face)))
                .collect::<Vec<_>>()
        })
        .map(|(hit, plane)| plane.map(|plane| (hit, plane)))
        .collect();
    let held = held?;
    let (first, plane) = held.first()?;
    (held.len() > 1 && held.iter().all(|(_, other)| solidcraft_kernel::planar::same_plane(plane, other))).then_some(*first)
}

/// For a plane read from a face whose name several bodies' faces carry, saved without its body
/// (before #33219): the first of those faces, when every one is flat, all lie on one plane and
/// all face the same way, so each of them gives the same plane. The halves of a split box share
/// their side faces so; their cut faces face each other and are not told apart. The hit's point
/// is the saved point `p`, which need not lie on the face. `None` for fewer than two such faces.
pub(crate) fn same_plane_face(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    if !p.is_finite() || name.is_empty() || legacy_name(name).is_some() {
        return None;
    }
    let mut first: Option<(FaceHit, _)> = None;
    let mut several = false;
    for (body, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let names = naming::names(b);
        for face in (0..names.faces.len()).filter(|&f| crate::history_names::matches(&names, f, name).is_some_and(exactly)) {
            let plane = b.body.planar_face(face)?;
            match &first {
                None => first = Some((FaceHit { body, face, point: p, verified: names.verified(face), on_point: false }, plane)),
                Some((_, one)) => {
                    let normal = |plane| solidcraft_kernel::planar::plane_normal(plane).into();
                    if !solidcraft_kernel::planar::same_plane(one, &plane) || !solidcraft_kernel::points::same_direction(normal(one), normal(&plane))
                    {
                        return None;
                    }
                    several = true;
                }
            }
        }
    }
    first.filter(|_| several).map(|(hit, _)| hit)
}

/// For a surface-level reference saved under a numbered piece (`stem#k`, `stem#[…]#k`: only its
/// number told it from pieces nothing else told apart): the one face of that stem the saved point
/// `p` lies on. An edit can leave the face whole again, or split it otherwise, so the number ranks
/// other pieces or none; every piece of a face lies on that face's surface, so the face of the
/// stem that holds the point is at the level the pick stood for. Prefers the target `body` (when
/// named) before scanning all solid bodies, as [`locate_face_on_body`] does. `None` without a
/// point, for any other name, or when the point lies on no face of the stem or on several.
fn numbered_level_face(st: &ModelState, body: Option<&str>, name: &str, p: Vec3) -> Option<FaceHit> {
    if !p.is_finite() || name.is_empty() || legacy_name(name).is_some() || crate::sheet::split_sheet_face_name(name).is_some() {
        return None;
    }
    let (core, _) = crate::history_names::instance_suffix(name);
    let (_, number) = core.rsplit_once('#')?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let search = |bodies: &[(usize, &ModelBody)]| -> Option<FaceHit> {
        let mut on = bodies.iter().flat_map(|&(bi, b)| {
            let names = naming::names(b);
            (0..names.faces.len())
                .filter(|&f| crate::history_names::matches(&names, f, name).is_some())
                .filter_map(|f| on_face(b, f, p))
                .map(|(face, point)| FaceHit { body: bi, face, point, verified: names.verified(face), on_point: true })
                .collect::<Vec<_>>()
        });
        let hit = on.next()?;
        on.next().is_none().then_some(hit)
    };
    if let Some(i) = body.and_then(|n| st.bodies.iter().position(|b| b.name == n))
        && let Some(b) = st.bodies.get(i).filter(|b| !b.body.is_mesh())
        && let Some(hit) = search(&[(i, b)])
    {
        return Some(hit);
    }
    let solids: Vec<(usize, &ModelBody)> = st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()).collect();
    search(&solids)
}

/// A tangent plane reads a surface, not the material bounded by a face. A boolean may
/// merge its picked face into another face on that same surface (#4361). Accept only an
/// exact history alias on a verified analytic face containing the saved pick, uniquely
/// across all bodies. Material-changing features must continue to refuse these aliases.
pub fn merged_surface_face(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    if !p.is_finite() || name.is_empty() || legacy_name(name).is_some() {
        return None;
    }
    let mut found = None;
    for (body, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let names = naming::names(b);
        for face in 0..names.faces.len() {
            if !names.verified(face) || !matches!(crate::history_names::matches(&names, face, name), Some(crate::history_names::Match::Alias)) {
                continue;
            }
            // A lemon (a turned barrel's side, #34092) is not found here, as before it was read as
            // a torus.
            solidcraft_kernel::face_surface(&b.body, face).filter(|s| !s.is_lemon())?;
            let Some((_, point)) = on_face(b, face, p) else { continue };
            if found.is_some() {
                return None;
            }
            found = Some(FaceHit { body, face, point, verified: true, on_point: true });
        }
    }
    found
}

/// For a reference that reads only a face's surface (a tangent plane), saved under a piece name
/// (`stem#k`, `stem#[…]`, `stem#[…]#k`) whose stem now names one face: that face, when the
/// saved point moved onto the face's surface (its foot there, along the surface's normal) lands
/// on the face. An edit can join the pieces into one face again (the cut that split it no longer
/// reaches it) and move the face off the saved point at the same time (a smaller radius): then no
/// piece name and no point find it. Every piece lay on the stem's surface, so the one face of the
/// stem is the surface the pick stood for, and the foot is where the pick is now, at the same
/// angle round a round face. A point whose foot falls past the face's edges (beyond the end of a
/// cylinder) still finds nothing. The hit is not `on_point`: the caller says that it found the face
/// by geometry. `None` for a name that is no piece name, without a point, for a face that is no
/// plane, cylinder, cone, sphere or torus, or when the stem names no face or several, on one body
/// or across bodies.
pub fn whole_again_surface_face(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    if !p.is_finite() || name.is_empty() || legacy_name(name).is_some() || crate::sheet::split_sheet_face_name(name).is_some() {
        return None;
    }
    let (core, _) = crate::history_names::instance_suffix(name);
    if naming::strip_piece(core) == core {
        return None;
    }
    let mut found = None;
    for (bi, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let names = naming::names(b);
        for face in (0..names.faces.len()).filter(|&f| crate::history_names::matches(&names, f, name).is_some()) {
            if found.is_some() {
                return None;
            }
            found = Some((bi, face, names.verified(face)));
        }
    }
    let (body, face, verified) = found?;
    let b = st.bodies.get(body)?;
    // A lemon (a turned barrel's side, #34092) is not found here, as before it was read as a torus.
    let surface = solidcraft_kernel::face_surface(&b.body, face).filter(|s| !s.is_lemon())?;
    let (foot, _) = solidcraft_kernel::datum::surface_foot_and_normal(surface, p).ok()?;
    let (face, point) = on_face(b, face, foot)?;
    Some(FaceHit { body, face, point, verified, on_point: false })
}

/// For a surface-level reference (`Hole`, `Extrude` From/To, …) saved under a non-numbered
/// neighbour-qualified face name (`stem#[ctx1, ctx2, …]`): recover the face of `stem` after an
/// unrelated neighbour inside `#[…]` disappeared or changed (for example, deleting a distant cut
/// inside a linked component and running `component.relink`).
///
/// Refuses legacy names, sheet names, numbered pieces (`#k` / `#[…]#k`), index-only qualifiers,
/// and missing Split Face roles (`F<n>:split:…`). Prefers the target `body` (when named) before
/// scanning all solid bodies, matching [`locate_face_on_body`]. First takes the unique candidate
/// whose exact surface contains `p` (preferring candidates with surviving context `matched > 0`);
/// otherwise, if the surface shifted, takes the single unique candidate retaining at least half of
/// its recorded qualifier neighbours (`matched * 2 >= total`).
fn resuffixed_level_face(st: &ModelState, body: Option<&str>, name: &str, p: Vec3) -> Option<FaceHit> {
    if name.is_empty()
        || legacy_name(name).is_some()
        || crate::sheet::split_sheet_face_name(name).is_some()
        || !qualified(name)
        || told_apart_by_index_only(name)
    {
        return None;
    }
    let search = |bodies: &[(usize, &ModelBody)]| -> Option<FaceHit> {
        let mut cands: Vec<(usize, &ModelBody, usize, usize, usize)> = Vec::new();
        for &(bi, b) in bodies {
            let names = naming::names(b);
            for face in 0..names.faces.len() {
                if !matches!(crate::history_names::matches(&names, face, name), Some(Match::Stem)) {
                    continue;
                }
                let Some(status) = crate::history_names::qualifier_status(&names, face, name, "") else { continue };
                if status.missing.iter().any(|m| crate::history_names::is_piece_role(m)) {
                    continue;
                }
                let total = status.matched + status.missing.len();
                cands.push((bi, b, face, status.matched, total));
            }
        }
        if cands.is_empty() {
            return None;
        }
        if p.is_finite() {
            let mut on_overlap = cands.iter().filter(|&&(_, _, _, m, _)| m > 0).filter_map(|&(bi, b, face, ..)| {
                let (_, point) = on_face(b, face, p)?;
                Some(FaceHit { body: bi, face, point, verified: naming::names(b).verified(face), on_point: true })
            });
            if let Some(hit) = on_overlap.next() {
                return on_overlap.next().is_none().then_some(hit);
            }
            let mut on_any = cands.iter().filter_map(|&(bi, b, face, ..)| {
                let (_, point) = on_face(b, face, p)?;
                Some(FaceHit { body: bi, face, point, verified: false, on_point: true })
            });
            if let Some(hit) = on_any.next() {
                return on_any.next().is_none().then_some(hit);
            }
        }
        if let &[(bi, b, face, matched, total)] = cands.as_slice()
            && matched > 0
            && matched.saturating_mul(2) >= total
        {
            let target = if p.is_finite() { p } else { Vec3::ZERO };
            let point = solidcraft_kernel::point_closest(target, &b.body, solidcraft_kernel::Members::Faces(&[face])).ok()??.to;
            return Some(FaceHit { body: bi, face, point, verified: naming::names(b).verified(face), on_point: false });
        }
        None
    };

    if let Some(i) = body.and_then(|n| st.bodies.iter().position(|b| b.name == n))
        && let Some(b) = st.bodies.get(i).filter(|b| !b.body.is_mesh())
        && let Some(hit) = search(&[(i, b)])
    {
        return Some(hit);
    }
    let solids: Vec<(usize, &ModelBody)> = st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()).collect();
    search(&solids)
}

/// The one piece of a split face that point `p` lies on (exactly, as [`on_face`] decides), when
/// the stored name `name` is the whole face's (not a piece told apart by its neighbours, nor a name
/// saved before format 14), and all the faces answering to it are on one body. When the point lies
/// on none of them and the pieces are flat and on one plane, the piece nearest it ([`nearest_split_face_piece`]): the
/// cut that split the face now also covers the point (it was picked between two letters, and new
/// words put a letter there), and every piece lies on the face's plane, which is all a level
/// reference stands for. The point is moved onto that piece, as onto a whole face that moved. `None`
/// when the point lies on several (an edge they share), on none of the pieces when they are not flat
/// or not on one plane (each piece of a curved face is at another level), or the pieces are on
/// several bodies.
fn split_face_piece(st: &ModelState, name: &str, p: Vec3) -> Option<FaceHit> {
    if !p.is_finite() {
        return None;
    }
    let (bi, pieces) = split_face_pieces(st, name)?;
    let b = st.bodies.get(bi)?;
    let (face, point, on_point) = piece_for_point(b, pieces, p)?;
    Some(FaceHit { body: bi, face, point, verified: naming::names(b).verified(face), on_point })
}

/// [`split_face_piece`] on one body: the piece of the face named `name` (the whole face's name,
/// split into two or more pieces on `body`) that `p` lies on, else the nearest of them when they
/// are flat and on one plane; the face and the point on it. A joint on a linked part's face that a
/// cut in that part splits stands on the piece holding its origin, or on the face's plane (#32313).
pub(crate) fn split_face_piece_on(body: &ModelBody, name: &str, p: Vec3) -> Option<(usize, Vec3)> {
    if !p.is_finite() {
        return None;
    }
    let pieces = split_pieces_on(body, name);
    if pieces.is_empty() {
        return None;
    }
    piece_for_point(body, pieces, p).map(|(face, point, _)| (face, point))
}

/// The faces of `body` that are pieces of the face named `name` (the whole face's name), when
/// there are two or more of them; empty otherwise.
pub(crate) fn split_pieces_on(body: &ModelBody, name: &str) -> Vec<usize> {
    if body.body.is_mesh() || !whole_face_name(name) {
        return Vec::new();
    }
    let names = naming::names(body);
    let pieces: Vec<usize> = (0..names.faces.len()).filter(|&f| crate::history_names::matches(&names, f, name).is_some_and(exactly)).collect();
    if pieces.len() < 2 { Vec::new() } else { pieces }
}

/// Of `pieces` (faces of `b`), the one `p` lies on, `true`; else, when they are flat and on one
/// plane, the nearest with the point moved onto it, `false`. `None` when `p` lies on several or,
/// with curved or offset pieces, on none.
fn piece_for_point(b: &ModelBody, pieces: Vec<usize>, p: Vec3) -> Option<(usize, Vec3, bool)> {
    // Flat, all on one plane (the kernel decides): pieces at several levels stand for none of them.
    let planes: Option<Vec<_>> = pieces.iter().map(|&f| b.body.planar_face(f)).collect();
    let flat = planes
        .as_deref()
        .is_some_and(|planes| planes.iter().all(|plane| planes.first().is_some_and(|first| solidcraft_kernel::planar::same_plane(first, plane))));
    let mut on = pieces.iter().filter_map(|&f| on_face(b, f, p));
    match (on.next(), on.next()) {
        (Some((face, point)), None) => Some((face, point, true)),
        (Some(_), Some(_)) => None,
        (None, _) if flat => {
            let face = nearest_piece(b, &pieces, p)?;
            let point = b.body.closest_to_point(&[face], &[], p.into()).ok().flatten()?.to.into();
            Some((face, point, false))
        }
        (None, _) => None,
    }
}

/// Of `pieces` (faces of `b`), the one nearest `p` on the exact face as trimmed; a piece the solve
/// gives nothing for is passed over.
fn nearest_piece(b: &ModelBody, pieces: &[usize], p: Vec3) -> Option<usize> {
    pieces
        .iter()
        .filter_map(|&f| b.body.closest_to_point(&[f], &[], p.into()).ok().flatten().map(|c| (c.distance, f)))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, f)| f)
}

/// Whether `name` is a whole face's name that pieces can answer to: not a piece told apart by its
/// neighbours, nor a name saved before format 14, nor a sheet's face.
fn whole_face_name(name: &str) -> bool {
    !(name.is_empty() || legacy_name(name).is_some() || crate::sheet::split_sheet_face_name(name).is_some() || qualified(name))
}

/// The body and the faces of the pieces the face named `name` is split into, when it is the whole
/// face's name and all of them (two or more) are on one body.
fn split_face_pieces(st: &ModelState, name: &str) -> Option<(usize, Vec<usize>)> {
    if !whole_face_name(name) {
        return None;
    }
    let mut pieces: Vec<(usize, usize)> = Vec::new();
    for (bi, b) in st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let names = naming::names(b);
        pieces.extend((0..names.faces.len()).filter(|&f| crate::history_names::matches(&names, f, name).is_some_and(exactly)).map(|f| (bi, f)));
    }
    let (bi, _) = *pieces.first()?;
    if pieces.len() < 2 || pieces.iter().any(|(other, _)| *other != bi) {
        return None;
    }
    Some((bi, pieces.into_iter().map(|(_, f)| f).collect()))
}

/// `names`, the stored names of a face list (one per pick), with the names of the pieces of a split
/// face replaced by that face's own name when the list picks every one of its pieces: the list
/// then follows the face to whatever pieces an edit leaves (`whole_split_face_points`), where a
/// pattern whose count changes leaves some pieces gone and renames others (#29170). A face whose
/// pieces lie on several bodies, or that the list picks only some pieces of, keeps its piece names.
/// So does every face of a list that [`names_one_piece`].
pub(crate) fn name_whole_split_faces(st: &ModelState, names: &mut [String]) {
    if names_one_piece(st, names) {
        return;
    }
    let picked: std::collections::BTreeSet<&str> = names.iter().map(String::as_str).collect();
    let stems: std::collections::BTreeSet<String> =
        picked.iter().map(|n| split_face_own_name(n)).filter(|stem| !stem.is_empty() && !picked.contains(stem.as_str())).collect();
    let mut whole: Vec<(String, Vec<String>)> = Vec::new();
    for stem in stems {
        let Some((bi, pieces)) = split_face_pieces(st, &stem) else { continue };
        let Some(b) = st.bodies.get(bi) else { continue };
        let own = naming::face_names(b);
        let pieces: Vec<String> = pieces.iter().filter_map(|&f| own.get(f).cloned()).collect();
        if pieces.iter().all(|piece| picked.contains(piece.as_str())) {
            whole.push((stem, pieces));
        }
    }
    for name in names.iter_mut() {
        if let Some((stem, _)) = whole.iter().find(|(_, pieces)| pieces.contains(name)) {
            name.clone_from(stem);
        }
    }
}

/// Whether `names`, the names of a face list, hold a split face's own name for one of its pieces
/// and leave another piece out. A piece keeps that name when nothing round it tells it apart (the
/// face inside a ring groove of one round surface), and it then must not stand for every piece.
pub(crate) fn names_one_piece(st: &ModelState, names: &[String]) -> bool {
    names.iter().any(|name| {
        let Some((bi, pieces)) = split_face_pieces(st, name) else { return false };
        let Some(b) = st.bodies.get(bi) else { return false };
        let own = naming::face_names(b);
        let pieces: Vec<&String> = pieces.iter().filter_map(|&f| own.get(f)).collect();
        pieces.contains(&name) && pieces.iter().any(|piece| !names.contains(piece))
    })
}

/// The name of the face a piece name `n` is a piece of, with the pattern instances after it kept
/// (`F1:side@F9.1` for `F1:side#[F2:side@F3.4]@F9.1`, a piece on a copied body): `n` itself for
/// a face that is no piece.
fn split_face_own_name(n: &str) -> String {
    let (core, instances) = crate::history_names::instance_suffix(n);
    format!("{}{instances}", naming::strip_piece(core))
}

/// For a face list's stored name that is the own name of a face now split into pieces
/// ([`name_whole_split_faces`]): each piece, as `(body index, face index, point)`, with a point
/// clear of the piece's edges nearest the saved pick `p`. `None` for a piece name, a face that is
/// whole, or pieces on several bodies. The pieces are looked for on `body` first, the feature's
/// own, as they were when the list was named: a cut's tool that is kept has faces of the same name.
/// Then on every body, for a wall that an edit left on another part of a split body. Only the
/// search on every body counts where one face of `body` answers to the name alone (a piece can keep
/// the face's own name), and where only one of the list's `names` is this one: that pick was of one
/// face, and pieces an edit made since can be of other faces that ended on the same one.
pub(crate) fn whole_split_face_points(
    st: &ModelState,
    body: Option<&str>,
    names: &[String],
    name: &str,
    p: Vec3,
) -> Option<Vec<(usize, usize, Vec3)>> {
    if split_face_own_name(name) != name {
        return None;
    }
    let body = body.filter(|_| names.iter().filter(|n| *n == name).nth(1).is_some());
    let own = body.and_then(|n| st.bodies.iter().enumerate().find(|(_, b)| b.name == n)).and_then(|(i, b)| {
        let mut one = ModelState::default();
        one.bodies.push(b.clone());
        Some((i, split_face_pieces(&one, name)?.1))
    });
    let own = own.filter(|(i, _)| !face_resolved_on_body(st, *i, name, p));
    let (bi, pieces) = own.or_else(|| split_face_pieces(st, name))?;
    let b = st.bodies.get(bi)?;
    let names = naming::names(b);
    pieces
        .into_iter()
        .map(|face| {
            let point = b.body.closest_to_point(&[face], &[], p.into()).ok().flatten()?.to.into();
            let hit = FaceHit { body: bi, face, point, verified: names.verified(face), on_point: false };
            Some((bi, face, hit.pick_point(st, p)))
        })
        .collect()
}

/// The faces a round or chamfer is made of, for a pick saved under the round's own name `name`
/// (`F2:blend(F1:side|F1:top)`) that lies nearest to one that does not have that name: the pick was
/// made where the round was one face, so it stands for all of them (decision 215). How many faces
/// a round has is the kernel's choice (a varying radius on a closed rim can take a piece of a ball
/// at its start), and the face nothing around tells apart keeps the round's name, however small it
/// is. The faces must follow on one another: a round that a cut parted is not one any more. The
/// one nearest `p` comes first, each with its nearest point to `p`.
fn round_in_pieces(b: &ModelBody, name: &str, p: Vec3) -> Option<Vec<(usize, Vec3)>> {
    // The text is asked first: any other name is not read again for this.
    if !p.is_finite() || !name.contains("blend(") || !crate::persistent_name::is_blend(name) {
        return None;
    }
    let pieces = split_pieces_on(b, name);
    let mut reached: Vec<usize> = pieces.first().copied().into_iter().collect();
    let mut next = 0;
    while let Some(&face) = reached.get(next) {
        for beside in solidcraft_kernel::face_neighbours(&b.body, face) {
            if pieces.contains(&beside) && !reached.contains(&beside) {
                reached.push(beside);
            }
        }
        next += 1;
    }
    if pieces.is_empty() || reached.len() < pieces.len() {
        return None;
    }
    let mut near = Vec::with_capacity(pieces.len());
    for face in pieces {
        let closest = b.body.closest_to_point(&[face], &[], p.into()).ok().flatten()?;
        near.push((closest.distance, face, Vec3::from(closest.to)));
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let names = naming::names(b);
    let (_, nearest, _) = near.first()?;
    (crate::history_names::matches(&names, *nearest, name) != Some(Match::Exact))
        .then(|| near.into_iter().map(|(_, face, point)| (face, point)).collect())
}

/// [`round_in_pieces`] for a face list on `body` (else on the one body that has such a round): each
/// face as [`whole_split_face_points`] gives them.
pub(crate) fn whole_round_points(st: &ModelState, body: Option<&str>, name: &str, p: Vec3) -> Option<Vec<(usize, usize, Vec3)>> {
    let mut found = st
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| !b.body.is_mesh() && body.is_none_or(|owner| b.name == owner))
        .filter_map(|(i, b)| Some((i, b, round_in_pieces(b, name, p)?)));
    let (bi, b, faces) = found.next().filter(|_| found.next().is_none())?;
    let names = naming::names(b);
    let point = |(face, point): (usize, Vec3)| {
        let hit = FaceHit { body: bi, face, point, verified: names.verified(face), on_point: false };
        // A face too small to stand clear of its edges on is picked inside it.
        let picks = |q: &Vec3| crate::appearance::face_index_at(b, *q) == Some(face);
        let at = Some(hit.pick_point(st, p)).filter(picks).or_else(|| b.body.point_inside_face(face).ok().filter(picks))?;
        Some((bi, face, at))
    };
    faces.into_iter().map(point).collect()
}

/// The piece of a split face nearest `p`, `(body index, face index)`, for a point that lies on none
/// of them: an extrude's To face stands for its surface, which every piece lies on, and a pattern's
/// copy keeps the pick where the seed's cut has since taken the face away (#23612).
pub(crate) fn nearest_split_face_piece(st: &ModelState, name: &str, p: Vec3) -> Option<(usize, usize)> {
    let (bi, pieces) = split_face_pieces(st, name)?;
    nearest_piece(st.bodies.get(bi)?, &pieces, p).map(|f| (bi, f))
}

fn locate_face_on_body_with(st: &ModelState, body: Option<&str>, name: &str, p: Vec3, round: bool) -> Option<FaceHit> {
    if crate::sheet::split_sheet_face_name(name).is_some() || legacy_name(name).is_some() {
        return locate_face_with(st, name, p, round);
    }
    if let Some(i) = body.and_then(|n| st.bodies.iter().position(|b| b.name == n))
        && let Some(b) = st.bodies.get(i).filter(|b| !b.body.is_mesh())
    {
        match locate_in(std::iter::once((i, b)), name, Some(p)) {
            Ok(hit) => return settled_midsurface_face(st, name, p, hit),
            Err(Miss::Several) => return None,
            Err(Miss::Gone) => {}
        }
    }
    locate_face_with(st, name, p, round)
}

/// The one face of `names` that a neighbour-qualified piece name `name` still identifies after an
/// adjacent edit changed some of the faces around it: no face matches `name` exactly or as a full
/// piece, no other face of the same stem touches any face in `name`'s qualifier, and at least half
/// of the qualifier's faces still bound this one.
pub(crate) fn unique_resuffixed_on_body(names: &Names, name: &str) -> Option<usize> {
    if legacy_name(name).is_some() || !name.contains("#[") {
        return None;
    }
    let today = names.with_same_meshes(name);
    let name = today.as_deref().unwrap_or(name);
    let wanted = crate::persistent_name::holds_a_name(name).then(|| crate::persistent_name::FaceName::parse(name).ok()).flatten();
    let mut stems: Vec<usize> = Vec::new();
    for face in 0..names.faces.len() {
        match crate::history_names::matches_read(names, face, name, wanted.as_ref()) {
            Some(level) if exactly(level) => return None,
            Some(Match::Stem) => stems.push(face),
            _ => {}
        }
    }
    unique_resuffixed_from_stems(names, name, &stems)
}

fn unique_resuffixed_from_stems(names: &Names, name: &str, stems: &[usize]) -> Option<usize> {
    let is_split = stems.len() > 1;
    let mut found: Option<(usize, usize, usize)> = None;
    for &face in stems {
        let overlap = if is_split {
            crate::history_names::qualifier_status(names, face, name, "")
                .filter(|s| !s.missing.iter().any(|m| crate::history_names::is_piece_role(m)))
                .map(|s| (s.matched, s.matched + s.missing.len()))
        } else {
            crate::history_names::piece_overlap(names, face, name)
        };
        let Some((matched, total)) = overlap else { continue };
        if matched > 0 {
            if found.is_some() {
                return None;
            }
            found = Some((face, matched, total));
        }
    }
    let (face, matched, total) = found?;
    (matched.saturating_mul(2) >= total).then_some(face)
}

/// The one face among `candidates` (each matching `name` by stem only, when no face matched
/// exactly or with its full qualifier) that a neighbour-qualified piece name still identifies
/// after an adjacent cut changed some of its neighbouring faces:
/// - when at most one face per body retains any neighbour from the stored qualifier, and at least
///   half of the qualifier's neighbours still bound it, that face is taken (even if it moved; when
///   copies on distinct bodies tie, the saved pick `pick` decides);
/// - otherwise, with a saved pick `pick`, the unique candidate whose exact surface contains `pick`
///   is taken — among those that still share a neighbour from the stored qualifier, or (when none
///   do, e.g. its sole qualifying neighbour was replaced) among faces that are still qualified
///   pieces or pieces of a still-split face, never a face that became whole again with zero
///   surviving neighbours (#11731).
fn resuffixed_face<'a>(
    candidates: &[(usize, &'a ModelBody, usize)],
    name: &str,
    pick: Option<Vec3>,
    found: impl Fn((usize, &'a ModelBody, usize)) -> Option<FaceHit>,
) -> Option<FaceHit> {
    let hits = resuffixed_faces(candidates, name, pick, found);
    if let [one] = *hits.as_slice() { Some(one) } else { None }
}

/// The faces [`resuffixed_face`] takes its one from: several where `pick` lies on several.
fn resuffixed_faces<'a>(
    candidates: &[(usize, &'a ModelBody, usize)],
    name: &str,
    pick: Option<Vec3>,
    found: impl Fn((usize, &'a ModelBody, usize)) -> Option<FaceHit>,
) -> Vec<FaceHit> {
    if candidates.is_empty() || !name.contains("#[") {
        return Vec::new();
    }
    let mut body_counts: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for &(bi, ..) in candidates {
        *body_counts.entry(bi).or_default() += 1;
    }
    let mut scored: Vec<(usize, &ModelBody, usize, usize, usize)> = Vec::with_capacity(candidates.len());
    for &(bi, b, face) in candidates {
        let names = naming::names(b);
        let is_split = body_counts.get(&bi).copied().unwrap_or(0) > 1;
        let overlap = if is_split {
            crate::history_names::qualifier_status(&names, face, name, "")
                .filter(|s| !s.missing.iter().any(|m| crate::history_names::is_piece_role(m)))
                .map(|s| (s.matched, s.matched + s.missing.len()))
        } else {
            crate::history_names::piece_overlap(&names, face, name)
        };
        let Some((matched, total)) = overlap else { continue };
        scored.push((bi, b, face, matched, total));
    }
    if scored.is_empty() {
        return Vec::new();
    }
    let overlap: Vec<(usize, &ModelBody, usize, usize, usize)> = scored.iter().copied().filter(|&(_, _, _, m, _)| m > 0).collect();
    // If multiple faces on the same body still claim neighbours from the stored qualifier, the
    // piece was split (or became ambiguous): never pick one side silently.
    let mut seen_bodies = std::collections::BTreeSet::new();
    if overlap.iter().any(|&(bi, ..)| !seen_bodies.insert(bi)) {
        return Vec::new();
    }
    let majority: Vec<_> = overlap.iter().copied().filter(|&(_, _, _, m, total)| m.saturating_mul(2) >= total).collect();
    if majority.len() == overlap.len() && !majority.is_empty() {
        if let &[(bi, b, face, ..)] = majority.as_slice() {
            return found((bi, b, face)).into_iter().collect();
        }
        let Some(p) = pick.filter(|p| p.is_finite()) else { return Vec::new() };
        let on = majority.into_iter().filter(|(_, b, ..)| !b.body.is_mesh()).filter_map(|(bi, b, face, ..)| {
            let (_, point) = on_face(b, face, p)?;
            Some(FaceHit { body: bi, face, point, verified: naming::names(b).verified(face), on_point: true })
        });
        return on.collect();
    }
    let Some(p) = pick.filter(|p| p.is_finite()) else { return Vec::new() };
    let eligible: Vec<_> = if !overlap.is_empty() {
        overlap
    } else {
        scored
            .into_iter()
            .filter(|&(bi, b, face, ..)| {
                body_counts.get(&bi).copied().unwrap_or(0) > 1 || naming::names(b).faces.get(face).is_some_and(|n| qualified(n))
            })
            .collect()
    };
    let on = eligible.into_iter().filter(|(_, b, ..)| !b.body.is_mesh()).filter_map(|(bi, b, face, matched, _)| {
        let (_, point) = on_face(b, face, p)?;
        let verified = matched > 0 && naming::names(b).verified(face);
        Some(FaceHit { body: bi, face, point, verified, on_point: true })
    });
    on.collect()
}

thread_local! {
    /// Whether the feature being evaluated stores its face names the plain way ([`crate::Feature::plain_face_names`]):
    /// set around a feature's evaluation by [`plain_face_names`].
    static PLAIN_FACE_NAMES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Remember `plain` for every face name resolved while the returned guard lives: a feature whose
/// stored names were saved before a copy could split the face they name still means, by such a
/// name, the one piece its saved point lies on.
pub(crate) fn plain_face_names(plain: bool) -> PlainFaceNames {
    PlainFaceNames(PLAIN_FACE_NAMES.with(|c| c.replace(plain)))
}

/// Restores what [`plain_face_names`] replaced when it is dropped.
pub(crate) struct PlainFaceNames(bool);

impl Drop for PlainFaceNames {
    fn drop(&mut self) {
        PLAIN_FACE_NAMES.with(|c| c.set(self.0));
    }
}

/// Whether `p` lies on a face of `b` other than `face` that answers to `name` as well, where `name`
/// holds a rim of a converted sheet as builds up to 0.51.2 named it.
fn on_another_old_rim(b: &ModelBody, name: &str, wanted: Option<&crate::persistent_name::FaceName>, face: usize, p: Vec3) -> bool {
    let names = naming::names(b);
    p.is_finite()
        && crate::history_names::holds_old_rim(&names, name)
        && (0..names.faces.len()).any(|other| {
            other != face
                && crate::history_names::matches_read(&names, other, name, wanted).is_some_and(exactly)
                && b.body.point_lies_on_face(other, p, saved_point_tolerance(b)).ok().flatten().is_some()
        })
}

/// [`locate_face`] among `bodies` (with their indices): the one face the name finds there.
fn locate_in<'a>(bodies: impl Iterator<Item = (usize, &'a ModelBody)> + Clone, name: &str, pick: Option<Vec3>) -> Result<FaceHit, Miss> {
    let today = face_named_as_both_caps(bodies.clone().map(|(_, b)| b), name, pick);
    let name = today.as_deref().unwrap_or(name);
    let today = name.contains(":mesh:").then(|| bodies.clone().find_map(|(_, b)| naming::names(b).with_same_meshes(name))).flatten();
    let name = today.as_deref().unwrap_or(name);
    if legacy_name(name).is_some() {
        return Err(Miss::Gone);
    }
    let p = pick.unwrap_or(Vec3::ZERO);
    let mut best: Option<(Match, Vec<(usize, &ModelBody, usize)>)> = None;
    let mut stem: Vec<(usize, &ModelBody, usize)> = Vec::new();
    let wanted = crate::persistent_name::FaceName::parse(name).ok();
    let maker = crate::persistent_name::made_by(name);
    for (bi, b) in bodies.clone() {
        let names = naming::names(b);
        if maker.is_some_and(|maker| !names.answers_to(maker)) {
            continue;
        }
        for face in 0..names.faces.len() {
            match crate::history_names::matches_read(&names, face, name, wanted.as_ref()) {
                Some(level) if exactly(level) => keep_best(&mut best, level, (bi, b, face)),
                Some(Match::Stem) if best.is_none() => stem.push((bi, b, face)),
                _ => {}
            }
        }
    }
    let found = |(body, b, face): (usize, &ModelBody, usize)| {
        let (distance, point) = nearest_on_body_face(b, face, p)?;
        // A number says only which place the face has in the kernel's order, however it is named.
        let verified = naming::names(b).verified(face) && !naming::is_own_number(b, name);
        Some(FaceHit { body, face, point, verified, on_point: distance <= (b.body.size() * 1e-3).max(1e-3) })
    };
    // The face with the name, or the one the point says a sheet's number meant (see [`numbered_sheet`]).
    let meant = |(body, b, face): (usize, &ModelBody, usize)| match pick.and_then(|p| numbered_sheet(b, &naming::names(b), name, p)) {
        Some(NumberedSheet::On(face, point)) => Ok(FaceHit { body, face, point, verified: naming::names(b).verified(face), on_point: true }),
        Some(NumberedSheet::Unsure) => Err(Miss::Several),
        Some(NumberedSheet::OffTheBody) | None => found((body, b, face)).ok_or(Miss::Gone),
    };
    let Some((level, faces)) = best else {
        // A blend that was one face and is several now, or the other way round.
        let of_blend = |miss: Miss| {
            let mut on: Vec<FaceHit> = Vec::new();
            for (p, (body, b)) in pick.into_iter().flat_map(|p| bodies.clone().map(move |at| (p, at))) {
                if let Some((face, point)) = blend_strip_at(b, &naming::names(b), name, p) {
                    on.push(FaceHit { body, face, point, verified: false, on_point: true });
                }
            }
            match on.len() {
                0 => Err(miss),
                1 => on.pop().ok_or(miss),
                _ => Err(Miss::Several),
            }
        };
        return resuffixed_face(&stem, name, pick, found)
            .map_or_else(|| recover_numbered_sphere_face(bodies.clone(), name, pick), Ok)
            .or_else(|miss| {
                pick.zip(wanted.as_ref())
                    .and_then(|(p, wanted)| reconverted_face(bodies.clone(), wanted, p, None, &[saved_point_tolerance, loose_point_tolerance]))
                    .ok_or(miss)
            })
            .or_else(of_blend);
    };
    if let [one] = faces.as_slice() {
        // A round of several faces, saved as one: the one the saved point is nearest to, not the
        // one that kept the round's name.
        let (body, b, face) = *one;
        if let Some((face, _)) = pick.and_then(|p| round_in_pieces(b, name, p)?.into_iter().next()) {
            return found((body, b, face)).ok_or(Miss::Gone);
        }
        let hit = meant(*one)?;
        // A piece of a converted sheet's rim that has the name now, while the saved point lies on
        // another that answers to it: an edit can hand one's name to the other (#42684).
        if !hit.on_point && pick.is_some_and(|p| on_another_old_rim(b, name, wanted.as_ref(), face, p)) {
            return Err(Miss::Several);
        }
        return Ok(hit);
    }
    // The very face on several bodies (a body and its copies, whose faces keep their names): the
    // one the reference's point lies on. Pieces of one face on one body are never told apart by
    // a point: the pieces of one stem can be pieces of several faces (a copy of the source ends
    // on the same stop face), and a pick an edit moved onto another copy's piece would silently
    // choose that piece. Such a stored name asks for a reselection.
    let mut bodies: Vec<usize> = faces.iter().map(|(bi, _, _)| *bi).collect();
    bodies.dedup();
    if level == Match::Piece
        && let [only] = bodies.as_slice()
        && let Some((_, b, _)) = faces.first()
        && let Some(p) = pick
    {
        // Pieces of one face on one body: the piece a design saved before #18481 told apart by
        // neighbours whose qualifier it lost since (#20027).
        let names = naming::names(b);
        let pieces: Vec<usize> = faces.iter().map(|(_, _, f)| *f).collect();
        if let Some((face, point)) = unqualified_piece(b, &names, &pieces, name, p) {
            return Ok(FaceHit { body: *only, face, point, verified: names.verified(face), on_point: true });
        }
        // A numbered piece whose qualifier lost bounds while its number still ranks the tied
        // pieces of its stem is the piece of that number, which is what the stored name saved.
        // The saved point is not consulted here: an edit can move another piece to where this
        // one was picked (a respaced pattern puts another wall at the old place).
        let ranked: Vec<usize> = pieces.iter().copied().filter(|&face| crate::history_names::rank_kept(&names, face, name)).collect();
        if let [face] = ranked.as_slice() {
            let (distance, point) = nearest_on_body_face(b, *face, p).ok_or(Miss::Gone)?;
            return Ok(FaceHit {
                body: *only,
                face: *face,
                point,
                verified: names.verified(*face),
                on_point: distance <= (b.body.size() * 1e-3).max(1e-3),
            });
        }
        // A name stored when the face was one face now matches a piece of every copy that ended
        // on the same stop face: the pieces of one stem can be pieces of several faces, so a name
        // saved after this asks for a reselection — no stored point can say which face it meant.
        // A name saved before any copy split the face (the plain way) still means the one piece
        // its saved point lies on, the face the build that saved it picked there.
        if PLAIN_FACE_NAMES.with(|c| c.get()) && p.is_finite() {
            let tolerance = saved_point_tolerance(b);
            let mut on = None;
            for face in pieces {
                if let Some(point) = b.body.point_lies_on_face(face, p, tolerance).map_err(|_| Miss::Several)? {
                    if on.is_some() {
                        return Err(Miss::Several);
                    }
                    on = Some((face, point));
                }
            }
            if let Some((face, point)) = on {
                return Ok(FaceHit { body: *only, face, point, verified: names.verified(face), on_point: true });
            }
        }
        return Err(Miss::Several);
    }
    if level != Match::Exact || bodies.len() < faces.len() || pick.is_none() {
        return Err(Miss::Several);
    }
    let mut on = faces.into_iter().filter_map(|face| meant(face).ok()).filter(|hit| hit.on_point);
    match (on.next(), on.next()) {
        (Some(hit), None) => Ok(hit),
        _ => Err(Miss::Several),
    }
}

/// Whether face `index` of a body is exactly the face a stored name names (see [`exactly`]). A
/// name saved before format 14 names no face.
pub fn face_has_name(b: &ModelBody, index: usize, name: &str) -> bool {
    face_answers_to(b, index, name, crate::history_names::matches_read)
}

/// Whether a colour saved on the face named `name` is face `index`'s: as [`face_has_name`], but a
/// numbered piece is that piece alone (see [`crate::history_names::matches_look`]), and a piece a
/// split line along a seam parts from it is not it (see [`crate::history_names::parted_from`]).
pub fn face_has_look(b: &ModelBody, index: usize, name: &str) -> bool {
    if !face_answers_to(b, index, name, crate::history_names::matches_look) {
        return false;
    }
    let names = naming::names(b);
    let parted = crate::history_names::parted_from(&names, name, 0..names.faces.len());
    !crate::history_names::is_parted(&names, index, &parted)
}

/// For each of `names`, the faces of `b` a colour saved under it is on by name: every face
/// [`face_has_look`] is true for, found as the colours are when they are drawn.
pub fn faces_with_looks<'a>(b: &ModelBody, names: impl IntoIterator<Item = &'a str>) -> Vec<Vec<usize>> {
    let current = naming::names(b);
    let lookup = FaceNameLookup::new(&current);
    names.into_iter().map(|name| lookup.look_faces(name, b.body.face_count())).collect()
}

/// How a saved name is compared with a face: [`crate::history_names::matches_read`] for a pick,
/// [`crate::history_names::matches_look`] for a colour.
type Compare = fn(&Names, usize, &str, Option<&crate::persistent_name::FaceName>) -> Option<Match>;

fn face_answers_to(b: &ModelBody, index: usize, name: &str, compare: Compare) -> bool {
    if legacy_name(name).is_some() {
        return false;
    }
    let names = naming::names(b);
    let wanted = crate::persistent_name::FaceName::parse(name).ok();
    match compare(&names, index, name, wanted.as_ref()) {
        Some(level) if exactly(level) => true,
        Some(Match::Stem) => unique_resuffixed_on_body(&names, name) == Some(index),
        _ => false,
    }
}

/// Whether some face of a body matches the stored name directly (without neighbour-overlap
/// fallback).
pub(crate) fn body_has_exact_face_named(b: &ModelBody, name: &str) -> bool {
    let names = naming::names(b);
    (0..names.faces.len()).any(|i| crate::history_names::matches(&names, i, name).is_some_and(exactly))
}

/// Whether several solid bodies have a face the stored name matches directly, as the halves of a
/// split do: only the saved point or the saved body tells those faces apart.
pub(crate) fn several_bodies_have_face(st: &ModelState, name: &str) -> bool {
    legacy_name(name).is_none() && st.bodies.iter().filter(|b| !b.body.is_mesh() && body_has_exact_face_named(b, name)).nth(1).is_some()
}

/// The body and the face of it called `name`, read from the names and the exact faces, never from the
/// drawn triangles that [`locate_face`] measures to: on the body `on` alone where one is given. The one
/// body with such a face has it wherever `p` is now. Of several ([`several_bodies_have_face`]) it is the
/// one that `p` lies on, within [`pick_reach`], and is nearest to. Where none has it, it is the face that
/// the name still identifies by the faces around it ([`resuffixed_face`]). `None` when there is none, `p`
/// is on none of several, or a body that has the name can't say which face of it is meant.
pub(crate) fn named_face_at<'a>(st: &'a ModelState, on: Option<&str>, name: &str, p: Vec3) -> Option<(&'a ModelBody, usize)> {
    if legacy_name(name).is_some() {
        return None;
    }
    let with: Vec<&ModelBody> =
        st.bodies.iter().filter(|b| !b.body.is_mesh() && on.is_none_or(|on| b.name == on) && body_has_exact_face_named(b, name)).collect();
    if with.is_empty() {
        return resuffixed_named_face(st, on, name, p);
    }
    if let [only] = *with.as_slice() {
        return named_face_on(only, name, p).map(|face| (only, face));
    }
    let mut nearest: Option<(&ModelBody, usize, f64)> = None;
    for b in with {
        let face = named_face_on(b, name, p)?;
        let distance = face_distance(b, face, p)?;
        if distance <= pick_reach(b) && nearest.is_none_or(|(.., least)| distance < least) {
            nearest = Some((b, face, distance));
        }
    }
    nearest.map(|(b, face, _)| (b, face))
}

/// How far `p` is from the face `face` of `b`, trimmed as it is: a point beside it in the plane or on
/// the cylinder it lies in is not on it.
pub(crate) fn face_distance(b: &ModelBody, face: usize, p: Vec3) -> Option<f64> {
    use solidcraft_kernel::{Members, point_closest};
    Some(point_closest(p, &b.body, Members::Faces(&[face])).ok()??.distance)
}

/// [`named_face_at`] for a name that no face has now: the face [`locate_in`] finds by the faces left
/// around it, taken without a point of it, which would come from the drawn triangles. Where `p` lies
/// on such a face of several bodies (a part placed twice, nearly touching), it is the one `p` is
/// nearest to.
fn resuffixed_named_face<'a>(st: &'a ModelState, on: Option<&str>, name: &str, p: Vec3) -> Option<(&'a ModelBody, usize)> {
    let bodies = st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh() && on.is_none_or(|on| b.name == on));
    if !name.contains("#[") || face_named_as_both_caps(bodies.clone().map(|(_, b)| b), name, Some(p)).is_some() {
        return None;
    }
    let wanted = crate::persistent_name::FaceName::parse(name).ok();
    let mut stem: Vec<(usize, &ModelBody, usize)> = Vec::new();
    for (bi, b) in bodies {
        let names = naming::names(b);
        let level = |face: usize| crate::history_names::matches_read(&names, face, name, wanted.as_ref());
        stem.extend((0..names.faces.len()).filter(|&face| level(face) == Some(Match::Stem)).map(|face| (bi, b, face)));
    }
    let taken = |(body, _, face): (usize, &ModelBody, usize)| Some(FaceHit { body, face, point: p, verified: false, on_point: false });
    let hits = resuffixed_faces(&stem, name, Some(p), taken);
    if let [one] = *hits.as_slice() {
        return Some((st.bodies.get(one.body)?, one.face));
    }
    // Two pieces on one body are not told apart by the point.
    let mut seen = std::collections::BTreeSet::new();
    if hits.iter().any(|hit| !seen.insert(hit.body)) {
        return None;
    }
    let measured = hits.iter().filter_map(|hit| {
        let b = st.bodies.get(hit.body)?;
        Some((b, hit.face, face_distance(b, hit.face, p)?))
    });
    measured.min_by(|a, b| a.2.total_cmp(&b.2)).map(|(b, face, _)| (b, face))
}

/// The face of `b` called `name`, its pieces told apart as [`locate_face`] tells them. `None` when
/// several answer to the name alike.
fn named_face_on(b: &ModelBody, name: &str, p: Vec3) -> Option<usize> {
    let names = naming::names(b);
    let wanted = crate::persistent_name::FaceName::parse(name).ok();
    let mut best: Option<(Match, Vec<usize>)> = None;
    for face in 0..names.faces.len() {
        if let Some(level) = crate::history_names::matches_read(&names, face, name, wanted.as_ref()).filter(|level| exactly(*level)) {
            keep_best(&mut best, level, face);
        }
    }
    let (level, faces) = best?;
    if let [one] = *faces.as_slice() {
        return Some(one);
    }
    if level != Match::Piece {
        return None;
    }
    if let Some((face, _)) = unqualified_piece(b, &names, &faces, name, p) {
        return Some(face);
    }
    let mut ranked = faces.into_iter().filter(|&face| crate::history_names::rank_kept(&names, face, name));
    ranked.next().filter(|_| ranked.next().is_none())
}

/// Whether some face of a body is exactly the face a stored name names (see [`face_has_name`]).
pub(crate) fn body_has_face_named(b: &ModelBody, name: &str) -> bool {
    if legacy_name(name).is_some() {
        return false;
    }
    body_has_exact_face_named(b, name) || unique_resuffixed_on_body(&naming::names(b), name).is_some()
}

/// Whether a stored face name `name` targets only the specific split/fold piece(s) in `named`
/// (not every piece sharing the face stem):
/// - `name` itself carries a split/fold piece role (`names_split_piece`),
/// - `name` carries a numbered piece suffix (`#k`, e.g. `F2:side:c1#2`) that matched specific
///   piece(s) in `named` (so painting one piece of a split face does not flood across shared edges
///   onto unassigned sibling pieces, #34786), or
/// - `name` is a legacy synonym or `former` name of a face whose current name carries a split/fold
///   piece role.
pub fn is_split_piece_match(b: &ModelBody, name: &str, named: &[usize]) -> bool {
    if crate::history_names::names_split_piece(name) {
        return true;
    }
    if named.is_empty() {
        return false;
    }
    let (core, _) = crate::history_names::instance_suffix(name);
    if crate::piece_names::piece_parts(core).is_none() {
        return false;
    }
    if crate::piece_names::has_tie_number(core) {
        return true;
    }
    let names = naming::names(b);
    is_split_piece_match_in(&names, name, named)
}

fn is_split_piece_match_in(names: &Names, name: &str, named: &[usize]) -> bool {
    if crate::history_names::names_split_piece(name) {
        return true;
    }
    if named.is_empty() {
        return false;
    }
    let (core, _) = crate::history_names::instance_suffix(name);
    if crate::piece_names::piece_parts(core).is_none() {
        return false;
    }
    if crate::piece_names::has_tie_number(core) {
        return true;
    }
    named.iter().all(|&i| {
        names.faces.get(i).is_some_and(|live| crate::history_names::names_split_piece(live))
            && names.info.get(i).is_some_and(|info| info.synonyms.iter().any(|s| s == name) || info.former.as_deref() == Some(name))
    })
}

trait StemKey {
    fn as_pair(&self) -> (&str, &str);
}

impl PartialEq for dyn StemKey + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.as_pair() == other.as_pair()
    }
}

impl Eq for dyn StemKey + '_ {}

impl Hash for dyn StemKey + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_pair().hash(state);
    }
}

struct OwnedStemKey<'a>(Cow<'a, str>, Cow<'a, str>);

impl StemKey for OwnedStemKey<'_> {
    fn as_pair(&self) -> (&str, &str) {
        (&self.0, &self.1)
    }
}

impl StemKey for (&str, &str) {
    fn as_pair(&self) -> (&str, &str) {
        *self
    }
}

impl PartialEq for OwnedStemKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.as_pair() == other.as_pair()
    }
}

impl Eq for OwnedStemKey<'_> {}

impl Hash for OwnedStemKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_pair().hash(state);
    }
}

impl<'a, 'b> Borrow<dyn StemKey + 'b> for OwnedStemKey<'a>
where
    'a: 'b,
{
    fn borrow(&self) -> &(dyn StemKey + 'b) {
        self
    }
}

fn push_unique(bucket: &mut Vec<usize>, face: usize) {
    if bucket.last() != Some(&face) {
        bucket.push(face);
    }
}

fn extend_opt(out: &mut Vec<usize>, slice: Option<&[usize]>) {
    if let Some(s) = slice {
        out.extend_from_slice(s);
    }
}

/// Per-body face name index built in one `O(F)` pass over `Names` to answer
/// [`face_has_name`], [`is_split_piece_match`], and [`faces_with_stem`] without rescanning
/// every face per appearance override.
pub(crate) struct FaceNameLookup<'a> {
    names: &'a Names,
    /// Faces indexed by raw name, canonical parsed name (for nested blend/inner forms),
    /// `former` name, and `synonyms`, in ascending face order.
    by_exact: HashMap<Cow<'a, str>, Vec<usize>>,
    /// Faces indexed by `(strip_piece(current_core), instance_suffix)` of `written_now(face)`,
    /// in ascending face order.
    by_core_stem: HashMap<OwnedStemKey<'a>, Vec<usize>>,
    /// Faces indexed by `(blend_stem(current_core), instance_suffix)` when the blend's first
    /// side is unqualified, in ascending face order.
    by_blend_stem: HashMap<OwnedStemKey<'a>, Vec<usize>>,
    /// Faces indexed by `(inner_stem(strip_piece(current_core)), instance_suffix)`: a shell's inner
    /// walls over a piece of a face, and their pieces, by the wall over the whole face.
    by_inner_stem: HashMap<OwnedStemKey<'a>, Vec<usize>>,
    /// Faces indexed by raw `strip_piece` of face name, synonyms, and aliases, in ascending
    /// face order (answers [`faces_with_stem`] in `O(1)`).
    by_raw_stem: HashMap<&'a str, Vec<usize>>,
    /// See [`crate::history_names::may_part`].
    may_part: bool,
}

impl<'a> FaceNameLookup<'a> {
    pub(crate) fn new(names: &'a Names) -> Self {
        let count = names.faces.len();
        let mut by_exact: HashMap<Cow<'a, str>, Vec<usize>> = HashMap::with_capacity(count);
        let mut by_core_stem: HashMap<OwnedStemKey<'a>, Vec<usize>> = HashMap::with_capacity(count);
        let mut by_blend_stem: HashMap<OwnedStemKey<'a>, Vec<usize>> = HashMap::new();
        let mut by_inner_stem: HashMap<OwnedStemKey<'a>, Vec<usize>> = HashMap::new();
        let mut by_raw_stem: HashMap<&'a str, Vec<usize>> = HashMap::with_capacity(count);

        for (i, face) in names.faces.iter().enumerate() {
            let face_str = face.as_str();
            push_unique(by_exact.entry(Cow::Borrowed(face_str)).or_default(), i);
            push_unique(by_raw_stem.entry(strip_piece(face_str)).or_default(), i);

            let today: Cow<'a, str> = if crate::persistent_name::holds_a_name(face_str) {
                match crate::persistent_name::FaceName::parse(face_str) {
                    Ok(parsed) => {
                        let canonical = parsed.to_string();
                        if canonical != face_str {
                            push_unique(by_exact.entry(Cow::Owned(canonical.clone())).or_default(), i);
                        }
                        if crate::persistent_name::in_old_form(face_str) { Cow::Owned(canonical) } else { Cow::Borrowed(face_str) }
                    }
                    Err(_) => Cow::Borrowed(face_str),
                }
            } else {
                Cow::Borrowed(face_str)
            };

            match today {
                Cow::Borrowed(current) => {
                    let (current_core, here) = crate::history_names::instance_suffix(current);
                    let current_root = strip_piece(current_core);
                    push_unique(by_core_stem.entry(OwnedStemKey(Cow::Borrowed(current_root), Cow::Borrowed(here))).or_default(), i);
                    if (current_core.contains(":blend(") || current_core.contains(":blend:"))
                        && naming::blend_sides(current_core).is_some_and(|(a, _)| strip_piece(a) == a)
                        && let Some(bs) = naming::blend_stem(current_core)
                    {
                        push_unique(by_blend_stem.entry(OwnedStemKey(Cow::Owned(bs), Cow::Borrowed(here))).or_default(), i);
                    }
                    if let Some(is) = naming::inner_stem(current_root) {
                        push_unique(by_inner_stem.entry(OwnedStemKey(Cow::Owned(is), Cow::Borrowed(here))).or_default(), i);
                    }
                }
                Cow::Owned(current) => {
                    let (current_core, here) = crate::history_names::instance_suffix(&current);
                    let current_root = strip_piece(current_core);
                    push_unique(by_core_stem.entry(OwnedStemKey(Cow::Owned(current_root.to_string()), Cow::Owned(here.to_string()))).or_default(), i);
                    if (current_core.contains(":blend(") || current_core.contains(":blend:"))
                        && naming::blend_sides(current_core).is_some_and(|(a, _)| strip_piece(a) == a)
                        && let Some(bs) = naming::blend_stem(current_core)
                    {
                        push_unique(by_blend_stem.entry(OwnedStemKey(Cow::Owned(bs), Cow::Owned(here.to_string()))).or_default(), i);
                    }
                    if let Some(is) = naming::inner_stem(current_root) {
                        push_unique(by_inner_stem.entry(OwnedStemKey(Cow::Owned(is), Cow::Owned(here.to_string()))).or_default(), i);
                    }
                }
            }

            if let Some(info) = names.info.get(i) {
                if let Some(former) = info.former.as_deref() {
                    push_unique(by_exact.entry(Cow::Borrowed(former)).or_default(), i);
                }
                for synonym in &info.synonyms {
                    push_unique(by_exact.entry(Cow::Borrowed(synonym.as_str())).or_default(), i);
                    push_unique(by_raw_stem.entry(strip_piece(synonym)).or_default(), i);
                }
                for alias in &info.aliases {
                    push_unique(by_raw_stem.entry(strip_piece(alias)).or_default(), i);
                }
            }
        }

        Self { names, by_exact, by_core_stem, by_blend_stem, by_inner_stem, by_raw_stem, may_part: crate::history_names::may_part(names) }
    }

    fn get_stem<'q>(&'q self, root: &'q str, at: &'q str) -> Option<&'q [usize]> {
        let key = (root, at);
        self.by_core_stem.get(&key as &(dyn StemKey + 'q)).map(Vec::as_slice)
    }

    fn get_blend_stem<'q>(&'q self, name_core: &'q str, at: &'q str) -> Option<&'q [usize]> {
        let key = (name_core, at);
        self.by_blend_stem.get(&key as &(dyn StemKey + 'q)).map(Vec::as_slice)
    }

    fn get_inner_stem<'q>(&'q self, name_core: &'q str, at: &'q str) -> Option<&'q [usize]> {
        let key = (name_core, at);
        self.by_inner_stem.get(&key as &(dyn StemKey + 'q)).map(Vec::as_slice)
    }

    /// Every face index in `0..max_faces` for which [`face_has_name`] returns `true`, in
    /// ascending order.
    pub(crate) fn matching_faces(&self, raw_name: &str, max_faces: usize) -> Vec<usize> {
        self.faces_by(raw_name, max_faces, crate::history_names::matches_read)
    }

    /// Every face index in `0..max_faces` for which [`face_has_look`] returns `true`, in
    /// ascending order.
    pub(crate) fn look_faces(&self, raw_name: &str, max_faces: usize) -> Vec<usize> {
        let mut faces = self.faces_by(raw_name, max_faces, crate::history_names::matches_look);
        if faces.is_empty() || !self.may_part {
            return faces;
        }
        // Every piece of the face, also the named one when the name no longer matches it (the
        // faces around it changed since): it says which pieces the colour is not theirs.
        let pieces = self.faces_with_stem_slice(raw_name).iter().chain(&faces).copied();
        let parted = crate::history_names::parted_from(self.names, raw_name, pieces);
        faces.retain(|&face| !crate::history_names::is_parted(self.names, face, &parted));
        faces
    }

    fn faces_by(&self, raw_name: &str, max_faces: usize, compare: Compare) -> Vec<usize> {
        if legacy_name(raw_name).is_some() {
            return Vec::new();
        }
        let today = self.names.with_same_meshes(raw_name);
        let raw_name = today.as_deref().unwrap_or(raw_name);
        let wanted = crate::persistent_name::holds_a_name(raw_name).then(|| crate::persistent_name::FaceName::parse(raw_name).ok()).flatten();
        let canonical = wanted.as_ref().filter(|_| crate::persistent_name::in_old_form(raw_name)).map(|w| w.to_string());
        let name = canonical.as_deref().unwrap_or(raw_name);
        let (name_core, at) = crate::history_names::instance_suffix(name);
        let root = strip_piece(name_core);

        let mut candidates: Vec<usize> = Vec::new();
        extend_opt(&mut candidates, self.by_exact.get(raw_name).map(Vec::as_slice));
        if name != raw_name {
            extend_opt(&mut candidates, self.by_exact.get(name).map(Vec::as_slice));
        } else if let Some(w) = wanted.as_ref() {
            let parsed_str = w.to_string();
            if parsed_str != raw_name {
                extend_opt(&mut candidates, self.by_exact.get(parsed_str.as_str()).map(Vec::as_slice));
            }
        }
        extend_opt(&mut candidates, self.get_stem(root, at));
        if !self.by_blend_stem.is_empty() {
            extend_opt(&mut candidates, self.get_blend_stem(name_core, at));
        }
        if (name_core.contains(":blend(") || name_core.contains(":blend:"))
            && let Some(bs) = naming::blend_stem(name_core)
        {
            let bs_root = strip_piece(&bs);
            if bs_root != root {
                extend_opt(&mut candidates, self.get_stem(bs_root, at));
            }
        }
        // A shell's inner wall: over a piece of the face named whole, and over the whole face
        // named by a piece.
        if !self.by_inner_stem.is_empty() {
            extend_opt(&mut candidates, self.get_inner_stem(name_core, at));
        }
        if let Some(is) = naming::inner_stem(name_core) {
            extend_opt(&mut candidates, self.get_stem(&is, at));
        }
        if candidates.len() > 1 {
            candidates.sort_unstable();
            candidates.dedup();
        }
        if candidates.is_empty() {
            return Vec::new();
        }

        let mut exact = Vec::new();
        let mut stems = Vec::new();
        for face in candidates {
            match compare(self.names, face, raw_name, wanted.as_ref()) {
                Some(level) if exactly(level) => exact.push(face),
                Some(Match::Stem) => stems.push(face),
                _ => {}
            }
        }
        if !exact.is_empty() {
            exact.retain(|&i| i < max_faces);
            return exact;
        }
        if !stems.is_empty()
            && raw_name.contains("#[")
            && let Some(face) = unique_resuffixed_from_stems(self.names, raw_name, &stems)
            && face < max_faces
        {
            return vec![face];
        }
        Vec::new()
    }

    pub(crate) fn is_split_piece_match(&self, name: &str, named: &[usize]) -> bool {
        is_split_piece_match_in(self.names, name, named)
    }

    pub(crate) fn faces_with_stem_slice(&self, name: &str) -> &[usize] {
        if legacy_name(name).is_some() {
            return &[];
        }
        let today = self.names.with_same_meshes(name);
        let name = today.as_deref().unwrap_or(name);
        self.by_raw_stem.get(strip_piece(name)).map_or(&[], Vec::as_slice)
    }
}

/// The faces of a body that are the stored name's face or pieces of it (by stem). A name saved
/// before format 14 has none.
pub fn faces_with_stem(b: &ModelBody, name: &str) -> Vec<usize> {
    if legacy_name(name).is_some() {
        return Vec::new();
    }
    let names = face_names(b);
    let today = naming::names(b).with_same_meshes(name);
    let stem = strip_piece(today.as_deref().unwrap_or(name));
    let aliases = |i: usize| naming::names(b).info.get(i).is_some_and(|x| x.synonyms.iter().chain(&x.aliases).any(|a| strip_piece(a) == stem));
    (0..names.len()).filter(|i| names.get(*i).is_some_and(|n| strip_piece(n) == stem) || aliases(*i)).collect()
}

/// [`locate_face`] on one body.
pub(crate) fn locate_on(body: &ModelBody, name: &str, p: Vec3) -> Option<FaceHit> {
    locate_in(std::iter::once((0, body)), name, Some(p)).ok()
}

/// Find a saved manual Project face in its body. Older designs can name a numbered piece of
/// a face that now evaluates whole. Recover it only when the original feature directly made
/// the whole face and the face contains the
/// old pick. [`locate_face`] does the same for the other stored face references (#13252).
pub(crate) fn locate_projected_face(body: &ModelBody, name: &str, p: Vec3) -> Option<(usize, Vec3)> {
    if body.body.is_mesh() {
        return None;
    }
    match locate_in(std::iter::once((0, body)), name, Some(p)) {
        // As [`locate_face`]: a rib's number another face holds now is not the saved face.
        Ok(hit) if !hit.on_point => Some(match rib_faces_at(body, name, p, true).as_slice() {
            [(face, point)] if differs_in_shape(body, hit.face, body, *face) => (*face, *point),
            _ => (hit.face, hit.point),
        }),
        Ok(hit) => Some((hit.face, hit.point)),
        Err(Miss::Gone) => recover_numbered_projected_face(body, name, p).or_else(|| match rib_faces_at(body, name, p, false).as_slice() {
            [one] => Some(*one),
            _ => None,
        }),
        Err(Miss::Several) => None,
    }
}

/// The saved face of a thread or a joint origin the body no longer has, recovered as the one round
/// face it is now: a numbered piece of a round side ([`recover_numbered_round_face`]) or a round
/// wall under an old index ([`recover_renumbered_round_face`]).
pub(crate) fn recover_round_face(body: &ModelBody, name: &str, pick: Vec3) -> Option<(usize, Vec3)> {
    recover_numbered_round_face(body, name, pick).or_else(|| recover_renumbered_round_face(body, name, pick))
}

/// Bound the quadratic scan in remove_faces, which takes the list of faces to remove.
pub(crate) const MAX_PROJECTION_RECOVERY_FACES: usize = 1024;

/// A numbered piece of a face its feature now builds whole: that face, when the feature's new body
/// is as it made it ([`built_whole_by_its_maker`]), or only moved rigidly since (#30454), and the
/// old pick lies on the face. The face's name need not follow exact history: a loft reports none,
/// so its walls are named from their geometry, and the pick on the one face of the stem is what
/// finds it.
fn recover_numbered_projected_face(body: &ModelBody, name: &str, pick: Vec3) -> Option<(usize, Vec3)> {
    let (face, stem) = numbered_whole_face(body, name, pick)?;
    let mut source = body;
    // A non-copy rigid move preserves the constructed face. Follow only certified
    // one-to-one history, never a boolean, shell, copy, or an unproven cached body.
    // Bound the walk just as naming bounds its ancestry walks.
    for _ in 0..naming::MAX_DEPTH {
        let Some(before) = naming::rigid_predecessor(source) else { break };
        source = before;
    }
    if !built_whole_by_its_maker(source, stem) {
        return None;
    }
    on_face(body, face, pick)
}

/// Whether `body` is, as it stands, the new body of the feature that made the face named `stem`
/// (`F8:side:s1`): a box, an extrusion or a solid loft (#25084: along three or more rails a
/// loft made one wall per span of a drawn curve, and makes one per curve now), with nothing
/// built on it since. Then a piece that feature numbered once is part of that face. A changed
/// body may keep the same face name while the face absorbs a smaller piece: projecting that
/// larger face could silently grow a downstream feature's material.
fn built_whole_by_its_maker(body: &ModelBody, stem: &str) -> bool {
    let Some(producer) = stem.strip_prefix('F').and_then(|s| s.split_once(':')).and_then(|(n, _)| n.parse::<u64>().ok()) else {
        return false;
    };
    let live_construction = body.names.cached_construction == Some(producer)
        || body.names.origin.as_ref().is_some_and(|origin| {
            producer == origin.feature.id && naming::makes_body_alone(&origin.feature.kind) && origin.before.body(&body.name).is_none()
        });
    producer == body.feature && live_construction
}

/// For a saved edge between two numbered pieces of one face (`F8:side:s1#1|F8:side:s1#2`) that
/// the feature which made them now builds whole ([`built_whole_by_its_maker`]; #25084): the name
/// of that face, when it is the one face of the stem and the saved point `at` lies on it. The edge is gone, not moved: it lies inside that face now, so no edge is found for it,
/// and a caller keeps what it had of the edge instead of taking another one.
pub(crate) fn edge_inside_whole_face(body: &ModelBody, name: &str, at: Vec3) -> Option<String> {
    if body.body.is_mesh() || !at.is_finite() || !name.contains('#') {
        return None;
    }
    let [a, b] = numbered_edge_whole_faces(name)?[..] else { return None };
    if a != b || name.split('|').any(|part| !part.contains('#')) {
        return None;
    }
    let &[face] = faces_with_stem(body, a).as_slice() else { return None };
    let whole = naming::names(body).faces.get(face).is_some_and(|n| n.as_str() == a);
    (whole && built_whole_by_its_maker(body, a) && on_face(body, face, at).is_some()).then(|| a.to_string())
}

/// A thread's numbered piece of a round side (`F1:side#2`) found as the whole side: it is the one
/// face of its stem, a cylinder or cone (#16602). The pick may predate a diameter edit. A thread wants
/// the whole face whatever piece it was saved on, and a joint origin only its axis and rims, which
/// are the same from every piece; no other feature may use this.
fn recover_numbered_round_face(body: &ModelBody, name: &str, pick: Vec3) -> Option<(usize, Vec3)> {
    let (face, _) = numbered_whole_face(body, name, pick)?;
    // Thread recovery may project a stale pick only onto a face certified by history.
    // Keep this requirement here even when other whole-face callers need no certificate.
    if !naming::names(body).verified(face) {
        return None;
    }
    let round = matches!(body.body.face_exact(face)?, scx_surface::Surface::Cylinder(_) | scx_surface::Surface::Cone(_));
    if !round {
        return None;
    }
    if let Some(hit) = on_face(body, face, pick) {
        return Some(hit);
    }
    // A pick on another face is contradictory evidence, not a stale diameter.
    // In particular, do not pull a pick on a boss's outside wall into its bore.
    if !faces_at_saved_point(body, pick).is_empty() {
        return None;
    }
    // Project onto the supporting surface, then check the actual trimmed face.
    // A closest-point query on the face would clamp a pick beyond a shaft's end
    // onto its rim and silently accept a reference outside the threaded wall.
    let surface = solidcraft_kernel::face_surface(&body.body, face)?;
    let (foot, _) = solidcraft_kernel::datum::surface_foot_and_normal(surface, pick).ok()?;
    on_face(body, face, foot)
}

/// The one face a numbered name's stem finds on `body`, and that stem.
fn numbered_whole_face<'n>(body: &ModelBody, name: &'n str, pick: Vec3) -> Option<(usize, &'n str)> {
    let (stem, number) = name.rsplit_once('#')?;
    let count = body.body.face_count();
    if count > MAX_PROJECTION_RECOVERY_FACES
        || !pick.is_finite()
        || stem.is_empty()
        || strip_piece(stem) != stem
        || number.is_empty()
        || number.starts_with('0')
        || !number.bytes().all(|digit| digit.is_ascii_digit())
    {
        return None;
    }
    let candidates = faces_with_stem(body, stem);
    let &[face] = candidates.as_slice() else { return None };
    let names = naming::names(body);
    let info = names.info.get(face)?;
    if names.faces.get(face)?.as_str() != stem || info.aliases.iter().any(|alias| strip_piece(alias) != stem) {
        return None;
    }
    Some((face, stem))
}

/// A thread's hole or tool round wall saved under a later index than it has now: 0.30.1 built a
/// round tool in several lateral pieces (`F4:bore:side:1`) where the kernel now builds one
/// (`F4:bore:side:0`). The wall is found again when it is the only face of that stem, a
/// cylinder or cone, and the saved pick lies on it (#16602). `None` for any other name.
fn recover_renumbered_round_face(body: &ModelBody, name: &str, pick: Vec3) -> Option<(usize, Vec3)> {
    let face = renumbered_round_face(body, name)?;
    pick.is_finite().then(|| on_face(body, face, pick)).flatten()
}

/// [`recover_renumbered_round_face`] without a pick: the only face of the wall's stem, if it is round.
/// The caller has to know by other means that it is the face saved.
pub(crate) fn renumbered_round_face(body: &ModelBody, name: &str) -> Option<usize> {
    let (stem, index) = name.rsplit_once(':')?;
    if body.body.is_mesh()
        || body.body.face_count() > MAX_PROJECTION_RECOVERY_FACES
        || !stem.ends_with(":side")
        || index.is_empty()
        || !index.bytes().all(|digit| digit.is_ascii_digit())
        || strip_piece(name) != name
    {
        return None;
    }
    let names = naming::names(body);
    let mut found = None;
    for (face, face_name) in names.faces.iter().enumerate() {
        // Every face of the stem counts, split pieces (`:1#2`) included: only a stem with one
        // face left can stand for the missing index.
        let Some((other, _)) = face_name.rsplit_once(':') else { continue };
        if other != stem {
            continue;
        }
        if found.replace(face).is_some() {
            return None;
        }
    }
    let face = found?;
    let round = matches!(body.body.face_exact(face)?, scx_surface::Surface::Cylinder(_) | scx_surface::Surface::Cone(_));
    (round && names.info.get(face)?.verified).then_some(face)
}

/// A segmented thread's flank piece saved by index (`F2:face:12`) that the body no longer has,
/// or whose index now names another face: scx builds each flank as one face across all turns
/// (`scx_make::screw`, PF1713), where the pin's segmented build broke it at every half turn, so
/// the saved index is gone or moved (sc-911 G21 [162]). The flank is found again as the one
/// free-form (NURBS or procedural) face of the same feature's `face` stem that the saved pick lies
/// on (picks carry intent). `None` for any other name, and when no face or several hold the pick.
pub(crate) fn recover_segmented_flank_face(body: &ModelBody, name: &str, pick: Vec3) -> Option<(usize, Vec3)> {
    let (stem, index) = name.rsplit_once(':')?;
    if body.body.is_mesh()
        || body.body.face_count() > MAX_PROJECTION_RECOVERY_FACES
        || !pick.is_finite()
        || !stem.ends_with(":face")
        || !stem.starts_with('F')
        || index.is_empty()
        || !index.bytes().all(|digit| digit.is_ascii_digit())
        || strip_piece(name) != name
    {
        return None;
    }
    let names = naming::names(body);
    let mut found = None;
    for (face, face_name) in names.faces.iter().enumerate() {
        let Some((other, _)) = face_name.rsplit_once(':') else { continue };
        if other != stem || !matches!(body.body.face_exact(face), Some(scx_surface::Surface::Nurbs(_) | scx_surface::Surface::Procedural(_))) {
            continue;
        }
        let Some(hit) = on_face(body, face, pick) else { continue };
        if found.replace(hit).is_some() {
            return None;
        }
    }
    found
}

/// The point of face `face` nearest `pick`, when `pick` lies on that face itself (the exact
/// query is the kernel's [`solidcraft_kernel::Body::point_lies_on_face`]).
pub(crate) fn on_face(body: &ModelBody, face: usize, pick: Vec3) -> Option<(usize, Vec3)> {
    let tolerance = (body.body.size() * 1e-3).max(1e-3);
    let point = body.body.point_lies_on_face(face, pick, tolerance).ok()??;
    Some((face, point))
}

/// How close, relative to a body's size, a saved pick must lie to a face for
/// [`faces_at_saved_point`]: a pick is a point the face had, so only rounding separates them.
const SAVED_POINT_TOL: f64 = 1e-7;

pub(crate) fn saved_point_tolerance(body: &ModelBody) -> f64 {
    (body.body.size() * SAVED_POINT_TOL).max(1e-3 * 1e-3)
}

/// The mesh digest and the digest of the inputs, where it has one, of a face of a converted mesh
/// (`F7:mesh:<digest>:from:<inputs>:face:<k>`): `None` for any other face.
pub(crate) fn conversion_of(name: &FaceName) -> Option<(&str, Option<&str>)> {
    let Base::Made { role: Role::Other(role), .. } = &name.base else { return None };
    let (mesh, _) = role.strip_prefix("mesh:")?.split_once(":face:")?;
    Some(mesh.split_once(":from:").map_or((mesh, None), |(mesh, inputs)| (mesh, Some(inputs))))
}

/// Whether `own` is a face of the conversion that made the face named `wanted`, worked out by
/// another build (#37134). A build can reduce or repair the same mesh to other triangles, and
/// then every face of the solid has a new name although nobody edited the design. The digest of
/// the inputs in both names tells this from an edit: a changed mesh, option or tolerance makes
/// other faces, and the name stays lost. A name saved before names had that digest can't say, so
/// its saved point alone decides.
fn same_conversion(wanted: &FaceName, own: &FaceName) -> bool {
    let copies = |name: &FaceName| -> Vec<Suffix> { name.suffixes.iter().filter(|s| matches!(s, Suffix::Copy { .. })).cloned().collect() };
    let (Some((old, from)), Some((new, Some(inputs)))) = (conversion_of(wanted), conversion_of(own)) else { return false };
    old != new && from.is_none_or(|from| from == inputs) && wanted.made_by() == own.made_by() && copies(wanted) == copies(own)
}

/// The faces of [`same_conversion`] on the body with these names.
fn reconverted_faces(names: &Names, wanted: &FaceName) -> Vec<usize> {
    if conversion_of(wanted).is_none() {
        return Vec::new();
    }
    let same = |own: &String| FaceName::parse(own).is_ok_and(|own| same_conversion(wanted, &own));
    let known = |face: usize| names.info.get(face).is_some_and(|info| info.synonyms.iter().any(same));
    names.faces.iter().enumerate().filter(|(face, own)| same(own) || known(*face)).map(|(face, _)| face).collect()
}

/// How far a pick a display mesh put just off its face can lie from it.
fn loose_point_tolerance(b: &ModelBody) -> f64 {
    (b.body.size() * 1e-3).max(1e-3)
}

/// The one face the saved pick `p` lies on among those of the conversion that made the face named
/// `wanted` (see [`same_conversion`]), and that faces along `facing` when given. The first of
/// `reaches` at which the pick lies on any of them decides: on several, it finds nothing.
fn reconverted_face<'a>(
    bodies: impl Iterator<Item = (usize, &'a ModelBody)>,
    wanted: &FaceName,
    p: Vec3,
    facing: Option<Vec3>,
    reaches: &[fn(&ModelBody) -> f64],
) -> Option<FaceHit> {
    if conversion_of(wanted).is_none() || !p.is_finite() {
        return None;
    }
    let candidates: Vec<(usize, &ModelBody, Vec<usize>)> =
        bodies.filter(|(_, b)| !b.body.is_mesh()).map(|(bi, b)| (bi, b, reconverted_faces(&naming::names(b), wanted))).collect();
    for reach in reaches {
        let mut found = None;
        for (body, b, faces) in &candidates {
            let reach = reach(b);
            for &face in faces {
                // A mesh can convert to thousands of flat faces: most are ruled out by their plane.
                // `facing` is met within about a degree: other triangles can tilt a face a little.
                let may_hold = match (b.body.planar_face(face), facing) {
                    (Some(plane), Some(way)) => plane.matches_oriented_face(p, way, 0.9998, reach),
                    (Some(plane), None) => plane.height(p).abs() <= reach,
                    (None, facing) => facing.is_none(),
                };
                if !may_hold {
                    continue;
                }
                let Some(point) = b.body.point_lies_on_face(face, p, reach).ok()? else { continue };
                if found.is_some() {
                    return None;
                }
                found = Some(FaceHit { body: *body, face, point, verified: false, on_point: true });
            }
        }
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The faces each of `parts`, the faces of a saved edge or vertex name, may be now, at least one
/// of them by [`same_conversion`]. `None` when a part has none.
fn reconverted_parts(names: &Names, parts: &[impl AsRef<str>]) -> Option<Vec<Vec<usize>>> {
    if parts.len() > MAX_VERTEX_INCIDENT {
        return None;
    }
    let mut reconverted = false;
    let mut found = Vec::with_capacity(parts.len());
    for part in parts {
        let part = part.as_ref();
        let mut faces: Vec<usize> =
            (0..names.faces.len()).filter(|&face| crate::history_names::matches(names, face, part).is_some_and(exactly)).collect();
        if faces.is_empty() {
            faces = reconverted_faces(names, &FaceName::parse(part).ok()?);
            reconverted = true;
        }
        if faces.is_empty() {
            return None;
        }
        found.push(faces);
    }
    reconverted.then_some(found)
}

/// The one edge through the saved pick between faces of the conversion that made the faces the
/// name gives (see [`same_conversion`]).
fn reconverted_edge(b: &ModelBody, names: &Names, wanted: &str, near: Vec3) -> Option<EdgeHit> {
    if !wanted.contains(":mesh:") || b.body.is_mesh() || !near.is_finite() {
        return None;
    }
    let parts = reconverted_parts(names, &split_top_level_bars(wanted))?;
    let [a, other] = parts.as_slice() else { return None };
    edge_at_saved_pick(b, a, other, near, saved_point_tolerance(b))
}

/// The one vertex at the saved pick on faces of the conversion that made the faces the name gives
/// (see [`same_conversion`]). How many faces meet there can differ: the vertex is the same point.
fn reconverted_vertex(b: &ModelBody, incident: &[Vec<u32>], names: &Names, wanted: &[String], near: Vec3) -> Option<VertexHit> {
    if !near.is_finite() || !wanted.iter().any(|part| part.contains(":mesh:")) {
        return None;
    }
    let tolerance = saved_point_tolerance(b);
    let mut on = incident
        .iter()
        .enumerate()
        .filter_map(|(v, faces)| b.body.vertex_point(v).filter(|p| p.is_finite() && p.dist(near) <= tolerance).map(|point| (v, faces, point)));
    let (Some((vertex, faces, point)), None) = (on.next(), on.next()) else { return None };
    let parts = reconverted_parts(names, wanted)?;
    let bounds = |part: &Vec<usize>| faces.iter().any(|f| part.contains(&(*f as usize)));
    parts.iter().all(bounds).then_some(VertexHit { vertex, point, verified: false, on_point: true })
}

/// The face of `body` an attachment to `target` stands on now, when another build named the
/// converted mesh's faces (see [`same_conversion`]). `saved` is the plane the attachment was saved
/// in and the point picked on its face, in the body's coordinates: the face lies under the pick
/// and faces the same way. The point in `target` is the origin of the face's plane, a corner of
/// the box round it. Other faces can meet there, and it can lie off a face that is no rectangle,
/// so it only stands in for a pick. With no pick, one face alone in the saved plane is the one too.
pub(crate) fn reconverted_face_on(
    body: &ModelBody,
    target: &crate::config::ConfigFaceTarget,
    saved: Option<(&Plane, Option<Vec3>)>,
) -> Option<usize> {
    let lineage = matches!(target.certificate, Some(crate::config::FaceCertificate::Lineage));
    if !lineage || body.definition_name() != target.body {
        return None;
    }
    // The face is of the feature the attachment names, as for a face found by its name.
    if crate::persistent_name::made_by(&target.name) != Some(target.origin_feature) {
        return None;
    }
    let wanted = FaceName::parse(&target.name).ok()?;
    let on = |point: Vec3, facing: Option<Vec3>, reaches: &[fn(&ModelBody) -> f64]| {
        reconverted_face(std::iter::once((0, body)), &wanted, point, facing, reaches).map(|hit| hit.face)
    };
    let corner = crate::apply_point(&body.source_transform, target.point);
    // Not knowing the way the face faces, only a point well inside one face tells it.
    let Some((plane, at)) = saved else { return on(corner, None, &[loose_point_tolerance]) };
    let near = [saved_point_tolerance, loose_point_tolerance];
    if let Some(face) = at.into_iter().chain([corner]).find_map(|point| on(point, Some(plane.normal()), &near)) {
        return Some(face);
    }
    if at.is_some() || body.body.is_mesh() {
        return None;
    }
    let in_plane = |face: &usize| {
        body.body.planar_face(*face).is_some_and(|now| now.matches_oriented_face(plane.origin, plane.normal(), 0.9998, loose_point_tolerance(body)))
    };
    let mut faces = reconverted_faces(&naming::names(body), &wanted).into_iter().filter(in_plane);
    faces.next().filter(|_| faces.next().is_none())
}

/// Whether a stored face name that finds nothing may be found again at its saved point `at`
/// ([`faces_at_saved_point`]): the feature and role that made the named face still make a face
/// of one of `bodies` (the name's root, before its first `@` or `#`: `F73:side:l47` of
/// `F73:side:l47@F90.1@F174.1`), so only how the face was told apart changed, as when its name
/// was worked out from geometry before Align kept history (#20308, #22919). So may a cap name a
/// join gave by where the face lies (see [`cap_named_by_height`]). A face whose own
/// root is gone (its sketch curve deleted and drawn again) is still lost, and so are a name
/// saved before format 14 ([`LEGACY_MARK`]), whose faces were cut differently, and a sheet's
/// face name.
pub(crate) fn refound_at_saved_point<'b>(name: &str, at: Vec3, bodies: impl IntoIterator<Item = &'b ModelBody>) -> bool {
    if name.is_empty() || legacy_name(name).is_some() || crate::sheet::split_sheet_face_name(name).is_some() {
        return false;
    }
    let root = name_root(name);
    if root.is_empty() {
        return false;
    }
    bodies
        .into_iter()
        .filter(|b| !b.body.is_mesh())
        .any(|b| face_names(b).iter().any(|own| name_root(own) == root) || cap_named_by_height(b, name, at))
}

/// Whether `name` is the cap name an extrude without history gave the flat face of `b` the saved
/// point `at` lies on. 0.30.1 named every face of a body such an extrude joined from geometry,
/// after that extrude: a flat face parallel to its sketch was its `top`, `start` or `bottom` by
/// the side of the sketch plane it lies on, whichever feature made it (#15891). The face has its
/// own feature's name now, and the extrude may make no cap on that side at all. The caller still
/// takes the face only when what it reads from it is unchanged.
fn cap_named_by_height(b: &ModelBody, name: &str, at: Vec3) -> bool {
    guessed_extrude_role(b, name).is_some_and(|(plane, role, _)| {
        faces_at_saved_point(b, at).into_iter().any(|(face, point)| cap_role_at(b, &plane, face, point) == Some(role))
    })
}

/// The edge of `b` through the saved point `at`, clear of its ends, when `name` is what an extrude
/// without history called it (see [`cap_named_by_height`]): an edge between one of its caps, by the
/// side of the sketch plane, and a wall, named after the sketch curve nearest it. The curve was a
/// guess, so the wall only has to be no cap and the curve one the sketch still has: the caller
/// takes the edge only when it projects to exactly the geometry it did. Projecting loses the depth
/// along the sketch normal, so `at` must still be on the cap's plane, to rounding: a saved point off
/// a curved edge (it was read on its display polyline) is off it within that plane only.
pub(crate) fn edge_named_by_height(b: &ModelBody, name: &str, at: Vec3) -> Option<usize> {
    if b.body.is_mesh() || !at.is_finite() || legacy_name(name).is_some() {
        return None;
    }
    let parts = split_top_level_bars(strip_edge_number(name));
    let [first, second] = parts.as_slice() else { return None };
    let (cap, wall) = if name_root(first).contains(":side:") { (second, first) } else { (first, second) };
    let (plane, role, sketch) = guessed_extrude_role(b, cap)?;
    let (_, wall_role, wall_sketch) = guessed_extrude_role(b, wall)?;
    let curve = wall_role.strip_prefix("side:")?;
    if !std::ptr::eq(sketch, wall_sketch) || !sketch.sketch.curves.iter().any(|c| c.id == curve && !c.construction) {
        return None;
    }
    let edge = exact_edge_through(b, at)?;
    let [p, q] = b.body.topology().edge_face_pair(edge)?;
    let (p, q) = (p as usize, q as usize);
    let cap = match (cap_role_at(b, &plane, p, at), cap_role_at(b, &plane, q, at)) {
        (Some(found), None) if found == role => p,
        (None, Some(found)) if found == role => q,
        _ => return None,
    };
    let flat = b.body.planar_face(cap)?;
    let off = solidcraft_math::symmetry::MirrorPlane::through(flat.origin, flat.normal())?.height(at).abs();
    (off <= (b.body.size() * 1e-6).max(1e-6)).then_some(edge)
}

/// For a face name an extrude in the history of `b` could have given without history: the plane of
/// its sketch, the role, and the sketch. A copy's name (`@`) or a numbered piece's says nothing of
/// where the face lies, so it is not one.
fn guessed_extrude_role<'b, 'n>(b: &'b ModelBody, name: &'n str) -> Option<(solidcraft_values::Plane, &'n str, &'b crate::SolvedSketch)> {
    let root = name_root(name);
    let rest = name.strip_prefix(root)?;
    if naming::strip_piece(name) != root || !(rest.is_empty() || rest.starts_with("#[")) {
        return None;
    }
    let (fid, role) = root.strip_prefix('F')?.split_once(':')?;
    let origin = history_origin(b, fid.parse().ok()?)?;
    let FeatureKind::Extrude { sketch, .. } = &origin.feature.kind else { return None };
    let solved = origin.before.sketch(sketch.0)?;
    Some((solved.plane, role, solved))
}

/// The cap role of face `face` of `b` by its height at `point` over the sketch plane `plane` (see
/// [`crate::lineage::extrude_cap_role`]), read from its exact plane: `None` when it is not flat
/// and parallel to the sketch.
fn cap_role_at(b: &ModelBody, plane: &solidcraft_values::Plane, face: usize, point: Vec3) -> Option<&'static str> {
    let flat = b.body.planar_face(face)?;
    let normal = plane.normal();
    if !solidcraft_math::affine::directions_parallel(flat.normal().into(), normal.into(), solidcraft_math::affine::PARALLEL_ANGLE) {
        return None;
    }
    let role = crate::lineage::extrude_cap_role(solidcraft_math::symmetry::MirrorPlane::through(plane.origin, normal)?.height(point));
    ["top", "start", "bottom"].into_iter().find(|known| *known == role)
}

/// A face name up to its first `@` (a copy or a move) or `#` (a piece) outside brackets.
fn name_root(name: &str) -> &str {
    let mut depth = 0usize;
    for (i, c) in name.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            '@' | '#' if depth == 0 => return &name[..i],
            _ => {}
        }
    }
    name
}

/// The faces of `body` that a saved pick `p` lies on, to within a ten-millionth of the body's
/// size (at least a micrometre), each with the point on it. A stored face name can find nothing
/// although the face is still there, unchanged: the name was worked out from geometry when it
/// was saved (an Align that kept no history, #20308) and the face has its exact name now
/// (#22919). The faces under the pick are only candidates: the caller takes one only when what
/// it reads from it is exactly what it read before (the same plane, the same projected edges).
pub(crate) fn faces_at_saved_point(body: &ModelBody, p: Vec3) -> Vec<(usize, Vec3)> {
    if body.body.is_mesh() || !p.is_finite() || body.body.face_count() > MAX_PROJECTION_RECOVERY_FACES {
        return Vec::new();
    }
    let tolerance = saved_point_tolerance(body);
    (0..body.body.face_count()).filter_map(|face| Some((face, body.body.point_lies_on_face(face, p, tolerance).ok()??))).collect()
}

/// The one face a name `model.faces` lists finds, on the body called `body` or, without one, on
/// any body. `Err` says why there is no such face, or why the name does not name just one (the
/// pieces of a split face, or the same face on several bodies): a command that takes a face by
/// its name has no point to tell the pieces apart by.
pub fn locate_one(st: &ModelState, body: Option<&str>, name: &str) -> Result<FaceHit, String> {
    if let Some(n) = body
        && !st.bodies.iter().any(|b| b.name == n)
    {
        return Err(format!("no body `{n}`"));
    }
    if let Some((sheet_body, _)) = crate::sheet::split_sheet_face_name(name) {
        if body.is_some_and(|n| n != sheet_body) {
            return Err(format!("`{name}` is a face of `{sheet_body}`"));
        }
        // No sheet names a face so now (see [`crate::sheet::sheet_face_name`]).
        return Err(format!("no face is named `{name}` (`model.faces` lists the names)"));
    }
    let bodies: Vec<(usize, &ModelBody)> =
        st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh() && body.is_none_or(|n| b.name == n)).collect();
    // As [`locate_face`]: the names of several bodies are worked out on all cores first.
    if bodies.len() > 1 && legacy_name(name).is_none() {
        naming::warm_names(bodies.iter().map(|(_, b)| *b));
    }
    locate_in(bodies.iter().copied(), name, None).map_err(|miss| match miss {
        Miss::Gone => match st
            .bodies
            .iter()
            .find(|b| b.body.is_mesh() && body.is_none_or(|n| b.name == n) && naming::face_names(b).iter().any(|f| f.as_str() == name))
        {
            Some(b) => {
                format!("`{name}` is a face of mesh body `{}` (a mesh, not a solid): use Convert Mesh to make it a solid first", b.name)
            }
            None => format!("no face is named `{name}` (`model.faces` lists the names)"),
        },
        Miss::Several => {
            format!("`{name}` names more than one face (pieces of a split face, or faces of several bodies): give `body`, or the name of one piece")
        }
    })
}

#[cfg(test)]
#[path = "name_lookup_parse_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod parse_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Operation;
    use crate::naming::{NameCell, edge_name_index, vertex_name_index};
    use solidcraft_math::det::DetMath;

    /// #39192: a plate 110 x 60 x 4 (halfway plane z = 2) with a rib 2 thick right across at x = 30
    /// (its sheet at x = 31) and one along x at y = 40 (at y = 41) that stops short of it, and what
    /// a saved point says of the sheet the number finds, here always the one at y = 41. At a point
    /// of the rib across, that rib. On the line where the rib across meets the plate, neither can
    /// be told from the other and the number is of a third: the sheet is to be picked again.
    #[test]
    fn a_midsurfaces_number_is_judged_by_the_saved_point() {
        use crate::{Document, Model, point_expr};
        let mut doc = Document::default();
        let mut add = |corner: [f64; 3], [length, width, height]: [&str; 3], operation| {
            let kind = FeatureKind::Box {
                corner: point_expr(Vec3::new(corner[0], corner[1], corner[2])),
                length: length.into(),
                width: width.into(),
                height: height.into(),
                centred: false,
                turn: None,
                operation,
            };
            doc.add_feature(kind, None).unwrap();
        };
        add([0., 0., 0.], ["110", "60", "4"], Operation::NewBody);
        add([30., 0., 4.], ["2", "60", "20"], Operation::Join);
        add([50., 40., 4.], ["40", "2", "20"], Operation::Join);
        let mut model = Model::new();
        model.evaluate(&doc);
        let opts = crate::midsurface::Options { max_thickness: 7., ..Default::default() };
        let pairs = crate::midsurface::analyze(&model.state().bodies[0].body, &opts).unwrap().pairs;
        let faces = pairs.iter().flat_map(|pair| pair.points).map(|[x, y, z]| crate::FacePick(Vec3::new(x, y, z))).collect();
        let midsurface = FeatureKind::SurfaceMidsurface {
            body: None,
            faces,
            max_thickness: "7".into(),
            min_thickness: None,
            min_aspect: None,
            carry_holes: true,
            suppress_holes_below: None,
            stitch: true,
            faces_one_way: false,
            remove_original: false,
            tolerance: None,
        };
        let id = doc.add_feature(midsurface, None).unwrap();
        model.evaluate(&doc);
        let st = model.state();
        let (at, sheets) = st.bodies.iter().enumerate().find(|(_, b)| b.body.is_surface()).unwrap();
        let on = |p: [f64; 3]| {
            let p = Vec3::new(p[0], p[1], p[2]);
            (0..sheets.body.face_count()).filter(|&f| sheets.body.point_lies_on_face(f, p, 1e-6).unwrap().is_some()).collect::<Vec<_>>()
        };
        let (along, across) = (on([70., 41., 13.]), on([31., 10., 13.]));
        assert!(along.len() == 1 && across.len() == 1 && along != across, "{along:?} {across:?}");
        let name = naming::face_names(sheets)[along[0]].clone();
        assert!(name.starts_with(&format!("F{id}:face:")), "{name}");
        let find = |p: [f64; 3]| locate_face(&st, &name, Vec3::new(p[0], p[1], p[2]));
        assert_eq!(find([70., 41., 13.]).unwrap().face, along[0], "at its own point");
        assert_eq!(find([31., 10., 13.]).unwrap().face, across[0], "at the other rib's");
        assert!(on([31., 10., 2.]).len() > 1, "the foot of the rib across is on the plate too");
        assert!(find([31., 10., 2.]).is_none(), "at the foot of the other rib");
        // Off every sheet, 6 beside its own: the number stands, and nothing is said.
        let beside = Vec3::new(70., 47., 13.);
        let hit = locate_face(&st, &name, beside).unwrap();
        assert_eq!((hit.face, moved_sheet_note(&st, &name, beside, &hit)), (along[0], None));
        // 14 beside it, 11 over the plate: the number stands, and says that it is in doubt.
        let far = Vec3::new(70., 55., 13.);
        let hit = locate_face(&st, &name, far).unwrap();
        assert_eq!(hit.face, along[0]);
        assert!(moved_sheet_note(&st, &name, far, &hit).unwrap().contains("check that this is still on the right sheet"));
        assert_eq!(at, hit.body);
    }

    #[test]
    fn old_sphere_numbers_require_their_saved_face_edge_or_vertex_picks() {
        use crate::{Document, Model, point_expr};
        let mut doc = Document::default();
        doc.add_feature(
            FeatureKind::Box {
                corner: point_expr(Vec3::new(45., -30., 120.)),
                length: "330".into(),
                width: "30".into(),
                height: "280".into(),
                centred: false,
                turn: None,
                operation: Operation::NewBody,
            },
            None,
        )
        .unwrap();
        let center = point_expr(Vec3::new(210., 1400., 260.));
        let sphere = FeatureKind::Sphere { center, radius: "1428".into(), operation: Operation::Intersect };
        doc.add_feature(sphere, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let reopened = Model::adopt(&doc, &model.saved(&doc).unwrap()).unwrap().state();
        assert!(reopened.bodies[0].names.origin.is_none());
        for st in [model.state(), reopened] {
            let body = &st.bodies[0];
            // 0.53.0 saved the spherical patch as result face 4, and its right edge by both faces.
            let face = "F2:face:4";
            let pick = Vec3::new(210., -28., 260.);
            let hit = locate_face(&st, face, pick).unwrap();
            assert_eq!(naming::face_names(body)[hit.face], "F2:side");
            assert!(hit.on_point && !hit.verified);
            assert!(locate_face(&st, face, Vec3::new(210., 0., 260.)).is_none());
            assert!(locate_one(&st, None, face).is_err());
            assert!(matches!(locate_in([(0, body), (1, body)].into_iter(), face, Some(pick)), Err(Miss::Several)));

            let edge = "F1:+x|F2:face:4";
            // Intersect x = 375 and z = 260 with the sphere, on the near side of the box.
            let edge_pick = Vec3::new(375., 1400. - (1428_f64.det_powi(2) - 165_f64.det_powi(2)).sqrt(), 260.);
            let hit = locate_edge(body, edge, edge_pick).unwrap();
            assert_eq!(edge_name_index(body).names[hit.edge], "F1:+x|F2:side");
            assert!(hit.on_point && !hit.verified);
            // On the right face's opposite edge, which does not touch the sphere.
            assert!(locate_projected_edge(body, edge, Vec3::new(375., 0., 260.)).is_err());
            // Test change (round 25, scx sc-911 G3 [87]): the pin's sphere seam crossed the left
            // rim here, so two arcs touched the saved point and the old piece number could not
            // choose between them (a refusal). scx's sphere seam does not reach the x = 45 face:
            // its rim on the sphere is one whole edge, the only edge between that face and the
            // sphere, so the saved piece is that rim, found at its point (no guess between
            // pieces is left to make).
            let shared = Vec3::new(45., edge_pick.y, 260.);
            let names = edge_name_index(body);
            assert_eq!(names.names.iter().filter(|n| n.as_str() == "F1:-x|F2:side").count(), 1, "the left rim is one edge");
            let hit = locate_projected_edge(body, "F1:-x|F2:face:4~1", shared).unwrap();
            assert_eq!(names.names[hit.edge], "F1:-x|F2:side");

            let vertex = "F1:+x|F1:+z|F2:face:4";
            let corner = Vec3::new(375., 1400. - (1428_f64.det_powi(2) - 165_f64.det_powi(2) - 140_f64.det_powi(2)).sqrt(), 400.);
            let hit = locate_projected_vertex(body, vertex, corner).unwrap();
            assert_eq!(vertex_name_index(body).names[hit.vertex], "F1:+x|F1:+z|F2:side");
            assert!(hit.on_point && !hit.verified);
            assert!(locate_projected_vertex(body, vertex, Vec3::new(375., 0., 400.)).is_err());
            assert!(locate_projected_vertex(body, "F1:-x|F1:+z|F2:face:4", corner).is_err());
        }
    }

    #[test]
    fn numbered_thread_face_reports_contact_at_the_original_pick() {
        let mut doc = crate::Document::default();
        doc.add_feature(
            FeatureKind::Cylinder {
                base: crate::point_expr(Vec3::ZERO),
                axis: crate::dir_expr(Vec3::Z),
                radius: "6".into(),
                height: "40".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        // A diameter edit from 10 to 12 moves the wall from x=5 to x=6.
        // At mid-height z=20 the old pick projects radially onto the wall.
        let stale = locate_thread_face_on_body(&st, None, "F1:side#1", Vec3::new(5., 0., 20.)).unwrap();
        assert!(!stale.on_point);
        assert!(stale.verified);
        assert!((stale.point.x - 6.).abs() < 1e-6);
        assert!(stale.point.y.abs() < 1e-6);
        assert!((stale.point.z - 20.).abs() < 1e-6);
        let current = locate_thread_face_on_body(&st, None, "F1:side#1", Vec3::new(6., 0., 20.)).unwrap();
        assert!(current.on_point);
        assert_eq!(stale.face, current.face);
        assert_eq!(stale.body, current.body);
    }

    #[test]
    fn old_standalone_join_sphere_face_keeps_its_exact_synonym() {
        let mut doc = crate::Document::default();
        doc.add_feature(FeatureKind::Sphere { center: crate::point_expr(Vec3::ZERO), radius: "5".into(), operation: Operation::Join }, None).unwrap();
        doc.add_feature(
            FeatureKind::Cylinder {
                base: crate::point_expr(Vec3::new(20., 0., 0.)),
                axis: crate::dir_expr(Vec3::Z),
                radius: "5".into(),
                height: "10".into(),
                operation: Operation::NewBody,
                references: Vec::new(),
            },
            None,
        )
        .unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let hit = locate_one(&st, None, "F1:face:0").unwrap();
        assert!(hit.verified);
        assert_eq!(naming::face_names(&st.bodies[hit.body])[hit.face], "F1:side");
        assert!(locate_face(&st, "F1:face:4", Vec3::new(5., 0., 0.)).is_none());
        // A cylinder also calls its wall "side", but it did not use sphere result ordinals.
        assert!(locate_face(&st, "F2:face:4", Vec3::new(25., 0., 5.)).is_none());
    }

    #[test]
    fn a_numbered_edge_beside_a_standalone_sphere_is_found_by_the_sphere_s_old_numbered_name() {
        use crate::{Document, Model, point_expr};
        // As in #19788: a slot cut across a sphere. The sphere's seam splits the arc along each
        // wall of the slot in two, and the edges are told apart by their numbers (`~1`, `~2`).
        let mut doc = Document::default();
        doc.add_feature(FeatureKind::Sphere { center: point_expr(Vec3::ZERO), radius: "50".into(), operation: Operation::NewBody }, None).unwrap();
        let slot = FeatureKind::Box {
            corner: point_expr(Vec3::new(-17., -60., 22.)),
            length: "34".into(),
            width: "120".into(),
            height: "30".into(),
            centred: false,
            turn: None,
            operation: Operation::Cut,
        };
        doc.add_feature(slot, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let body = &st.bodies[0];
        let m = body.edge_view();
        let mut found = 0;
        for (i, name) in edge_name_index(body).names.iter().enumerate() {
            let Some(rest) = name.strip_prefix("F1:side|").filter(|_| strip_edge_number(name).len() != name.len()) else { continue };
            // A design saved before a sphere's face had a role called it `F1:face:0`.
            let saved = format!("F1:face:0|{rest}");
            let pick = edge_mid(&m.edges, i).unwrap();
            let hit = locate_edge(body, &saved, pick).unwrap_or_else(|e| panic!("`{saved}`: {e}"));
            assert_eq!(hit.edge, i, "`{saved}` found another edge");
            // A point that lies on no edge of that name finds none.
            assert!(locate_edge(body, &saved, Vec3::new(0., 0., -50.)).is_err());
            found += 1;
        }
        assert!(found >= 2, "the slot's walls should leave numbered edges beside the sphere: {found}");
    }

    #[test]
    fn a_named_curved_edge_is_found_at_a_point_of_its_exact_curve() {
        use crate::{Document, Model, point_expr};
        // A slot cut across a sphere: the slot's walls meet the sphere along arcs. A name found
        // away from its point hands on the edge's middle, and an operation given that point must
        // find the edge exactly, so it lies on the sphere (the middle of the display polyline
        // stands inside it by the chord's sagitta).
        let mut doc = Document::default();
        doc.add_feature(FeatureKind::Sphere { center: point_expr(Vec3::ZERO), radius: "50".into(), operation: Operation::NewBody }, None).unwrap();
        let slot = FeatureKind::Box {
            corner: point_expr(Vec3::new(-17., -60., 22.)),
            length: "34".into(),
            width: "120".into(),
            height: "30".into(),
            centred: false,
            turn: None,
            operation: Operation::Cut,
        };
        doc.add_feature(slot, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let body = &st.bodies[0];
        let m = body.edge_view();
        let mut arcs = 0;
        for (i, name) in edge_name_index(body).names.iter().enumerate() {
            if !name.starts_with("F1:") {
                continue;
            }
            let hit = locate_edge(body, name, Vec3::new(0., 0., -500.)).unwrap_or_else(|e| panic!("`{name}`: {e}"));
            assert_eq!(hit.edge, i, "`{name}` found another edge");
            assert!(!hit.on_point);
            assert_eq!(Some(hit.point), solidcraft_kernel::edge_middle(&body.body, i).unwrap(), "`{name}`: the exact middle");
            assert!(
                (hit.point.dist(Vec3::ZERO) - 50.0).abs() < 1e-9,
                "`{name}`: {:?} is off the sphere by {}",
                hit.point,
                hit.point.dist(Vec3::ZERO) - 50.0
            );
            // Test change (scx PF5296): the middle of each chord, not of the whole polyline, which
            // on scx is a point of the arc itself.
            let inside = |w: &[Vec3]| (((w[0] + w[1]) * 0.5).dist(Vec3::ZERO) - 50.0).abs() > 1e-6;
            arcs += usize::from(m.edges[i].windows(2).any(inside));
        }
        assert!(arcs >= 2, "the slot's walls should meet the sphere along arcs whose polylines stand inside it: {arcs}");
    }

    /// A box 20 mm on a side, centred, with a torus (major 12, minor 5, about z) cut round its
    /// waist: the groove the case-13 design cuts (APP-6), without the cylinder and the sphere.
    fn torus_groove(more: &[(&str, serde_json::Value)]) -> crate::Document {
        use crate::{Document, point_expr};
        let mut doc = Document::default();
        let cube = FeatureKind::Box {
            corner: point_expr(Vec3::ZERO),
            length: "20".into(),
            width: "20".into(),
            height: "20".into(),
            centred: true,
            turn: None,
            operation: Operation::NewBody,
        };
        doc.add_feature(cube, None).unwrap();
        doc.add_feature(
            FeatureKind::Torus { center: point_expr(Vec3::ZERO), major: "12".into(), minor: "5".into(), operation: Operation::Cut },
            None,
        )
        .unwrap();
        for (names, kind) in more {
            let id = doc.add_feature(serde_json::from_value(kind.clone()).unwrap(), None).unwrap();
            doc.feature_mut(id).unwrap().edge_names = vec![(*names).to_string()];
        }
        doc
    }

    /// The point at x = 10, y = 3 on the groove's upper (`side` 1) or lower (-1) rim.
    fn rim_at(side: f64) -> Vec3 {
        let rho = 109_f64.sqrt();
        Vec3::new(10., 3., side * (25. - (rho - 12.) * (rho - 12.)).sqrt())
    }

    #[test]
    fn old_torus_numbers_find_the_torus_side_under_their_saved_picks() {
        use crate::Model;
        // APP-6 (user case 13). Before the torus had face roles, its face in a boolean was named
        // by its place among the result's faces, which follows the kernel's face order. The pin
        // saved this groove as `F2:face:10` and the round on its upper +x rim as below (the
        // pin's `solid.fillet` at the point below); case 13's pin saved `F3:face:20` where scx's order
        // put the same face at 18. The pin's torus, and scx's, is one face, so any number of it
        // stands for its side, found under the saved pick.
        let doc = torus_groove(&[]);
        let mut model = Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let body = &st.bodies[0];
        let names = naming::face_names(body);
        assert!(names.iter().any(|n| strip_piece(n) == "F2:side"), "the groove is the torus's side now: {names:?}");
        assert!(!names.iter().any(|n| n.contains(":face:")), "no face is named by its place: {names:?}");
        // The groove's innermost point: rho = 12 - 5 on the +x axis, inside the cube.
        let inner = Vec3::new(7., 0., 0.);
        for old in ["F2:face:10", "F2:face:18", "F2:face:20"] {
            let hit = locate_face(&st, old, inner).unwrap_or_else(|| panic!("`{old}` should find the groove"));
            assert_eq!(strip_piece(&names[hit.face]), "F2:side", "`{old}`");
            assert!(hit.on_point && !hit.verified, "`{old}`: found by its saved point, not by its name");
        }
        // Off the torus (the cube's +x face) it is not taken for the groove.
        assert!(locate_face(&st, "F2:face:10", Vec3::new(10., 0., 8.)).is_none());
        // A point on the upper +x rim: x = 10 and y = 3 on the torus, (sqrt(109) - 12)^2 + z^2 = 25.
        // (At y = 0 the torus's seam splits the rim, and a point there lies on both its edges.)
        let rim = rim_at(1.);
        let edges = edge_name_index(body);
        let hit = locate_edge(body, "F1:+x#[F1:+z]|F2:face:10~2", rim).unwrap();
        let found = &edges.names[hit.edge];
        assert!(found.starts_with("F1:+x#[F1:+z]|F2:side"), "{found}");
        assert!(hit.on_point && !hit.verified);
        // The lower rim's point is not on the upper piece of the +x face.
        assert!(locate_edge(body, "F1:+x#[F1:+z]|F2:face:10~2", rim_at(-1.)).is_err());
        // The pin fitted the torus's rims, so the points it saved on them lie off the exact rim:
        // case 13's lie 3.3e-6 mm off the torus, past the 1e-6 mm a saved sphere point may be off
        // its exact circle (on this 34.6 mm body, 3.46e-6 mm). Here the point is moved 3.3e-6 mm
        // out along the tube's normal at it, (x, y, 0)/rho scaled by (rho - 12)/5 plus z/5 in z.
        let off = |p: Vec3, by: f64| {
            let rho = (p.x * p.x + p.y * p.y).sqrt();
            let n = Vec3::new(p.x / rho * (rho - 12.) / 5., p.y / rho * (rho - 12.) / 5., p.z / 5.);
            p + n * by
        };
        for by in [3.3e-6, 1e-5] {
            let hit = locate_edge(body, "F1:+x#[F1:+z]|F2:face:10~2", off(rim, by)).unwrap_or_else(|e| panic!("{by}: {e}"));
            assert!(edges.names[hit.edge].starts_with("F1:+x#[F1:+z]|F2:side"), "{by}: {}", edges.names[hit.edge]);
            assert!(locate_edge(body, "F1:+x#[F1:+z]|F2:face:10~2", off(rim_at(-1.), by)).is_err(), "{by}");
        }
    }

    #[test]
    fn old_torus_numbers_find_the_pieces_a_join_split_the_torus_side_into() {
        use crate::Model;
        // As in case 13: a sphere (r 10 at the centre) joined into the groove splits the torus's
        // side into an upper and a lower band. The pin saved the rims of those bands, picked at
        // the points below, as `…|F2:face:10#2~2` and `…|F2:face:10#1~2`.
        let mut doc = torus_groove(&[]);
        doc.add_feature(FeatureKind::Sphere { center: crate::point_expr(Vec3::ZERO), radius: "10".into(), operation: Operation::Join }, None)
            .unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let body = &st.bodies[0];
        let faces = naming::face_names(body);
        assert_eq!(faces.iter().filter(|n| strip_piece(n) == "F2:side").count(), 2, "two bands: {faces:?}");
        let edges = edge_name_index(body);
        for (old, side, plane) in [("F1:+x#[F1:+z]|F2:face:10#2~2", 1., "F1:+x#[F1:+z]|"), ("F1:+x#[F1:-z]|F2:face:10#1~2", -1., "F1:+x#[F1:-z]|")] {
            let hit = locate_edge(body, old, rim_at(side)).unwrap_or_else(|e| panic!("`{old}`: {e}"));
            let found = &edges.names[hit.edge];
            assert!(found.starts_with(plane) && found.contains("F2:side"), "`{old}`: {found}");
            assert!(hit.on_point && !hit.verified);
            // The other band's rim point is not on this edge.
            assert!(locate_edge(body, old, rim_at(-side)).is_err(), "`{old}`");
        }
        // A face pick on the upper band by its old piece name: the torus point at tube angle 120
        // degrees from its outer equator (rho 9.5, z = 5 sin 120 = 4.33, above the junction circle
        // at z 4.0908; 9.5^2 + 4.33^2 = 109 > 10^2, outside the sphere), at y = 3.
        // cos 120 = -1/2, sin 120 = sqrt(3)/2.
        let (rho, z) = (12_f64 - 5. / 2., 5. * 3_f64.sqrt() / 2.);
        let upper = Vec3::new((rho * rho - 9.).sqrt(), 3., z);
        let hit = locate_face(&st, "F2:face:10#2", upper).unwrap();
        assert_eq!(strip_piece(&faces[hit.face]), "F2:side");
        assert!(hit.on_point && !hit.verified);
    }

    /// User case 27's body: a torus (major 10, minor 9 about z) made as a body of its own, with a
    /// sphere r 10 at the origin joined. The two meet in two valley circles at rho 5.95 (=
    /// (10^2 - 9^2 + 10^2) / 20), z = +-sqrt(10^2 - 5.95^2) = +-8.037257, which split the torus's face
    /// into a lower and an upper piece. `more` are features given as JSON with their saved edge name.
    fn case_27_body(more: &[(&str, serde_json::Value)]) -> (crate::Document, crate::Model) {
        use crate::{Document, Model, point_expr};
        let mut doc = Document::default();
        let torus = FeatureKind::Torus { center: point_expr(Vec3::ZERO), major: "10".into(), minor: "9".into(), operation: Operation::NewBody };
        doc.add_feature(torus, None).unwrap();
        doc.add_feature(FeatureKind::Sphere { center: point_expr(Vec3::ZERO), radius: "10".into(), operation: Operation::Join }, None).unwrap();
        for (name, kind) in more {
            let id = doc.add_feature(serde_json::from_value(kind.clone()).unwrap(), None).unwrap();
            doc.feature_mut(id).unwrap().edge_names = vec![(*name).to_string()];
        }
        let mut model = Model::new();
        model.evaluate(&doc);
        (doc, model)
    }

    /// A valley point at x = -5.95, y = 0, on the upper (`side` 1) or lower (-1) circle.
    fn valley(side: f64) -> Vec3 {
        Vec3::new(-5.95, 0., side * (100_f64 - 5.95 * 5.95).sqrt())
    }

    #[test]
    fn a_torus_made_as_its_own_body_keeps_the_names_its_faces_were_saved_with() {
        // APP-6 (user case 27). A torus made as a body of its own was always one face, `F1:face:0`,
        // whatever the kernel's order, and everything made from it since is named after that name
        // (`F3:blend(F1:face:0#2|F2:side#2)`). It keeps it as the face's own name, its role `side`
        // as a synonym, so the names r37 saved still find their edges exactly.
        let (_, model) = case_27_body(&[]);
        let st = model.state();
        let body = &st.bodies[0];
        let mut faces: Vec<String> = naming::face_names(body).iter().cloned().collect();
        faces.sort();
        // scx's torus is one face, as r37 named it; the pin split it in two at its seam, and the
        // design's names are the pin's pieces (`F1:face:0#1` below, `#2` above).
        assert_eq!(faces, ["F1:face:0", "F2:side#1", "F2:side#2"], "the names r37 gave");
        let edges = edge_name_index(body);
        for (name, side, now) in [("F1:face:0#2|F2:side#2", 1., "F1:face:0|F2:side#2"), ("F1:face:0#1|F2:side#1", -1., "F1:face:0|F2:side#1")] {
            let hit = locate_edge(body, name, valley(side)).unwrap_or_else(|e| panic!("`{name}`: {e}"));
            assert_eq!(edges.names[hit.edge], now, "`{name}`");
            assert!(hit.on_point && !hit.verified, "`{name}`: found under its saved point");
        }
        // The name decision 104 gave at first (round 38 before this) finds the same face.
        // On the torus outside the sphere, at tube angle cos 0.6 / sin 0.8 (rho 15.4, z 7.2).
        let p = Vec3::new(-10. - 9. * 0.6, 0., 9. * 0.8);
        let by_place = locate_face(&st, "F1:face:0#2", p).unwrap();
        assert_eq!(naming::face_names(body)[by_place.face], "F1:face:0");
        assert_eq!(locate_face(&st, "F1:side", p).map(|h| h.face), Some(by_place.face), "its role finds it too");
    }

    #[test]
    fn the_case_27_valley_blends_build_by_their_saved_names_and_a_blend_named_after_them_too() {
        use solidcraft_kernel::measure;
        // Case 27's Chamfer1 (1 mm, upper valley) and Fillet1 (r 2, lower valley), picked by the names
        // r37 saved. The body is a solid of revolution: by Green's theorem over its meridian section
        // (user-cases/case_27_torus_shell/bin/expect.py, the chamfer's distance measured along each
        // face, D59) it is 16625.157135 mm^3 (the straight-line setback would give 16625.170493).
        let chamfer = serde_json::json!({"type": "chamfer", "edges": [[-5.95, 0.0, valley(1.).z]], "distance": "1"});
        let fillet = serde_json::json!({"type": "fillet", "edges": [[-5.95, 0.0, valley(-1.).z]], "radius": "2", "overflow": "keep_edges"});
        let saved = [("F1:face:0#2|F2:side#2", chamfer), ("F1:face:0#1|F2:side#1", fillet)];
        let (doc, model) = case_27_body(&saved);
        for f in &doc.features[2..] {
            let r = model.result(f.id).unwrap();
            assert!(r.error.is_none() && r.warning.is_none(), "{}: {:?} {:?}", f.name, r.error, r.warning);
        }
        let st = model.state();
        let v = measure(&st.bodies[0].body).unwrap().volume;
        assert!((v - 16625.157135).abs() < 1e-4, "{v}");
        // A name built from theirs, as Fillet2's are: the edge between the torus's face and the
        // chamfer's. (The names case 27 saved for these, on the pin's pieces, `F1:face:0#2|F3:blend(
        // F1:face:0#2|F2:side#2)`, did not resolve on r37 either; Fillet2 said "reselect it" there.)
        let names = naming::face_names(&st.bodies[0]);
        let blend = names.iter().find(|n| n.starts_with("F3:blend(")).unwrap_or_else(|| panic!("{names:?}"));
        let wrapped = format!("F1:face:0|{blend}");
        let edges = edge_name_index(&st.bodies[0]);
        let i = edges.names.iter().position(|n| *n == wrapped).unwrap_or_else(|| panic!("{wrapped}: {:?}", edges.names));
        let hit = locate_edge(&st.bodies[0], &wrapped, LookupEdges::of(&st.bodies[0]).middle(i).unwrap()).unwrap();
        assert_eq!(hit.edge, i, "{wrapped}: found by its name");
        assert!(hit.on_point, "{wrapped}: its middle is on it");
        // Not exact, and rightly: the sphere's two caps are pieces of one face, numbered by place
        // (`F2:side#1`, `#2`: unverified), so the edge the chamfer was built on is unverified, its
        // face `F3:blend(..)` is as exact as that edge, and an edge is exact only when both its faces
        // are. The CLIs say the same: "found by geometry, not exactly".
        let fs = LookupEdges::of(&st.bodies[0])
            .faces_of(i)
            .map(|fs| fs.iter().map(|f| (names[*f as usize].clone(), naming::face_name_exact(&st.bodies[0], *f as usize))).collect::<Vec<_>>());
        assert!(!hit.verified, "{wrapped}: {fs:?}");
        assert!(fs.as_ref().is_some_and(|fs| fs.iter().any(|(n, exact)| n.starts_with("F3:blend(") && !exact)), "{fs:?}");
        let round =
            serde_json::json!({"type": "fillet", "edges": [[hit.point.x, hit.point.y, hit.point.z]], "radius": "0.5", "overflow": "keep_edges"});
        let (doc, model) = case_27_body(&[saved[0].clone(), saved[1].clone(), (wrapped.as_str(), round)]);
        let r = model.result(doc.features.last().unwrap().id).unwrap();
        assert!(r.error.is_none() && r.warning.is_none(), "{:?} {:?}", r.error, r.warning);
        // The edge is concave (the chamfer meets the torus in a valley), so the round adds material:
        // in the meridian section, the region between the chamfer line, the torus's tube circle and
        // the ball of r 0.5 tangent to both (centre 0.5 off the line, 9.5 from the tube's centre)
        // turns about z into 0.037859049 mm^3 (Green's theorem, 2 pi * int rho dA;
        // user-cases/case_27_torus_shell/bin/round_on_chamfer.py): 16625.194994 in all.
        let after = measure(&model.state().bodies[0].body).unwrap().volume;
        assert!((after - (16625.157135 + 0.037859049)).abs() < 1e-4, "{after}");
    }

    #[test]
    fn a_round_saved_on_an_old_torus_number_builds_as_the_same_round_picked_now() {
        use crate::Model;
        let rim = rim_at(1.);
        let round = serde_json::json!({"type": "fillet", "edges": [[rim.x, rim.y, rim.z]], "radius": "1"});
        // The round as the pin saved it, and as this build names the same edge.
        let build = |name: &str| {
            let doc = torus_groove(&[(name, round.clone())]);
            let mut model = Model::new();
            model.evaluate(&doc);
            let id = doc.features.last().unwrap().id;
            let r = model.result(id).unwrap();
            assert!(r.error.is_none() && r.warning.is_none(), "`{name}`: {:?} {:?}", r.error, r.warning);
            let st = model.state();
            (
                solidcraft_kernel::measure(&st.bodies[0].body).unwrap().volume,
                st.bodies[0].body.face_count(),
                edge_name_index(&st.bodies[0]).names.clone(),
            )
        };
        let (old, old_faces, _) = build("F1:+x#[F1:+z]|F2:face:10~2");
        let plain = torus_groove(&[]);
        let mut model = Model::new();
        model.evaluate(&plain);
        let st = model.state();
        let body = &st.bodies[0];
        let now = edge_name_index(body).names[locate_edge(body, "F1:+x#[F1:+z]|F2:face:10~2", rim).unwrap().edge].clone();
        let (new, new_faces, _) = build(&now);
        assert_eq!((old.to_bits(), old_faces), (new.to_bits(), new_faces), "the old name rounds the edge the new one does");
        // The round took material: it is a real round, not the groove left as it was.
        assert!(old < solidcraft_kernel::measure(&body.body).unwrap().volume);
    }

    #[test]
    fn a_saved_point_within_reach_of_the_exact_rim_is_on_the_edge_wherever_the_display_polyline_runs() {
        use crate::{Document, Model, dir_expr, point_expr};
        // A flat disc: its top rim is a circle of radius 50 at z = 2, which the display mesh draws
        // as chords standing inside the circle by up to the display tolerance.
        let mut doc = Document::default();
        let disc = FeatureKind::Cylinder {
            base: point_expr(Vec3::ZERO),
            axis: dir_expr(Vec3::Z),
            radius: "50".into(),
            height: "2".into(),
            operation: Operation::NewBody,
            references: Vec::new(),
        };
        doc.add_feature(disc, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let body = &st.bodies[0];
        let names = edge_name_index(body);
        let rim = |n: &String| n.contains(":top") && n.contains(":side");
        let [i] = names.names.iter().enumerate().filter(|(_, n)| rim(n)).map(|(i, _)| i).collect::<Vec<_>>()[..] else {
            panic!("the top rim should be one edge: {:?}", names.names)
        };
        let name = names.names[i].clone();
        let reach = pick_reach(body);
        let top = Vec3::new(0., 0., 2.);
        // The chord of the rim's display polyline that stands furthest inside the circle (by `sag`),
        // and the outward direction through its middle.
        let m = body.mesh();
        let (sag, out) = m.edges[i]
            .windows(2)
            .filter_map(|w| {
                let mid = (w[0] + w[1]) * 0.5 - top;
                Some((50.0 - mid.len(), mid.normalized()?))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        // Outward from the circle over that chord's middle by the reach less half the sag: the
        // nearest point of the circle is straight in, so the point is that far off the exact rim,
        // within reach, and that far plus the sag off the polyline, past reach.
        let off = reach - sag / 2.0;
        let pick = top + out * (50.0 + off);
        let exact = solidcraft_kernel::edge_distance(&body.body, i, pick).unwrap().unwrap();
        assert!((exact - off).abs() < 1e-9 && exact < reach, "{exact} off the exact rim, {off} expected, reach {reach}");
        let polyline = m.edges[i].windows(2).map(|w| pick.dist_to_segment(w[0], w[1])).fold(f64::INFINITY, f64::min);
        assert!(polyline > reach, "the display polyline should stand past reach ({reach}) from the point: {polyline}");
        // The name keeps the saved point; a numbered one (the one of several pieces the rim was
        // once) finds the one edge left between its faces where the point still lies on it.
        for saved in [name.clone(), format!("{name}~1")] {
            let hit = locate_edge(body, &saved, pick).unwrap_or_else(|e| panic!("`{saved}`: {e}"));
            assert_eq!(hit.edge, i, "`{saved}`");
            assert!(hit.on_point, "`{saved}`: the point is within reach of the exact rim");
            assert_eq!(hit.point, pick, "`{saved}`");
        }
        // Twice the reach out, the point is off the rim however it is measured: the name finds
        // the rim's exact middle, the numbered one nothing.
        let far = top + out * (50.0 + 2.0 * reach);
        let hit = locate_edge(body, &name, far).unwrap();
        assert!(hit.edge == i && !hit.on_point);
        assert_eq!(Some(hit.point), solidcraft_kernel::edge_middle(&body.body, i).unwrap());
        assert!(locate_edge(body, &format!("{name}~1"), far).is_err());
        // Inward over the same chord by the reach plus half the sag: past reach of the exact rim
        // (straight out is its nearest point), and the reach less half the sag from the chord,
        // within reach of the polyline. The exact rim decides: the point is off it.
        let inside = top + out * (50.0 - reach - sag / 2.0);
        let exact = solidcraft_kernel::edge_distance(&body.body, i, inside).unwrap().unwrap();
        assert!((exact - (reach + sag / 2.0)).abs() < 1e-9 && exact > reach, "{exact} off the exact rim, reach {reach}");
        let polyline = m.edges[i].windows(2).map(|w| inside.dist_to_segment(w[0], w[1])).fold(f64::INFINITY, f64::min);
        assert!(polyline < reach, "the display polyline should lie within reach ({reach}) of the point: {polyline}");
        let hit = locate_edge(body, &name, inside).unwrap();
        assert!(hit.edge == i && !hit.on_point, "`{name}`: the point is past reach of the exact rim");
        assert_eq!(Some(hit.point), solidcraft_kernel::edge_middle(&body.body, i).unwrap());
        assert!(locate_edge(body, &format!("{name}~1"), inside).is_err());
    }

    #[test]
    fn a_saved_point_on_a_seam_the_kernel_does_not_measure_is_on_it_by_its_display_polyline() {
        use crate::{Document, Model, dir_expr, point_expr};
        // A flat disc: its round side is one periodic face, closed along a straight seam.
        let mut doc = Document::default();
        let disc = FeatureKind::Cylinder {
            base: point_expr(Vec3::ZERO),
            axis: dir_expr(Vec3::Z),
            radius: "50".into(),
            height: "2".into(),
            operation: Operation::NewBody,
            references: Vec::new(),
        };
        doc.add_feature(disc, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let body = &st.bodies[0];
        let names = edge_name_index(body);
        let topology = body.body.topology();
        let m = body.mesh();
        let [i] = (0..topology.edge_count()).filter(|&i| topology.edge_faces(i).len() == 1).collect::<Vec<_>>()[..] else {
            panic!("the side should close along one seam: {:?}", names.names)
        };
        let name = names.names[i].clone();
        assert!(!name.is_empty(), "the seam has a name: {:?}", names.names);
        // A point on the seam's display polyline: the kernel's exact edge distance leaves a seam
        // out, so the polyline, which runs along the straight seam, measures it.
        let pick = edge_mid(&m.edges, i).unwrap();
        assert_eq!(solidcraft_kernel::edge_distance(&body.body, i, pick).unwrap(), None, "the kernel does not measure the seam `{name}`");
        let hit = locate_edge(body, &name, pick).unwrap_or_else(|e| panic!("`{name}`: {e}"));
        assert_eq!(hit.edge, i, "`{name}`");
        assert!(hit.on_point, "`{name}`: the point lies on the seam's polyline");
        assert_eq!(hit.point, pick, "`{name}`");
        // Twice the reach out from the axis, the point is off the seam: the name finds its middle.
        let out = Vec3::new(pick.x, pick.y, 0.).normalized().unwrap();
        let far = pick + out * (2.0 * pick_reach(body));
        let hit = locate_edge(body, &name, far).unwrap();
        assert!(hit.edge == i && !hit.on_point, "`{name}`: the point is past reach of the seam");
        assert_eq!(Some(hit.point), solidcraft_kernel::edge_middle(&body.body, i).unwrap());
    }

    #[test]
    fn a_numbered_edge_keeps_its_pick_and_a_stopped_lookup_finds_no_other() {
        // Test change (c28): main's body is held by a test backend whose exact distance query
        // fails. The port has one kernel and no such backend, so the box is scx's, whose query
        // answers; what the lookup gives is main's. A line's distance is exact arithmetic that
        // answers even when stopped, so a stopped lookup finds the picked edge or says it was
        // stopped, never another edge.
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let body = ModelBody::new("HeldBox".into(), solid, 1);
        let i = 0;
        let pick = edge_mid(&body.mesh().edges, i).unwrap();
        assert_eq!(body.body.topology().edge_faces(i).len(), 2);

        let name = &edge_name_index(&body).names[i];
        let numbered = format!("{name}~1");
        assert!(name.contains('|'), "{name}");
        assert!(edge_name_index(&body).find_exact(&numbered).is_none(), "{numbered}");
        let hit = locate_edge(&body, &numbered, pick).unwrap_or_else(|e| panic!("`{numbered}`: {e}"));
        assert_eq!(hit.edge, i);
        assert!(hit.on_point);
        assert_eq!(hit.point, pick);
        assert!(locate_edge(&body, &numbered, Vec3::new(100., 100., 100.)).is_err());

        let stop = solidcraft_kernel::Stop::new();
        stop.stop();
        stop.within(|| {
            for name in [name.as_str(), &numbered] {
                match locate_edge(&body, name, pick) {
                    Ok(hit) => assert!(hit.edge == i && hit.on_point && hit.point == pick, "{name}: {hit:?}"),
                    Err(error) => assert_eq!(error, "the operation failed: edge lookup cancelled", "{name}"),
                }
            }
        });
    }

    fn blend_named_box(old_form_on_body: bool) -> ModelBody {
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let mut body = ModelBody::new("BlendBox".into(), solid, 1);
        let blend = if old_form_on_body { "F5:blend:F2:side:l1|F2:top" } else { "F5:blend(F2:side:l1|F2:top)" };
        let faces = vec![blend.into(), "F2:side:l1".into(), "F2:side:l2".into(), "F2:side:l3".into(), "F2:side:l4".into(), "F2:top".into()];
        body.names = NameCell::known(Arc::new(faces));
        body
    }

    /// Three sheets on the x axis, x from 0 to 100, stitched on one edge: `F5:face:0` to `:2`.
    fn tee() -> ModelBody {
        sheets_on_the_x_axis(&[(Vec3::new(0., -1., 0.), 40.), (Vec3::Y, 40.), (Vec3::Z, 22.)])
    }

    fn sheets_on_the_x_axis(each: &[(Vec3, f64)]) -> ModelBody {
        use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2};
        let sheet = |y: Vec3, wide: f64| {
            let plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y };
            let corners = [Vec2::new(0., 0.), Vec2::new(100., 0.), Vec2::new(100., wide), Vec2::new(0., wide)];
            solidcraft_kernel::patch_region(&plane, &Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }).unwrap()
        };
        let sheets: Vec<_> = each.iter().map(|(y, wide)| sheet(*y, *wide)).collect();
        let stitched = solidcraft_kernel::stitch(&sheets.iter().collect::<Vec<_>>(), 0.0).unwrap();
        let mut body = ModelBody::new("Mid".into(), stitched, 5);
        body.names = NameCell::known(Arc::new((0..each.len()).map(|k| format!("F5:face:{k}")).collect()));
        body
    }

    fn one_body(b: ModelBody) -> ModelState {
        let mut st = ModelState::default();
        st.bodies.push(b);
        st
    }

    /// The three sheets of [`tee`] renumbered since a pick was saved: the saved point says which sheet
    /// was meant, whichever number the name has.
    #[test]
    fn a_numbered_sheet_of_a_shared_edge_is_the_one_its_saved_point_lies_on() {
        // A number is no exact history.
        let mut body = tee();
        let mut names = Names::given(naming::face_names(&body));
        names.info.iter_mut().for_each(|i| i.verified = false);
        body.names = NameCell::shared(Arc::new(names));
        let (left, right, rib) = (Vec3::new(50., -20., 0.), Vec3::new(50., 20., 0.), Vec3::new(50., 0., 11.));
        let at = |p: Vec3| crate::appearance::face_index_at(&body, p).unwrap();
        let st = one_body(body.clone());
        for name in ["F5:face:0", "F5:face:1", "F5:face:2"] {
            for p in [left, right, rib] {
                for hit in [locate_face(&st, name, p), locate_face_on_body(&st, Some("Mid"), name, p), locate_on(&body, name, p)] {
                    let hit = hit.unwrap_or_else(|| panic!("`{name}` at {p}"));
                    assert!(hit.face == at(p) && hit.on_point, "`{name}` at {p}: {hit:?}");
                }
            }
            // On the edge the three share the point says nothing: asked for again.
            assert!(locate_face(&st, name, Vec3::new(50., 0., 0.)).is_none(), "{name}");
            // On no face of the body: it changed since. The number is all there is, and the hit says so.
            let moved = locate_face(&st, name, Vec3::new(50., 0., 300.)).unwrap();
            assert!(!moved.on_point && moved.note(name).is_some(), "{moved:?}");
            assert_eq!(moved.face, locate_one(&st, None, name).unwrap().face, "{name}");
        }
        // A face's colour follows its point too.
        for p in [left, right, rib] {
            let look = serde_json::from_value(serde_json::json!({"name": "Red", "color": [255, 0, 0]})).unwrap();
            let mut doc = crate::Document::default();
            doc.appearances.faces.push(crate::appearance::FaceLook {
                body: "Mid".into(),
                point: p,
                look,
                name: Some("F5:face:0".into()),
                strict_name: false,
                certificate: None,
            });
            assert_eq!(doc.face_colors(&body).iter().map(|(f, _)| *f).collect::<Vec<_>>(), [at(p)], "{p}");
        }
    }

    /// A sheet of such a body can face the other way than when a sketch was drawn on it: the sketch keeps
    /// its own side. On a body without a shared edge a face that turned asks for the pick again.
    #[test]
    fn a_sketch_on_a_numbered_sheet_of_a_shared_edge_keeps_its_side() {
        use solidcraft_kernel::api::Plane;
        let on = |st: &ModelState, at: Vec3, x: Vec3, y: Vec3| crate::eval::face_plane(st, &Plane { origin: at, x, y }, at, Some("F5:face:0"));
        let st = one_body(tee());
        let (right, rib) = (Vec3::new(50., 20., 0.), Vec3::new(50., 0., 11.));
        for (at, x, y) in [(right, Vec3::X, Vec3::Y), (right, Vec3::Y, Vec3::X), (rib, Vec3::X, Vec3::Z), (rib, Vec3::Z, Vec3::X)] {
            let (plane, _) = on(&st, at, x, y).unwrap_or_else(|e| panic!("{at} {x} {y}: {e}"));
            assert!(plane.origin.dist(at) < 1e-9 && (plane.x, plane.y) == (x, y), "{plane:?}");
        }
        assert!(on(&st, right, Vec3::Y, Vec3::Z).is_err(), "a plane square to the sheet is not its plane");
        let two = one_body(sheets_on_the_x_axis(&[(Vec3::Y, 40.), (Vec3::Z, 22.)]));
        let kept = [(Vec3::X, Vec3::Y), (Vec3::Y, Vec3::X)].map(|(x, y)| on(&two, right, x, y).is_ok());
        assert_eq!(kept.iter().filter(|k| **k).count(), 1, "one side only: {kept:?}");
    }

    /// Only the sheets the same feature numbered stand for each other, a copy's among the copy's: a
    /// point on any other face of the body asks for the pick again.
    #[test]
    fn a_numbered_sheet_is_never_another_features_face() {
        let mut body = tee();
        let rib = crate::appearance::face_index_at(&body, Vec3::new(50., 0., 11.)).unwrap();
        for other in ["F6:face:7", "F5:top", "F5:face:3@F9.1"] {
            let names = (0..3).map(|k| if k == rib { other.to_string() } else { format!("F5:face:{k}") });
            body.names = NameCell::known(Arc::new(names.collect()));
            let named = format!("F5:face:{}", (rib + 1) % 3);
            let hit = locate_face(&one_body(body.clone()), &named, Vec3::new(50., 0., 11.));
            assert!(hit.is_none(), "`{other}`: {hit:?}");
        }
    }

    /// Where no three sheets share an edge the numbers are read as they were: two sheets stitched on
    /// one edge, and the pick off its face.
    #[test]
    fn a_numbered_face_of_a_body_without_a_shared_edge_keeps_its_number() {
        let body = sheets_on_the_x_axis(&[(Vec3::new(0., -1., 0.), 40.), (Vec3::Z, 22.)]);
        let middles = [0, 1].map(|f| body.body.face_tight_centre(f).unwrap().unwrap());
        let st = one_body(body);
        let hit = locate_face(&st, "F5:face:0", middles[1]).unwrap();
        assert!(hit.face == 0 && !hit.on_point, "{hit:?}");
        assert!(locate_face(&st, "F5:face:0", middles[0]).unwrap().on_point);
    }

    /// scx PF6623: a blend saved by solidcore on both edges that lay on the line of the three sheets,
    /// one between two of them and one of the third alone, has one pick of the edge they share. A
    /// saved point on a free edge of a sheet still means that edge.
    #[test]
    fn a_blend_saved_on_both_old_edges_of_a_shared_edge_keeps_one_pick() {
        let body = tee();
        let shared = (0..body.body.edge_count()).find(|&e| body.body.topology().edge_faces(e).len() == 3).unwrap();
        let (a, b, top) = (Vec3::new(30., 0., 0.), Vec3::new(60., 0., 0.), Vec3::new(50., 0., 22.));
        let (pair, alone) = ("F5:face:0|F5:face:1", "F5:face:2~2");
        for (name, near) in [(pair, a), (alone, b)] {
            assert_eq!(locate_edge(&body, name, near).unwrap().edge, shared, "{name}");
        }
        // Moved since, the point says nothing: the pair's two faces still share one edge only.
        assert_eq!(locate_edge(&body, pair, Vec3::new(30., 0., 500.)).unwrap().edge, shared);
        let mut doc = crate::Document::default();
        let kind = serde_json::json!({"type": "fillet", "edges": [a, b, top], "radius": "2", "body": "Mid"});
        let id = doc.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.edge_names = vec![pair.into(), alone.into(), "F5:face:0~3".into()];
        let f = f.clone();
        let edges = [a, b, top].map(crate::Position);
        let got = crate::eval::blend_edges_on(&doc, &body, &f, &edges, &[0, 1, 2], false, false, false).unwrap();
        assert_eq!(got.points.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 2], "{:?}", got.points);
        assert!((got.points[1].1.z - 22.).abs() < 1e-9, "the rib's top: {:?}", got.points);
    }

    #[test]
    fn a_numbered_piece_that_kept_its_rank_is_found_by_rank_not_by_the_saved_point() {
        use crate::history_names::FaceInfo;
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let mut body = ModelBody::new("Block".into(), solid, 1);
        let faces = body.body.faces(0.01).unwrap();
        let mut names = Names::default();
        names.info.resize(faces.len(), FaceInfo::default());
        let names_of_faces = Arc::make_mut(&mut names.faces);
        names_of_faces.resize(faces.len(), String::new());
        for face in &faces {
            let normal = face.plane_normal.unwrap();
            let (name, bounds) = if normal.z > 0.9 || normal.x > 0.9 {
                let rank = if normal.z > 0.9 { 1 } else { 2 };
                (format!("F3:side:l4#[F3:start]#{rank}"), vec!["F1:side".to_string(), "F3:start".to_string()])
            } else if normal.x < -0.9 {
                ("F1:side".to_string(), Vec::new())
            } else {
                continue;
            };
            names_of_faces[face.index] = name;
            names.info[face.index] = FaceInfo { bounds: bounds.into_iter().collect(), verified: true, ..FaceInfo::default() };
        }
        body.names = NameCell::saved(Arc::new(names), None);
        let saved = "F3:side:l4#[F1:side,F3:start]#1";
        let locate = |name: &str, p: Option<Vec3>| locate_in(std::iter::once((0, &body)), name, p).ok();
        // The stored rank is 1, but the original point is on what is now numbered 2: the rank,
        // not the point, names the piece, for an edit can move another piece to the point.
        let hit = locate(saved, Some(Vec3::new(10., 3., 2.))).expect("the piece of the stored rank");
        assert_eq!(naming::names(&body).faces[hit.face], "F3:side:l4#[F3:start]#1");
        assert!(locate(saved, None).is_none(), "no point stored: the pieces stay apart");
        assert!(locate("F3:side:l4#[F1:side,F3:start]#3", Some(Vec3::new(10., 3., 2.))).is_none(), "no piece of that rank");
        assert!(locate("F3:side:l4#[F1:side,F3:start]#1@F8.1", Some(Vec3::new(10., 3., 2.))).is_none(), "not a different instance");
        for bound in ["F9:side", "F2:-z"] {
            let name = format!("F3:side:l4#[{bound},F3:start]#1");
            assert!(locate(name.as_str(), Some(Vec3::new(10., 3., 2.))).is_none(), "a bound the piece never had: {bound}");
        }
    }

    #[test]
    fn a_bare_stem_matching_pieces_of_several_faces_asks_for_a_reselection() {
        use crate::history_names::FaceInfo;
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let mut body = ModelBody::new("Block".into(), solid, 1);
        let faces = body.body.faces(0.01).unwrap();
        let mut names = Names::default();
        names.info.resize(faces.len(), FaceInfo::default());
        let names_of_faces = Arc::make_mut(&mut names.faces);
        names_of_faces.resize(faces.len(), String::new());
        for face in &faces {
            let normal = face.plane_normal.unwrap();
            let (name, bounds) = if normal.z > 0.9 {
                ("F1:side#[F5:side:l1]".to_string(), vec!["F5:side:l1".to_string()])
            } else if normal.x > 0.9 {
                ("F1:side#[F5:side:l2]".to_string(), vec!["F5:side:l2".to_string()])
            } else if normal.x < -0.9 {
                ("F5:side:l1".to_string(), Vec::new())
            } else if normal.z < -0.9 {
                ("F5:side:l2".to_string(), Vec::new())
            } else {
                continue;
            };
            names_of_faces[face.index] = name;
            names.info[face.index] = FaceInfo { bounds: bounds.into_iter().collect(), verified: true, ..FaceInfo::default() };
        }
        body.names = NameCell::saved(Arc::new(names), None);
        let locate = |name: &str, p: Option<Vec3>| locate_in(std::iter::once((0, &body)), name, p).ok();
        // The pieces of one stem can be pieces of several faces (each copy of a source ends on
        // the same stop face), so a stored point — which an edit can move onto another copy's
        // piece — cannot say which face a bare stem meant. A name saved after that asks for a
        // reselection, however many pieces the stored point lies on.
        for p in [Some(Vec3::new(10., 3., 2.)), Some(Vec3::new(5., 3., 4.)), Some(Vec3::new(10., 3., 4.)), Some(Vec3::new(-10., 0., 0.)), None] {
            assert!(locate("F1:side", p).is_none(), "the pieces stay apart: {p:?}");
        }
        // A name saved the plain way (before any copy split the face) still means the one piece
        // its stored point lies on: the face the build that saved it picked there. A point on
        // no piece, or on the edge two pieces share, still asks.
        let _plain = plain_face_names(true);
        let hit = locate("F1:side", Some(Vec3::new(10., 3., 2.))).expect("the piece at the saved point");
        assert_eq!(naming::names(&body).faces[hit.face], "F1:side#[F5:side:l2]");
        let hit = locate("F1:side", Some(Vec3::new(5., 3., 4.))).expect("the piece at the saved point");
        assert_eq!(naming::names(&body).faces[hit.face], "F1:side#[F5:side:l1]");
        for p in [Some(Vec3::new(10., 3., 4.)), Some(Vec3::new(-10., 0., 0.)), None] {
            assert!(locate("F1:side", p).is_none(), "no piece or two pieces still ask: {p:?}");
        }
    }

    /// #10998: the axis of a round face kept by its name comes from the names and the exact faces. One
    /// body with the name has it wherever the point is now; of two, the one the point lies on, or the
    /// one named. No body is meshed for it, so a face the display mesh leaves out is found too.
    #[test]
    fn a_measured_face_is_found_by_its_name_without_the_display_mesh() {
        use crate::construct::{GeoRef, measured_axis};
        use solidcraft_kernel::{FaceSurface, face_surface};
        let pin = |name: &str, x: f64| {
            let solid = solidcraft_kernel::cylinder(Vec3::new(x, 0.0, 0.0), Vec3::Z, 5.0, 20.0).unwrap();
            let faces = (0..solid.face_count()).map(|k| format!("F1:face:{k}")).collect();
            let mut body = ModelBody::new(name.into(), solid, 1);
            body.names = NameCell::known(Arc::new(faces));
            body
        };
        let one = ModelState::default().with_bodies(vec![pin("Pin", 0.0)]);
        let two = ModelState::default().with_bodies(vec![pin("Pin", 0.0), pin("Pin (Pin:2)", 10.005)]);
        let solid = &one.bodies[0].body;
        let wall = (0..solid.face_count()).find(|&k| matches!(face_surface(solid, k), Some(FaceSurface::Cylinder { .. }))).unwrap();
        let doc = crate::Document::new("Pins");
        for (st, on, at, x) in [
            (&one, None, 5.0, 0.0),
            (&one, None, 50.0, 0.0),
            (&two, None, 5.0, 0.0),
            (&two, None, 5.005, 10.005),
            (&two, Some("Pin (Pin:2)"), 5.0, 10.005),
        ] {
            let body = on.map(|on: &str| crate::BodyName(on.into()));
            let pick = GeoRef::Face { at: Vec3::new(at, 0.0, 10.0), name: Some(format!("F1:face:{wall}")), body };
            let (origin, _) = measured_axis(&doc, st, &pick).unwrap();
            assert!((origin.x - x).abs() < 1e-9, "{on:?} at {at}: {origin}");
        }
        assert!(one.bodies.iter().chain(&two.bodies).all(|b| b.cached_mesh().is_none()), "a body was meshed");
    }

    /// #10998: a piece of a round face saved with the faces around it (`F5:side:l1`, `F5:side:l2`) is
    /// still that piece where an edit put another face in the place of one of them: its axis is found,
    /// without the display mesh, wherever the point is now. Where the body it was saved on is gone, or
    /// two placements have it, it is the one the point lies on and is nearest to. With neither of the
    /// two faces around it, a point off the face finds nothing.
    #[test]
    fn a_measured_face_is_found_by_the_faces_left_around_it_without_the_display_mesh() {
        use crate::construct::{GeoRef, measured_axis};
        use crate::history_names::FaceInfo;
        use solidcraft_kernel::{FaceSurface, face_surface};
        let pin = |name: &str, x: f64| {
            let solid = solidcraft_kernel::cylinder(Vec3::new(x, 0.0, 0.0), Vec3::Z, 5.0, 20.0).unwrap();
            let wall = (0..solid.face_count()).find(|&k| matches!(face_surface(&solid, k), Some(FaceSurface::Cylinder { .. }))).unwrap();
            let mut faces = Names::default();
            faces.faces = Arc::new(
                (0..solid.face_count()).map(|k| if k == wall { "F1:side#[F5:side:l1,F6:side:l1]".into() } else { format!("F1:face:{k}") }).collect(),
            );
            faces.info = (0..solid.face_count()).map(|_| FaceInfo { verified: true, ..FaceInfo::default() }).collect();
            faces.info[wall].bounds = ["F5:side:l1", "F6:side:l1"].map(String::from).into();
            let mut body = ModelBody::new(name.into(), solid, 1);
            body.names = NameCell::saved(Arc::new(faces), None);
            body
        };
        let one = ModelState::default().with_bodies(vec![pin("Pin", 7.0)]);
        let two = ModelState::default().with_bodies(vec![pin("Pin", 0.0), pin("Pin (Pin:2)", 10.005)]);
        let doc = crate::Document::new("Pins");
        let axis = |st: &ModelState, name: &str, x: f64, on: Option<&str>| {
            let body = on.map(|on| crate::BodyName(on.into()));
            measured_axis(&doc, st, &GeoRef::Face { at: Vec3::new(x, 0.0, 10.0), name: Some(name.into()), body })
        };
        let saved = "F1:side#[F5:side:l1,F5:side:l2]";
        for (st, x, on, want) in [
            (&one, 12.0, None, 7.0),
            (&one, 60.0, None, 7.0),
            (&one, 12.0, Some("Pin"), 7.0),
            (&one, 60.0, Some("Pin"), 7.0),
            (&one, 12.0, Some("Gone"), 7.0),
            (&two, 5.0, None, 0.0),
            (&two, 5.005, None, 10.005),
            (&two, 5.005, Some("Gone"), 10.005),
            (&two, 5.0, Some("Pin (Pin:2)"), 10.005),
        ] {
            let (origin, _) = axis(st, saved, x, on).unwrap();
            assert!((origin.x - want).abs() < 1e-9, "{on:?} at {x}: {origin}");
        }
        assert!(one.bodies.iter().chain(&two.bodies).all(|b| b.cached_mesh().is_none()), "a body was meshed");
        assert!(axis(&one, saved, 60.0, Some("Gone")).is_err(), "the face of another body, off the point");
        let others = "F1:side#[F8:side:l1,F8:side:l2]";
        assert!(axis(&one, others, 60.0, None).is_err());
        // The point says which pin only while the pin it was saved on is there: moved away, it is refused,
        // not read as the other pin.
        let far = ModelState::default().with_bodies(vec![pin("Pin", 0.0), pin("Pin (Pin:2)", 100.0)]);
        for (x, on, want) in [(5.0, None, 0.0), (105.0, Some("Pin (Pin:2)"), 100.0), (5.0, Some("Gone"), 0.0)] {
            let (origin, _) = axis(&far, others, x, on).unwrap();
            assert!((origin.x - want).abs() < 1e-9, "{on:?} at {x}: {origin}");
        }
        assert!(axis(&far, others, 5.0, Some("Pin (Pin:2)")).is_err(), "the other pin");
    }

    /// #10998: a round wall saved as a numbered piece (`F1:side#1`) that is one face now is found on the
    /// placement the point lies on, whether another one is 0.005 mm or 90 mm away, or on the one named.
    #[test]
    fn a_measured_face_saved_as_a_numbered_piece_is_that_of_the_placement_picked() {
        use crate::construct::{GeoRef, measured_axis};
        use crate::history_names::FaceInfo;
        use solidcraft_kernel::{FaceSurface, face_surface};
        let pin = |name: &str, x: f64| {
            let solid = solidcraft_kernel::cylinder(Vec3::new(x, 0.0, 0.0), Vec3::Z, 5.0, 20.0).unwrap();
            let wall = (0..solid.face_count()).find(|&k| matches!(face_surface(&solid, k), Some(FaceSurface::Cylinder { .. }))).unwrap();
            let mut faces = Names::default();
            faces.faces = Arc::new((0..solid.face_count()).map(|k| if k == wall { "F1:side".into() } else { format!("F1:face:{k}") }).collect());
            faces.info = (0..solid.face_count()).map(|_| FaceInfo { verified: true, ..FaceInfo::default() }).collect();
            let mut body = ModelBody::new(name.into(), solid, 1);
            body.names = NameCell::saved(Arc::new(faces), None);
            body
        };
        let doc = crate::Document::new("Pins");
        let axis = |second: f64, x: f64, on: Option<&str>| {
            let st = ModelState::default().with_bodies(vec![pin("Pin", 0.0), pin("Pin (Pin:2)", second)]);
            let body = on.map(|on| crate::BodyName(on.into()));
            measured_axis(&doc, &st, &GeoRef::Face { at: Vec3::new(x, 0.0, 10.0), name: Some("F1:side#1".into()), body })
        };
        for (second, x, on, want) in [
            (10.005, 5.0, None, 0.0),
            (10.005, 5.005, None, 10.005),
            (10.005, 5.0, Some("Pin (Pin:2)"), 10.005),
            (100.0, 5.0, None, 0.0),
            (100.0, 105.0, None, 100.0),
            (100.0, 105.0, Some("Gone"), 100.0),
        ] {
            let (origin, _) = axis(second, x, on).unwrap();
            assert!((origin.x - want).abs() < 1e-9, "{on:?} at {x} beside {second}: {origin}");
        }
        assert!(axis(100.0, 55.0, None).is_err(), "a point on neither");
        assert!(axis(100.0, 5.0, Some("Pin (Pin:2)")).is_err(), "the pin it was saved on was moved away from the point");
    }

    /// #10998: a plain pick takes the face the point is on, not one whose plane it lies in. The point is
    /// on the pin's wall and 0.01 mm outside the block, in the plane of the block's side y = 20.
    #[test]
    fn a_measured_face_pick_is_ranked_by_the_trimmed_faces() {
        use crate::construct::{GeoRef, measured_axis};
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(40.0, 20.0, 10.0)).unwrap();
        let pin = solidcraft_kernel::cylinder(Vec3::new(45.01, 20.0, 0.0), Vec3::Z, 5.0, 20.0).unwrap();
        let bodies = [ModelBody::new("Block".into(), block, 1), ModelBody::new("Pin".into(), pin, 2)];
        let doc = crate::Document::new("Block and pin");
        for order in [[0, 1], [1, 0]] {
            let st = ModelState::default().with_bodies(order.map(|i| bodies[i].clone()).into());
            let pick = GeoRef::Face { at: Vec3::new(40.01, 20.0, 5.0), name: None, body: None };
            let (origin, _) = measured_axis(&doc, &st, &pick).unwrap();
            assert!((origin.x - 45.01).abs() < 1e-9 && (origin.y - 20.0).abs() < 1e-9, "{order:?}: {origin}");
        }
    }

    #[test]
    fn body_edges_match_exact_incidence_independently_of_reference_mesh() {
        use crate::history_names::FaceInfo;
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let mut body = ModelBody::new("Block".into(), solid, 1);
        let mut faces = Names::default();
        faces.faces = Arc::new((0..6).map(|f| format!("F1:face:{f}")).collect());
        faces.info = (0..6).map(|_| FaceInfo { verified: true, ..FaceInfo::default() }).collect();
        body.names = NameCell::saved(Arc::new(faces), None);
        let mut named = BodyEdges::new(&body);
        // A box has 12 edges, each the intersection of exactly two of its six planes.
        // A reference tessellation omitting edge samples (and thus mesh incidence) must
        // still resolve all 12 exact edges, with the same names and verified status.
        // The old implementation loses all fallback matches after this mesh change.
        // Test change (c28): the port's lookup holds no mesh, only each edge's line and its exact
        // faces, so the lines are what is taken away.
        named.view = Arc::new(EdgeView { edges: Vec::new(), edge_faces: named.view.edge_faces.clone() });
        assert_eq!(named.view.edge_faces.len(), 12);
        for edge in 0..12 {
            let fs = body.body.topology().edge_faces(edge);
            assert_eq!(fs.len(), 2);
            let mut parts = fs.iter().map(|f| format!("F1:face:{f}")).collect::<Vec<_>>();
            parts.sort();
            assert_eq!(named.name(edge), Some(parts.join("|").as_str()));
            assert!(named.verified(edge));
            // Reverse the order to bypass the direct name index and exercise incidence.
            parts.reverse();
            assert!(matches!(named.matching(&parts.join("|")), Some(EdgeMatch::Edge(i)) if i == edge));
        }
    }

    #[test]
    fn inner_face_piece_numbers_are_normalized_without_changing_roles_or_edge_ties() {
        let saved = "F5:inner:F4:bottom|F5:inner:F4:side:c1#2";
        let whole = crate::persistent_name::EdgeName::parse("F5:inner(F4:bottom)|F5:inner(F4:side:c1)").unwrap();
        assert_eq!(without_face_ties(saved), Some(whole.clone()));
        assert_eq!(without_face_ties("F5:inner:F4:bottom|F5:inner:F4:side:c1#1"), Some(whole));
        assert_ne!(without_face_ties(saved), without_face_ties("F5:inner:F4:top|F5:inner:F4:side:c1#2"));
        assert_ne!(without_face_ties(saved), without_face_ties("F5:inner:F4:bottom|F5:inner:F4:side:c1#2~1"));
    }

    #[test]
    fn numbers_inside_a_blends_name_are_told_from_what_it_is_named_after() {
        let same = |a: &str, b: &str| {
            assert_eq!(same_but_for_numbers(a, b), same_but_for_numbers(b, a));
            same_but_for_numbers(a, b)
        };
        let wall = "F5:face:0|F6:blend(F5:face:0~2)";
        assert!(same(wall, "F5:face:0|F6:blend(F5:face:0~3)"));
        assert!(same(wall, "F5:face:0|F6:blend(F5:face:0)~4"));
        assert!(same("F7:side#[F6:blend(F5:face:0~2)]|F7:top", "F7:side#[F6:blend(F5:face:0~3)]|F7:top"));
        assert!(!same(wall, "F6:inner(F5:face:0)|F6:blend(F5:face:0~2)"), "the wall's other edge");
        assert!(!same(wall, "F5:face:0|F6:blend(F5:face:1~2)"), "another face's edge");
        assert!(!same(wall, "F5:face:0|F6:blend(F5:face:0~2)@F7.1"), "a copy");
        assert_eq!(without_face_ties(wall), crate::persistent_name::EdgeName::parse("F5:face:0|F6:blend(F5:face:0)").ok());
        assert_ne!(without_face_ties(wall), without_face_ties("F5:face:0|F6:blend(F5:face:0~2)~1"), "an edge's own number stays");
    }

    #[test]
    fn locate_edge_and_body_edges_hit_cache_and_preserve_old_form_and_retied_lookup() {
        let body = blend_named_box(false);
        let idx = edge_name_index(&body);
        let be = BodyEdges::new(&body);
        assert!(Arc::ptr_eq(&be.edges, &idx), "BodyEdges must share cached EdgeNameIndex");

        let (i, modern_name) = idx.names.iter().enumerate().find(|(_, n)| n.contains("F5:blend(F2:side:l1|F2:top)")).unwrap();
        assert_eq!(locate_edge(&body, modern_name, Vec3::ZERO).unwrap().edge, i);
        assert!(Arc::ptr_eq(&edge_name_index(&body), &idx));
        assert!(matches!(be.matching(modern_name), Some(EdgeMatch::Edge(hit)) if hit == i));

        // Older colon-nested query finds the same edge in O(1) via canonicalized lookup.
        let old_query = modern_name.replace("F5:blend(F2:side:l1|F2:top)", "F5:blend:F2:side:l1|F2:top");
        assert_ne!(old_query, *modern_name);
        assert_eq!(locate_edge(&body, &old_query, Vec3::ZERO).unwrap().edge, i);

        // A body whose stored face name itself uses the older form still matches modern queries.
        let legacy_body = blend_named_box(true);
        let legacy_idx = edge_name_index(&legacy_body);
        let (li, legacy_edge) = legacy_idx.names.iter().enumerate().find(|(_, n)| n.contains("F5:blend:F2:side:l1|F2:top")).unwrap();
        let modern_query = legacy_edge.replace("F5:blend:F2:side:l1|F2:top", "F5:blend(F2:side:l1|F2:top)");
        assert_eq!(locate_edge(&legacy_body, &modern_query, Vec3::ZERO).unwrap().edge, li);
        assert!(locate_edge(&body, "?F2:side:l1|F2:top", Vec3::ZERO).is_err());

        // `retied_edge` resolves an opposite tie-numbered cap edge using the cached EdgeNameIndex.
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let face_infos = solid.faces(0.01).unwrap();
        let mut names = vec![String::new(); face_infos.len()];
        let mut side = 1usize;
        for f in &face_infos {
            let n = f.plane_normal.unwrap();
            names[f.index] = if n.z > 0.9 {
                "F2:top#1".into()
            } else if n.z < -0.9 {
                "F2:top#2".into()
            } else {
                let s = format!("F2:side:l{side}");
                side += 1;
                s
            };
        }
        let mut retied_body = ModelBody::new("Retied".into(), solid, 1);
        retied_body.names = NameCell::known(Arc::new(names));
        let m = retied_body.edge_view();
        let ridx = edge_name_index(&retied_body);
        let e1 = ridx.names.iter().position(|n| n == "F2:side:l1|F2:top#1").unwrap();
        let e2 = ridx.names.iter().position(|n| n == "F2:side:l1|F2:top#2").unwrap();
        let mid2 = edge_mid(&m.edges, e2).unwrap();
        assert_eq!(retied_edge(&retied_body, &m, &ridx.names[e1], Some(e1), mid2), Some(e2));
        assert!(Arc::ptr_eq(&edge_name_index(&retied_body), &ridx));
    }

    #[test]
    fn a_whole_edge_recovers_every_piece_of_an_open_chain() {
        // Synthetic face names isolate the lookup rule: the top meets two adjacent side
        // faces named alike, giving two connected edges and two free ends.
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let mut body = ModelBody::new("Chain".into(), solid, 1);
        let faces = body.body.faces(0.01).unwrap();
        let mut names = vec![String::new(); faces.len()];
        for face in &faces {
            let n = face.plane_normal.unwrap();
            names[face.index] = if n.z > 0.9 {
                "F1:top".into()
            } else if n.x > 0.9 || n.y > 0.9 {
                "F2:side".into()
            } else {
                format!("F3:face:{}", face.index)
            };
        }
        body.names = NameCell::known(Arc::new(names));
        let name = "F1:top|F2:side";
        // The corner lies on both pieces, the interior pick on one, and the old pick
        // on neither after an edit moves the chain. Each still names the complete chain.
        for pick in [Vec3::new(10., 6., 4.), Vec3::new(10., 3., 4.), Vec3::new(62., 0., 10.)] {
            let hits = recover_split_edge(&body, name, pick).expect("the whole connected chain");
            assert_eq!(hits.len(), 2);
            assert_ne!(hits[0].edge, hits[1].edge);
            for hit in hits {
                assert!(solidcraft_kernel::edge_distance(&body.body, hit.edge, hit.point).unwrap().unwrap() < 1e-6);
            }
        }
        // At either free end only one chain piece is in reach, but unrelated box
        // edges also meet there. Each returned pick must select its own piece alone.
        for pick in [Vec3::new(10., 0., 4.), Vec3::new(0., 6., 4.)] {
            let hits = recover_split_edge(&body, name, pick).expect("the whole connected chain");
            assert_eq!(hits.len(), 2);
            for hit in hits {
                assert!(!hit.on_point);
                assert_ne!(hit.point, pick);
                assert!(solidcraft_kernel::edge_distance(&body.body, hit.edge, hit.point).unwrap().unwrap() < 1e-6);
                for other in 0..body.body.topology().edge_count() {
                    if other != hit.edge {
                        assert!(solidcraft_kernel::edge_distance(&body.body, other, hit.point).unwrap().unwrap() > pick_reach(&body));
                    }
                }
            }
        }
        assert!(recover_split_edge(&body, name, Vec3::new(f64::NAN, 0., 0.)).is_none());
        assert!(recover_split_edge(&body, "F1:top|F2:side~1", Vec3::new(10., 3., 4.)).is_none());
        // Two opposite top edges have the same face names but do not form one chain.
        let mut names = vec![String::new(); faces.len()];
        for face in &faces {
            let n = face.plane_normal.unwrap();
            names[face.index] = if n.z > 0.9 {
                "F1:top".into()
            } else if n.x.abs() > 0.9 {
                "F2:side".into()
            } else {
                format!("F3:face:{}", face.index)
            };
        }
        body.names = NameCell::known(Arc::new(names));
        assert!(recover_split_edge(&body, name, Vec3::new(10., 3., 4.)).is_none());
    }

    #[test]
    fn a_saved_edge_whose_face_was_cut_by_other_faces_recovers_the_chain_between_the_other_picks() {
        // hell.sc Fillet5 in plain values: the top met one side face, saved as qualified by a
        // face that is gone (`F2:side#[F9:gone]`). The side is now two faces told apart by
        // other faces (`#[F5:a]`, `#[F5:b]`), meeting the top in two edges joined at (10, 6, 4).
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let mut body = ModelBody::new("Stem".into(), solid, 1);
        let faces = body.body.faces(0.01).unwrap();
        let mut names = vec![String::new(); faces.len()];
        for face in &faces {
            let n = face.plane_normal.unwrap();
            names[face.index] = if n.z > 0.9 {
                "F1:top".into()
            } else if n.x > 0.9 {
                "F2:side#[F5:a]".into()
            } else if n.y > 0.9 {
                "F2:side#[F5:b]".into()
            } else {
                format!("F3:face:{}", face.index)
            };
        }
        body.names = NameCell::known(Arc::new(names.clone()));
        let name = "F1:top|F2:side#[F9:gone]";
        // The exact faces are gone, so the split-edge repair finds nothing.
        assert!(recover_split_edge(&body, name, Vec3::new(10., 3., 4.)).is_none());
        // On the chain: both pieces, the saved point on the one it lies on.
        let hits = recover_stem_chain(&body, name, Vec3::new(10., 3., 4.), &[]).expect("the chain under the pick");
        assert_eq!(hits.len(), 2);
        assert_ne!(hits[0].edge, hits[1].edge);
        for hit in &hits {
            assert!(solidcraft_kernel::edge_distance(&body.body, hit.edge, hit.point).unwrap().unwrap() < 1e-6);
        }
        // Off the chain and with no other picks, nothing says which chain it was.
        let far = Vec3::new(62., 0., 10.);
        assert!(recover_stem_chain(&body, name, far, &[]).is_none());
        // The feature's other picks end at the chain's free ends (10, 0, 4) and (0, 6, 4): the
        // top's edges with the two unnamed sides at y = 0 and x = 0.
        let topology = body.body.topology();
        let between = |want: &dyn Fn(Vec3) -> bool| {
            (0..topology.edge_count())
                .find(|&i| {
                    topology.edge_face_pair(i).is_some_and(|[p, q]| {
                        let normal = |k: u32| faces.iter().find(|f| f.index == k as usize).and_then(|f| f.plane_normal);
                        [p, q].iter().any(|&k| normal(k).is_some_and(|n| n.z > 0.9)) && [p, q].iter().any(|&k| normal(k).is_some_and(want))
                    })
                })
                .unwrap()
        };
        let taken = [between(&|n| n.y < -0.9), between(&|n| n.x < -0.9)];
        let hits = recover_stem_chain(&body, name, far, &taken).expect("the chain from the other picks' ends");
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|hit| !hit.on_point && !taken.contains(&hit.edge)));
        // One other pick ends at only one free end: not enough to tell the chain.
        assert!(recover_stem_chain(&body, name, far, &taken[..1]).is_none());
        // A name without a qualifier is read by the split-edge repair, not here.
        assert!(recover_stem_chain(&body, "F1:top|F2:side", Vec3::new(10., 3., 4.), &[]).is_none());
    }

    #[test]
    fn a_saved_edge_whose_face_is_whole_again_is_asked_for_again() {
        // The box of the test above, its side face now one face of the saved stem again: the
        // edge it met the top in is one piece, the whole edge, so the saved pick of part of an
        // edge is not widened to it (SolidCraft's naming contract: the edge is asked for again).
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let mut body = ModelBody::new("Stem".into(), solid, 1);
        let faces = body.body.faces(0.01).unwrap();
        let mut names = vec![String::new(); faces.len()];
        for face in &faces {
            let n = face.plane_normal.unwrap();
            names[face.index] = if n.z > 0.9 {
                "F1:top".into()
            } else if n.x > 0.9 {
                "F2:side#[F5:a]".into()
            } else {
                format!("F3:face:{}", face.index)
            };
        }
        body.names = NameCell::known(Arc::new(names));
        let name = "F1:top|F2:side#[F9:gone]";
        assert!(recover_split_edge(&body, name, Vec3::new(10., 3., 4.)).is_none());
        assert!(recover_stem_chain(&body, name, Vec3::new(10., 3., 4.), &[]).is_none());
    }

    #[test]
    fn a_branched_group_the_other_picks_reach_makes_the_stem_chain_ambiguous() {
        // The box of the test above, beside a square pyramid (base 40 x 40 about (100, 0), apex
        // (100, 0, 30)) whose x sides answer the saved name's face exactly (`F1:top`) and whose
        // y sides are of its other face's stem: its four apex edges are one group, branched at
        // the apex, ending at the four base corners. The box's chain between the other picks
        // answers alone; once another pick ends at two of the pyramid's corners, the branched
        // group could be the saved edge too, so nothing answers (a wrong pick is worse than none).
        use solidcraft_values::{Loop2, Plane, Vec2};
        let cube = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let plane = Plane { origin: Vec3::new(100., 0., 0.), x: Vec3::X, y: Vec3::Y };
        let square = Loop2::polygon(&[Vec2::new(-20., -20.), Vec2::new(20., -20.), Vec2::new(20., 20.), Vec2::new(-20., 20.)]);
        let pyramid = solidcraft_kernel::loft_to_point(&plane, &square, Vec3::new(100., 0., 30.)).unwrap();
        let solid = solidcraft_kernel::union_all(&[&cube, &pyramid]).unwrap();
        let mut body = ModelBody::new("Stem".into(), solid, 1);
        let faces = body.body.faces(0.01).unwrap();
        let mut names = vec![String::new(); faces.len()];
        for face in &faces {
            let (n, c) = (face.plane_normal.unwrap(), face.centroid);
            names[face.index] = if c.x < 50. && n.z > 0.9 {
                "F1:top".into()
            } else if c.x < 50. && n.x > 0.9 {
                "F2:side#[F5:a]".into()
            } else if c.x < 50. && n.y > 0.9 {
                "F2:side#[F5:b]".into()
            } else if c.x > 50. && n.z > 0.1 && n.x.abs() > 0.5 {
                "F1:top".into()
            } else if c.x > 50. && n.z > 0.1 && n.y.abs() > 0.5 {
                format!("F2:side#[F5:p{}]", face.index)
            } else {
                format!("F3:face:{}", face.index)
            };
        }
        body.names = NameCell::known(Arc::new(names));
        let name = "F1:top|F2:side#[F9:gone]";
        let topology = body.body.topology();
        let between = |a: &dyn Fn(&solidcraft_kernel::FaceInfo) -> bool, b: &dyn Fn(&solidcraft_kernel::FaceInfo) -> bool| {
            (0..topology.edge_count())
                .find(|&i| {
                    topology.edge_face_pair(i).is_some_and(|[p, q]| {
                        let info = |k: u32| faces.iter().find(|f| f.index == k as usize);
                        let (p, q) = (info(p), info(q));
                        p.zip(q).is_some_and(|(p, q)| (a(p) && b(q)) || (a(q) && b(p)))
                    })
                })
                .unwrap()
        };
        let n = |f: &solidcraft_kernel::FaceInfo| f.plane_normal.unwrap();
        let box_top = |f: &solidcraft_kernel::FaceInfo| f.centroid.x < 50. && n(f).z > 0.9;
        let box_low_y = |f: &solidcraft_kernel::FaceInfo| f.centroid.x < 50. && n(f).y < -0.9;
        let box_low_x = |f: &solidcraft_kernel::FaceInfo| f.centroid.x < 50. && n(f).x < -0.9;
        let base = |f: &solidcraft_kernel::FaceInfo| f.centroid.x > 50. && n(f).z < -0.9;
        let high_x = |f: &solidcraft_kernel::FaceInfo| f.centroid.x > 50. && n(f).z > 0.1 && n(f).x > 0.5;
        let far = Vec3::new(62., 0., 10.);
        let box_picks = [between(&box_top, &box_low_y), between(&box_top, &box_low_x)];
        let hits = recover_stem_chain(&body, name, far, &box_picks).expect("the box's chain alone");
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|hit| hit.point.x <= 10. + 1e-9));
        let with_pyramid = [box_picks[0], box_picks[1], between(&base, &high_x)];
        assert!(recover_stem_chain(&body, name, far, &with_pyramid).is_none());
    }

    #[test]
    fn locate_vertex_hits_cache_and_handles_old_form_and_errors() {
        let body = blend_named_box(false);
        let idx = vertex_name_index(&body);
        let (v, modern_name) = idx.names.iter().enumerate().find(|(_, n)| n.contains("F5:blend(F2:side:l1|F2:top)")).unwrap();
        assert_eq!(locate_vertex(&body, modern_name, Vec3::ZERO).unwrap().vertex, v);
        assert!(Arc::ptr_eq(&vertex_name_index(&body), &idx));

        let old_query = modern_name.replace("F5:blend(F2:side:l1|F2:top)", "F5:blend:F2:side:l1|F2:top");
        assert_eq!(locate_vertex(&body, &old_query, Vec3::ZERO).unwrap().vertex, v);

        let legacy_body = blend_named_box(true);
        let legacy_idx = vertex_name_index(&legacy_body);
        let (lv, legacy_vertex) = legacy_idx.names.iter().enumerate().find(|(_, n)| n.contains("F5:blend:F2:side:l1|F2:top")).unwrap();
        let modern_query = legacy_vertex.replace("F5:blend:F2:side:l1|F2:top", "F5:blend(F2:side:l1|F2:top)");
        assert_eq!(locate_vertex(&legacy_body, &modern_query, Vec3::ZERO).unwrap().vertex, lv);

        assert!(locate_vertex(&body, "", Vec3::ZERO).is_err());
        assert!(locate_vertex(&body, "?F2:side:l1|F2:top", Vec3::ZERO).is_err());

        let mesh_body = ModelBody::new(
            "Mesh".into(),
            solidcraft_kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]]).unwrap(),
            1,
        );
        assert!(locate_vertex(&mesh_body, modern_name, Vec3::ZERO).is_err());
    }

    /// A pick that no longer lies on its face comes back on the face clear of the face's exact
    /// edges (#33408): a pick in the bore of a ring, 1 mm in from the bore's rim, goes to the
    /// ring's top face straight across from it, the margin out from the rim, at every turn
    /// around the axis, for a ring along z and one turned off every axis. On the display mesh
    /// the rim was its chords, which the exact rim bulges past between their ends.
    #[test]
    fn a_pick_in_a_bore_comes_back_on_the_ring_face_clear_of_its_exact_rim() {
        use crate::{Document, Model, dir_expr, point_expr};
        use solidcraft_kernel::{Members, point_closest};
        // The ring's axis and two directions square to it and to each other.
        let third = 1.0 / 3.0;
        let frames = [(Vec3::Z, Vec3::X, Vec3::Y), (Vec3::new(1., 2., 2.) * third, Vec3::new(2., 1., -2.) * third, Vec3::new(-2., 2., -1.) * third)];
        for (axis, across, other) in frames {
            let cylinder = |base: Vec3, radius: &str, height: &str, operation| FeatureKind::Cylinder {
                base: point_expr(base),
                axis: dir_expr(axis),
                radius: radius.into(),
                height: height.into(),
                operation,
                references: Vec::new(),
            };
            let mut doc = Document::default();
            doc.add_feature(cylinder(Vec3::ZERO, "100", "10", Operation::NewBody), None).unwrap();
            doc.add_feature(cylinder(axis * -1.0, "70", "12", Operation::Cut), None).unwrap();
            let mut model = Model::new();
            model.evaluate(&doc);
            let st = model.state();
            let b = &st.bodies[0];
            let top = axis * 10.0;
            let face = b.body.face_at_point(top + across * 85.0).unwrap().unwrap();
            let topology = b.body.topology();
            let edges: Vec<usize> =
                (0..topology.edge_count()).filter(|&e| topology.edge_uses(e).is_some_and(|mut uses| uses.any(|u| u.face as usize == face))).collect();
            assert_eq!(edges.len(), 2, "the ring's top face is bounded by its outer rim and the bore's rim");
            // Four pick tolerances: the margin a face this wide keeps from its edges.
            let margin = 4.0 * (b.body.size() * 1e-3).max(1e-3);
            for k in 0..16 {
                let (sin, cos) = (std::f64::consts::TAU * f64::from(k) / 16.0).det_sin_cos();
                let out = across * cos + other * sin;
                let hit = FaceHit { body: 0, face, point: top + out * 70.0, verified: false, on_point: false };
                let q = hit.pick_point(&st, top + out * 69.0);
                assert_eq!(b.body.face_at_point(q).unwrap(), Some(face), "turn {k}/16: {q:?} picks the top face");
                let clear = point_closest(q, &b.body, Members::Edges(&edges)).unwrap().unwrap().distance;
                assert!(clear >= margin, "turn {k}/16: {q:?} is {clear} from the exact rim, less than the margin {margin}");
                // The face's nearest point that clear of the rim, to within a quarter of the margin.
                let want = top + out * (70.0 + margin);
                assert!(q.dist(want) <= margin / 4.0, "turn {k}/16: {q:?} is {} from {want:?}", q.dist(want));
            }
        }
    }

    /// #34786 keeps a colour on the numbered piece it was given to. A feature's pick is not a
    /// colour: it also has its saved point, so once an upstream edit takes its number away it is
    /// found as before.
    ///
    /// - A saved `Fillet` on the rim of `F2:side:c1#4` (4 pieces) still builds with 2 pieces left,
    ///   on the rim at its saved point. (The number alone fits both pieces, which meet end to end,
    ///   so the other one is rounded with it as one split edge. That is older than #34786 and not
    ///   checked here.) One that names the piece by its neighbours (`F2:side:c1#[...]`) rounds that
    ///   piece alone.
    /// - A saved `Sketch` on `F2:top#4` stays on its plane with a warning while the face is still
    ///   there, and refuses once the face moved too: two pieces are left to choose from.
    /// - Where one piece is left (`F2:top#1`), a pick of `F2:top#2` finds it. A colour does not.
    #[test]
    fn a_bare_numbered_piece_pick_is_found_by_its_point_and_a_colour_by_its_number() {
        use crate::history_names::FaceInfo;
        use crate::{Document, FacePick, Model, PlaneRef, Position, ProfileSel, SketchId};
        use solidcraft_kernel::{Members, point_closest};

        let make_split_sketch = |extra_line: bool| {
            let mut sk = solidcraft_sketch::Sketch::new();
            let p_left = sk.add_point(solidcraft_values::Vec2::new(-6.0, 0.0), None).unwrap();
            let p_right = sk.add_point(solidcraft_values::Vec2::new(6.0, 0.0), None).unwrap();
            sk.add_line_pts(p_left, p_right, None).unwrap();
            if extra_line {
                let p_mid = sk.add_point(solidcraft_values::Vec2::new(0.0, 0.0), None).unwrap();
                let p_top = sk.add_point(solidcraft_values::Vec2::new(0.0, 6.0), None).unwrap();
                sk.add_line_pts(p_mid, p_top, None).unwrap();
            }
            sk
        };

        // 1. Cylinder (r = 4, h = 20) split by a 2-line sketch into 3 pieces (`former` = #1..#3);
        //    removing the second line reduces it to 2 pieces (`#1`, `#2`) so `#3` disappears.
        let mut doc = Document::default();
        let mut sk = solidcraft_sketch::Sketch::new();
        sk.add_circle(solidcraft_values::Vec2::ZERO, 4.0, None, None).unwrap();
        let sk_id = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        let extent20 = serde_json::from_value(serde_json::json!({"distance": "20"})).unwrap();
        let ext_id = doc
            .add_feature(
                FeatureKind::Extrude {
                    thin: None,
                    sketch: SketchId(sk_id),
                    profiles: ProfileSel::All,
                    extent: extent20,
                    operation: Operation::NewBody,
                    targets: Vec::new(),
                    target_features: Vec::new(),
                },
                None,
            )
            .unwrap();
        let split_sk_id = doc
            .add_feature(
                FeatureKind::Sketch {
                    plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: crate::Expr::new("20") },
                    sketch: make_split_sketch(true),
                },
                None,
            )
            .unwrap();
        let split_id = doc
            .add_feature(
                FeatureKind::SplitFace {
                    faces: vec![FacePick(Vec3::new(4.0, 0.0, 10.0))],
                    body: Some("Body1".into()),
                    face_bodies: Vec::new(),
                    plane: PlaneRef::Origin { name: "XY".into() },
                    tool: None,
                    sketch: Some(SketchId(split_sk_id)),
                    loops: true,
                    wires: Vec::new(),
                    direction: None,
                    drawn_polylines: false,
                    whole_curves: false,
                    swept_through: false,
                },
                None,
            )
            .unwrap();

        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.result(split_id).and_then(|r| r.error.as_ref()).is_none(), "split: {:?}", model.result(split_id));
        let b3 = &model.state().bodies[0];
        let names3 = crate::naming::names(b3);
        let picked_top_face = b3.body.face_at_point(Vec3::new(0.0, 0.0, 20.0)).unwrap().unwrap();
        let picked_top_name = names3.faces[picked_top_face].clone();
        let side_prefix = format!("F{ext_id}:side:");

        // Find the 3rd split cylinder piece (`#3` bare former name) so editing `split_sk_id` to
        // 1 line genuinely eliminates `#3` while leaving 2 sibling pieces (`#1`, `#2`).
        let mut side_pieces: Vec<(usize, String, String)> = names3
            .faces
            .iter()
            .enumerate()
            .filter(|(_, n)| n.starts_with(&side_prefix))
            .filter_map(|(i, n)| Some((i, n.clone(), names3.info.get(i)?.former.clone()?)))
            .collect();
        assert_eq!(side_pieces.len(), 4, "expected 4 split cylinder pieces, got {side_pieces:?}");
        side_pieces.sort_by(|a, b| a.2.cmp(&b.2));
        let (last_face, last_live_name, last_bare_name) = side_pieces.pop().unwrap();
        assert!(last_bare_name.ends_with("#4"), "expected #4 bare former name: {last_bare_name}");
        assert!(!last_bare_name.contains("#["), "expected bare numbered name without qualifier: {last_bare_name}");

        let last_centre = crate::naming::face_centres(b3).unwrap()[last_face];
        let radial = Vec3::new(last_centre.x, last_centre.y, 0.0);
        let dir = radial * (1.0 / radial.len());
        let top_rim_pick = Vec3::new(4.0 * dir.x, 4.0 * dir.y, 20.0);
        let opposite_rim_pick = Vec3::new(-4.0 * dir.x, -4.0 * dir.y, 20.0);

        // 1a. Saved Fillet using the bare numbered piece name (`F2:side:c1#3|F2:top`):
        //     builds while the piece exists, and once the upstream edit leaves only 2 pieces
        //     (`#1`, `#2`) it still rounds the rim at its saved point.
        let bare_edge_name = format!("{last_bare_name}|{picked_top_name}");
        let mut bare_doc = doc.clone();
        let bare_fillet = bare_doc
            .add_feature(
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: vec![Position(top_rim_pick)],
                    radius: "0.5".into(),
                    body: None,
                    style: Default::default(),
                    fit: Default::default(),
                    corner: Default::default(),
                    corner_styles: Default::default(),
                    curved_end: crate::FilletEnd::NEW,
                    keeps_alone: false,
                    ends: crate::BlendEnd::NEW,
                    end_styles: Vec::new(),
                    setbacks: Vec::new(),
                    turn: Default::default(),
                    tangent_chain: false,
                    edge_radii: Vec::new(),
                    saved_radii: Vec::new(),
                    overflow: crate::FilletOverflow::RollPast,
                },
                None,
            )
            .unwrap();
        bare_doc.feature_mut(bare_fillet).unwrap().edge_names = vec![bare_edge_name.clone()];
        let mut bare_model = Model::new();
        bare_model.evaluate(&bare_doc);
        assert!(
            bare_model.result(bare_fillet).and_then(|r| r.error.as_ref()).is_none(),
            "bare numbered fillet must succeed while `{last_bare_name}` exists: {:?}",
            bare_model.result(bare_fillet)
        );
        // Upstream edit: remove the second split line so the cylinder has only 2 pieces (#1, #2).
        if let FeatureKind::Sketch { sketch, .. } = &mut bare_doc.feature_mut(split_sk_id).unwrap().kind {
            *sketch = make_split_sketch(false);
        }
        bare_model.evaluate(&bare_doc);
        assert!(
            bare_model.result(bare_fillet).and_then(|r| r.error.as_ref()).is_none(),
            "bare numbered fillet `{bare_edge_name}` must build at its saved point: {:?}",
            bare_model.result(bare_fillet)
        );
        let rounded = &bare_model.state().bodies[0];
        let all: Vec<usize> = (0..rounded.body.topology().face_count()).collect();
        let to_body = |p: Vec3| point_closest(p, &rounded.body, Members::Faces(&all)).unwrap().unwrap().distance;
        assert!(to_body(top_rim_pick) > 0.1, "the picked rim is rounded: {}", to_body(top_rim_pick));

        // 1b. Saved Fillet using the neighbour-qualified live name (`F2:side:c1#[...]|F2:top`):
        //     after the same upstream edit, `resuffixed_edge` recovers the intended rim at
        //     `top_rim_pick` (rounding ONLY that side, never the opposite sibling), and refuses
        //     when `near` is off all surviving rims.
        let qualified_edge_name = format!("{last_live_name}|{picked_top_name}");
        let qual_fillet = doc
            .add_feature(
                FeatureKind::Fillet {
                    faces: Vec::new(),
                    edges: vec![Position(top_rim_pick)],
                    radius: "0.5".into(),
                    body: None,
                    style: Default::default(),
                    fit: Default::default(),
                    corner: Default::default(),
                    corner_styles: Default::default(),
                    curved_end: crate::FilletEnd::NEW,
                    keeps_alone: false,
                    ends: crate::BlendEnd::NEW,
                    end_styles: Vec::new(),
                    setbacks: Vec::new(),
                    turn: Default::default(),
                    tangent_chain: false,
                    edge_radii: Vec::new(),
                    saved_radii: Vec::new(),
                    overflow: crate::FilletOverflow::RollPast,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(qual_fillet).unwrap().edge_names = vec![qualified_edge_name.clone()];
        model.evaluate(&doc);
        assert!(model.result(qual_fillet).and_then(|r| r.error.as_ref()).is_none(), "initial qualified fillet: {:?}", model.result(qual_fillet));
        if let FeatureKind::Sketch { sketch, .. } = &mut doc.feature_mut(split_sk_id).unwrap().kind {
            *sketch = make_split_sketch(false);
        }
        model.evaluate(&doc);
        assert!(
            model.result(qual_fillet).and_then(|r| r.error.as_ref()).is_none(),
            "qualified fillet must recover the intended edge at its saved point: {:?}",
            model.result(qual_fillet)
        );
        let after_renumber = &model.state().bodies[0];
        let all_faces: Vec<usize> = (0..after_renumber.body.topology().face_count()).collect();
        let dist_intended = point_closest(top_rim_pick, &after_renumber.body, Members::Faces(&all_faces)).unwrap().unwrap().distance;
        let dist_opposite = point_closest(opposite_rim_pick, &after_renumber.body, Members::Faces(&all_faces)).unwrap().unwrap().distance;
        assert!(dist_intended > 0.1, "intended rim must be filleted (dist={dist_intended})");
        assert!(dist_opposite < 1e-4, "opposite sibling rim must stay sharp (dist={dist_opposite})");

        let mut doc_two_pieces = doc.clone();
        doc_two_pieces.delete_feature(qual_fillet).unwrap();
        let mut m_split = Model::new();
        m_split.evaluate(&doc_two_pieces);
        let b2 = &m_split.state().bodies[0];
        let b2_side_count = crate::naming::names(b2).faces.iter().filter(|n| n.starts_with(&side_prefix)).count();
        assert_eq!(b2_side_count, 2, "expected 2 surviving cylinder pieces after upstream edit");
        let pieces = recover_split_edge(b2, &bare_edge_name, top_rim_pick).expect("the pieces left of the rim");
        assert_eq!(pieces.iter().filter(|hit| hit.on_point).count(), 1, "one of them is at the saved point: {pieces:?}");
        let hit = locate_edge(b2, &qualified_edge_name, top_rim_pick).expect("qualified edge recovers intended edge at saved point");
        assert!(hit.on_point, "recovered qualified edge must lie on the saved point");
        assert!(
            locate_edge(b2, &qualified_edge_name, Vec3::new(0.0, 0.0, 50.0)).is_err(),
            "qualified edge away from saved point must refuse, not silently jump to a sibling edge"
        );

        // 2. Saved Sketch feature on a bare numbered planar piece (`PlaneRef::Face` with
        //    `name: Some("F2:top#4")`, `anchor: None`): split a cylinder's planar top face with a
        //    2-line sketch into 4 quarters (all 4 share the same neighbour `F2:side:c1`, so their
        //    bare `former` names are `F2:top#1`..`#4`), verify the sketch resolves while `#4`
        //    exists, then remove the second split line so only 2 halves remain (`#4` is gone).
        //    The sketch must refuse rather than silently moving onto a surviving sibling piece.
        let mut sdoc = Document::default();
        let mut disc = solidcraft_sketch::Sketch::new();
        disc.add_circle(solidcraft_values::Vec2::ZERO, 5.0, None, None).unwrap();
        let r_sk = sdoc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: disc }, None).unwrap();
        let extent10 = serde_json::from_value(serde_json::json!({"distance": "10"})).unwrap();
        let r_ext = sdoc
            .add_feature(
                FeatureKind::Extrude {
                    thin: None,
                    sketch: SketchId(r_sk),
                    profiles: ProfileSel::All,
                    extent: extent10,
                    operation: Operation::NewBody,
                    targets: Vec::new(),
                    target_features: Vec::new(),
                },
                None,
            )
            .unwrap();
        let top_split_sk = sdoc
            .add_feature(
                FeatureKind::Sketch {
                    plane: PlaneRef::Offset { base: Box::new(PlaneRef::Origin { name: "XY".into() }), distance: crate::Expr::new("10") },
                    sketch: make_split_sketch(true),
                },
                None,
            )
            .unwrap();
        let top_split = sdoc
            .add_feature(
                FeatureKind::SplitFace {
                    faces: vec![FacePick(Vec3::new(0.0, 0.0, 10.0))],
                    body: Some("Body1".into()),
                    face_bodies: Vec::new(),
                    plane: PlaneRef::Origin { name: "XY".into() },
                    tool: None,
                    sketch: Some(SketchId(top_split_sk)),
                    loops: true,
                    wires: Vec::new(),
                    direction: None,
                    drawn_polylines: false,
                    whole_curves: false,
                    swept_through: false,
                },
                None,
            )
            .unwrap();
        let mut smodel = Model::new();
        smodel.evaluate(&sdoc);
        assert!(smodel.result(top_split).and_then(|r| r.error.as_ref()).is_none(), "top_split: {:?}", smodel.result(top_split));
        let box_body = &smodel.state().bodies[0];
        let box_names = crate::naming::names(box_body);
        let top_prefix = format!("F{r_ext}:top");
        let mut top_pieces: Vec<(usize, String)> = box_names
            .faces
            .iter()
            .enumerate()
            .filter(|(_, n)| n.starts_with(&top_prefix))
            .filter_map(|(i, _)| Some((i, box_names.info.get(i)?.former.clone()?)))
            .collect();
        assert_eq!(top_pieces.len(), 4, "expected 4 split top pieces, got {top_pieces:?}");
        top_pieces.sort_by(|a, b| a.1.cmp(&b.1));
        let (q_face, bare_top_name) = top_pieces.pop().unwrap();
        assert!(bare_top_name.ends_with("#4"), "expected #4 bare top former name: {bare_top_name}");
        let q_pt = crate::naming::face_centres(box_body).unwrap()[q_face];
        let q_plane = solidcraft_values::Plane::new(q_pt, Vec3::X, Vec3::Y).unwrap();
        let on_piece_sk = sdoc
            .add_feature(
                FeatureKind::Sketch {
                    plane: PlaneRef::Face { plane: q_plane, at: q_pt, name: Some(bare_top_name.clone()), anchor: None, centred: false },
                    sketch: solidcraft_sketch::Sketch::new(),
                },
                None,
            )
            .unwrap();
        smodel.evaluate(&sdoc);
        let sk_before = smodel.result(on_piece_sk).unwrap();
        assert!(sk_before.error.is_none(), "sketch on bare numbered planar piece `{bare_top_name}` must succeed while it exists: {sk_before:?}");
        assert!(sk_before.warning.is_none(), "exact match while `{bare_top_name}` exists should have no warning: {:?}", sk_before.warning);
        // Upstream edit 1: remove the second split line so only 2 top pieces remain (`#4` is gone)
        // at the same z = 10 plane. `locate_face` refuses to match sibling `#1`/`#2`, so
        // `face_plane` falls back to the saved plane with its explicit warning.
        if let FeatureKind::Sketch { sketch, .. } = &mut sdoc.feature_mut(top_split_sk).unwrap().kind {
            *sketch = make_split_sketch(false);
        }
        smodel.evaluate(&sdoc);
        let sk_same_plane = smodel.result(on_piece_sk).unwrap();
        assert!(sk_same_plane.error.is_none(), "coplanar fallback should keep sketch on exact saved plane: {sk_same_plane:?}");
        assert!(
            sk_same_plane.warning.as_deref().is_some_and(|w| w.contains("has a new name") && w.contains("stays on the same plane")),
            "expected same-plane fallback warning proving `{bare_top_name}` did not match a sibling: {:?}",
            sk_same_plane.warning
        );
        // Upstream edit 2: move the top face (height 10 -> 12) while `#4` is gone. Without a
        // same-plane witness, the sketch must refuse rather than attaching to a sibling piece.
        if let FeatureKind::Extrude { extent, .. } = &mut sdoc.feature_mut(r_ext).unwrap().kind {
            *extent = serde_json::from_value(serde_json::json!({"distance": "12"})).unwrap();
        }
        if let FeatureKind::Sketch { plane: PlaneRef::Offset { distance, .. }, .. } = &mut sdoc.feature_mut(top_split_sk).unwrap().kind {
            *distance = crate::Expr::new("12");
        }
        smodel.evaluate(&sdoc);
        let sk_err = smodel.result(on_piece_sk).and_then(|r| r.error.as_deref());
        assert!(
            sk_err.is_some(),
            "sketch on missing moved bare numbered planar piece `{bare_top_name}` must refuse rather than silently attaching to a sibling piece"
        );

        // 3. One piece left (`F2:top#1`): a pick of `F2:top#2` finds it, on a face or an edge. A
        //    colour given to `#2` is not drawn on it.
        let solid = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10., 6., 4.)).unwrap();
        let mut body = ModelBody::new("Block".into(), solid, 1);
        let faces = body.body.faces(0.01).unwrap();
        let mut names = Names::default();
        names.info.resize(faces.len(), FaceInfo::default());
        let nf = Arc::make_mut(&mut names.faces);
        nf.resize(faces.len(), String::new());
        let mut top_face = 0usize;
        for f in &faces {
            let n = f.plane_normal.unwrap();
            if n.z > 0.9 {
                nf[f.index] = "F2:top#1".to_string();
                names.info[f.index] = FaceInfo { verified: true, ..FaceInfo::default() };
                top_face = f.index;
            } else if n.x > 0.9 {
                nf[f.index] = "F2:side:l1".to_string();
                names.info[f.index] = FaceInfo { verified: true, ..FaceInfo::default() };
            }
        }
        body.names = NameCell::saved(Arc::new(names), None);
        let hit_exact = locate_in(std::iter::once((0, &body)), "F2:top#1", Some(Vec3::new(5., 3., 4.))).expect("exact #1 match");
        assert_eq!(hit_exact.face, top_face);
        let hit = locate_in(std::iter::once((0, &body)), "F2:top#2", Some(Vec3::new(5., 3., 4.))).expect("the one piece left");
        assert_eq!(hit.face, top_face);
        assert!(locate_edge(&body, "F2:side:l1|F2:top#1", Vec3::new(10., 3., 4.)).is_ok(), "exact #1 edge match");
        assert!(locate_edge(&body, "F2:side:l1|F2:top#2", Vec3::new(10., 3., 4.)).is_ok(), "the edge of the one piece left");
        assert!(face_has_name(&body, top_face, "F2:top#2") && !face_has_look(&body, top_face, "F2:top#2"));
        assert!(face_has_look(&body, top_face, "F2:top#1") && face_has_look(&body, top_face, "F2:top"));
        let names = naming::names(&body);
        let lookup = FaceNameLookup::new(&names);
        assert_eq!(lookup.matching_faces("F2:top#2", names.faces.len()), [top_face]);
        assert!(lookup.look_faces("F2:top#2", names.faces.len()).is_empty());
    }
}

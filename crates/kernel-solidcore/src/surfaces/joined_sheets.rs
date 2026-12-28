//! Sheets held to each other by a vertex alone, for an operation that takes only sheets joined by
//! edges (a round or a chamfer).
//!
//! An edge of a sheet joins at most two faces. Where three or more sheets meet at a line, two of
//! them share the edge there and every other has an edge of its own along it, held to the rest by
//! the line's two end vertices. They are one shell ([`Parts::shells`]) of several sheets
//! ([`Parts::sheets`]).
//!
//! [`apart`] sets aside the sheets held so that the operation does not touch, and gives each of the
//! others corners of its own. The kernel sews the whole body it is given again at a blend's end, and
//! a sheet beside the blend with an edge along another's could be sewn to it there, or stop the
//! blend, by the order the two come in. [`whole_again`] adds the sheets set aside again, and shares
//! again the corners the operation left at one point: where two sheets of the body before shared a
//! corner, what is left of the two shares every corner both have at one point. It reads which faces came
//! from which in the operation's history, and pairs no edges, so the edge two sheets share, and
//! which two, stays the operation's own. A solid, and a surface body whose sheets share no corner,
//! has nothing for either to do.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::close_points::{Within, joined_within};
use solidcore_record::brep::{self as b, Brep};

use super::{Canonical, Parts, index, join, root, unchecked_among};
use crate::body::Body;
use crate::history::{BodyHistory, EdgeProv, History};
use crate::{KernelError, Result};

fn reference(what: &str) -> KernelError {
    KernelError::Failed(format!("sheets joined at a corner: {what} reference"))
}

/// A body rebuilt with its faces and edges as they were, on other vertices: `faces[i]` and
/// `edges[i]` are the face and edge of the body before that its face and edge i are.
pub(crate) struct Rebuilt {
    pub body: Body,
    faces: Vec<usize>,
    edges: Vec<usize>,
}

impl Rebuilt {
    /// The record `c` as a body; `c`'s parts are the faces and edges of the body before, in order.
    /// Its regions are those `before` says, whose face `face` gives for a part ([`in_regions`]).
    fn of(c: Canonical, before: &Lying, face: impl Fn(usize) -> Option<usize>) -> Result<Rebuilt> {
        let c = in_regions(c, before, face)?;
        Ok(Rebuilt { body: c.body()?, faces: c.faces, edges: c.edges })
    }

    /// `h`, the history of the body before, as this body's; `None` where it does not cover it.
    pub fn history(&self, h: &History) -> Option<History> {
        let faces = self.faces.iter().map(|f| h.faces.get(*f).cloned()).collect::<Option<Vec<_>>>()?;
        let edges = self
            .edges
            .iter()
            .zip(crate::history::edge_faces(self.body.kernel_record()))
            .map(|(e, faces)| Some(EdgeProv { faces, origins: h.edges.get(*e)?.origins.clone() }))
            .collect::<Option<Vec<_>>>()?;
        Some(History { operands: h.operands, faces, edges })
    }

    /// `order`, SMLib's order of this body, as its order of the body before.
    pub fn order_before(&self, order: solidcraft_smlib::history::Order) -> solidcraft_smlib::history::Order {
        renumbered(order, &self.faces, &self.edges)
    }

    /// `order`, SMLib's order of the body before, as its order of this body.
    pub fn order_after(&self, order: solidcraft_smlib::history::Order) -> solidcraft_smlib::history::Order {
        renumbered(order, &inverse(&self.faces), &inverse(&self.edges))
    }
}

/// Where the faces of a record lie: the shell each face is in, and the regions that list the shells.
struct Lying {
    shell_of: Vec<Option<u32>>,
    regions: Vec<b::Region>,
}

impl Lying {
    fn of(r: &Brep) -> Lying {
        let mut shell_of: Vec<Option<u32>> = vec![None; r.faces.len()];
        for (s, shell) in (0..).zip(&r.shells) {
            for f in faces_of(shell) {
                if let Some(slot) = shell_of.get_mut(f) {
                    *slot = Some(s);
                }
            }
        }
        Lying { shell_of, regions: r.regions.clone() }
    }

    /// The region that lists the shell of face `f` first: of an open shell, the one it lies in.
    fn region_of(&self, f: usize) -> Option<usize> {
        let shell = self.shell_of.get(f).copied().flatten()?;
        self.regions.iter().position(|region| region.shells.contains(&shell))
    }

    /// The shells region `k` lists, each with whether it is the one round the region.
    fn sides(&self, k: usize) -> impl Iterator<Item = (u32, bool)> + '_ {
        // A bounded region's first shell is its outer one; the outside region has none.
        self.regions.get(k).into_iter().flat_map(|region| &region.shells).enumerate().map(move |(at, s)| (*s, k > 0 && at == 0))
    }

    /// The faces of `sheets` after these, its open shell i in the region `regions[i]`: in none where
    /// that is `None`. `first` is the number of shells here.
    fn with(mut self, first: u32, sheets: &Brep, regions: &[Option<usize>]) -> Lying {
        self.shell_of.extend(Lying::of(sheets).shell_of.into_iter().map(|s| s.map(|s| first + s)));
        for (s, region) in (first..).zip(regions) {
            if let Some(region) = region.and_then(|k| self.regions.get_mut(k)) {
                region.shells.push(s);
            }
        }
        self
    }
}

/// The region of `now` that region `region` of `was` became, `h` being the history of `now`'s faces
/// over those of `was`. The outside stays the outside. Any other is known by its shells: a shell of
/// `now` with a face made from one of a shell of `was` is what became of that shell, however an
/// operation changed it, and the region is the one that lists it on the same side (round the region,
/// or in it). So neither the order of the regions nor a point in them matters. `None` where no shell
/// of the region is left, or where they are not all in one region any more.
fn region_after(region: usize, was: &Lying, now: &Lying, h: &History) -> Option<usize> {
    if region == 0 {
        return Some(0);
    }
    // Each shell before with each shell made from it.
    let mut became: BTreeSet<(u32, u32)> = BTreeSet::new();
    for (shell, prov) in now.shell_of.iter().zip(&h.faces) {
        for origin in &prov.origins {
            if let crate::history::FaceOrigin::Face { face, .. } = origin
                && let (Some(before), Some(after)) = (was.shell_of.get(*face).copied().flatten(), *shell)
            {
                became.extend([(before, after)]);
            }
        }
    }
    let mut left: Option<BTreeSet<usize>> = None;
    for (before, round) in was.sides(region) {
        let here = |k: &usize| now.sides(*k).any(|(after, side)| side == round && became.contains(&(before, after)));
        let found: BTreeSet<usize> = (0..now.regions.len()).filter(here).collect();
        // A shell that is gone, or was set aside, says nothing.
        if !found.is_empty() {
            left = Some(left.map_or_else(|| found.clone(), |left| left.intersection(&found).copied().collect()));
        }
    }
    let left = left?;
    if left.len() == 1 { left.first().copied() } else { None }
}

/// `c` with the regions `before` has, where its faces lay: `face` gives the face there that a part
/// is. [`Parts::canonical`] sees faces alone, so it takes every closed shell to hold material and to
/// lie in the outside region. Here a closed shell encloses empty space where it did (a closed
/// surface), and every shell lies in the region it lay in (a cavity in its solid, a sheet in the
/// cavity). `c` as it is where the outer shell of a region is not one shell here. A shell that lies
/// in no region of `before` is refused: nothing says which space it belongs in.
fn in_regions(c: Canonical, before: &Lying, face: impl Fn(usize) -> Option<usize>) -> Result<Canonical> {
    // The shell of `before` that each shell here is, or is a part of.
    let was = |shell: &b::Shell| faces_of(shell).find_map(|f| before.shell_of.get(face(*c.faces.get(f)?)?).copied().flatten());
    let from: Vec<(u32, Option<u32>)> = (0..).zip(c.brep.shells.iter().map(was)).collect();
    if from.iter().any(|(_, s)| !s.is_some_and(|s| before.regions.iter().any(|region| region.shells.contains(&s)))) {
        return Err(KernelError::Failed(
            "the change was built, but it is not clear any more in which closed space of the body the sheets lie that it does not reach: \
             make the change first and stitch those sheets to the body after"
                .into(),
        ));
    }
    let mut regions: Vec<b::Region> = Vec::with_capacity(before.regions.len());
    for region in &before.regions {
        let mut shells: Vec<u32> = Vec::new();
        let mut inner = region.shells.as_slice();
        // A bounded region's first shell is its outer one.
        if !regions.is_empty()
            && let Some((outer, rest)) = region.shells.split_first()
        {
            shells.extend(from.iter().filter(|(_, s)| *s == Some(*outer)).map(|(k, _)| *k));
            if shells.len() != 1 {
                return Ok(c);
            }
            inner = rest;
        }
        shells.extend(from.iter().filter(|(_, s)| s.is_some_and(|s| inner.contains(&s))).map(|(k, _)| *k));
        regions.push(b::Region { shells, void: region.void });
    }
    if regions == c.brep.regions {
        return Ok(c);
    }
    let part = Brep { regions, ..c.brep }.canonical().map_err(|e| KernelError::Failed(format!("sheets joined at a corner: regions: {e}")))?;
    let at = |list: &[u32]| list.iter().map(|i| *i as usize).collect::<Vec<_>>();
    let (faces, edges) = (at(&part.faces), at(&part.edges));
    Ok(Canonical {
        unchecked: unchecked_among(&faces, &c.unchecked),
        faces: named(&faces, &c.faces, "a face")?,
        edges: named(&edges, &c.edges, "an edge")?,
        brep: part.brep,
    })
}

/// The faces of `shell`, by index.
fn faces_of(shell: &b::Shell) -> impl Iterator<Item = usize> + '_ {
    let faces = if let b::Shell::Faces { faces, .. } = shell { faces.as_slice() } else { &[] };
    faces.iter().map(|f| f.face as usize)
}

/// What `list` has at each of `at`, of `what`.
fn named(at: &[usize], list: &[usize], what: &str) -> Result<Vec<usize>> {
    at.iter().map(|i| list.get(*i).copied()).collect::<Option<Vec<_>>>().ok_or_else(|| reference(what))
}

/// Where each index is in `list`, a permutation.
fn inverse(list: &[usize]) -> Vec<usize> {
    let mut at: Vec<(usize, usize)> = list.iter().enumerate().map(|(i, k)| (*k, i)).collect();
    at.sort_unstable();
    at.into_iter().map(|(_, i)| i).collect()
}

/// `order` with the record's face f and edge e renumbered `faces[f]` and `edges[e]`.
fn renumbered(order: solidcraft_smlib::history::Order, faces: &[usize], edges: &[usize]) -> solidcraft_smlib::history::Order {
    // An empty list is the record's own order.
    let list = |order: Vec<usize>, to: &[usize]| {
        if order.is_empty() { to.to_vec() } else { order.into_iter().map(|i| to.get(i).copied().unwrap_or(i)).collect() }
    };
    let pieces = order
        .pieces
        .into_iter()
        .map(|p| {
            let mut of: Vec<usize> = p.faces.into_iter().map(|f| faces.get(f).copied().unwrap_or(f)).collect();
            of.sort_unstable();
            solidcraft_smlib::history::Piece { edge: p.edge, canonical: edges.get(p.canonical).copied().unwrap_or(p.canonical), faces: of }
        })
        .collect();
    solidcraft_smlib::history::Order { faces: list(order.faces, faces), edges: list(order.edges, edges), pieces }
}

/// Every face of `body`, on its own edges and vertices.
fn parts_of(body: &Body) -> Result<Parts> {
    let r = body.kernel_record();
    Parts::of_body(body, r, &(0..r.faces.len()).map(|f| (f, false)).collect::<Vec<_>>())
}

/// The sheets of a body an operation on its other sheets does not see ([`apart`]).
pub(crate) struct Aside {
    /// A record of the sheets.
    sheets: Canonical,
    /// The body's face each face of the record is; `sheets.edges` are the body's edges.
    faces: Vec<usize>,
}

impl Aside {
    /// `h`, the history over `body` of `out`, made from the body's other sheets, as that of `out`
    /// with these after it: their faces and edges as they were.
    pub fn after(&self, out: &Body, mut h: History, body: &Body) -> Result<History> {
        let own = History::identity(body);
        for f in &self.faces {
            h.faces.push(own.faces.get(*f).cloned().ok_or_else(|| reference("a face"))?);
        }
        let first = out.face_count();
        for (e, faces) in self.sheets.edges.iter().zip(crate::history::edge_faces(&self.sheets.brep)) {
            let origins = own.edges.get(*e).ok_or_else(|| reference("an edge"))?.origins.clone();
            h.edges.push(EdgeProv { faces: faces.into_iter().map(|f| first + f).collect(), origins });
        }
        Ok(h)
    }

    /// `out`, made from the other sheets of `body`, with these after it, sharing again the corners
    /// they shared ([`rejoined`]): `h`, the history of the two ([`Aside::after`]), says what became
    /// of them. A sheet that shares none any more lies in what became of the region of `body` it lay
    /// in ([`region_after`]).
    fn put_back(&self, out: &Body, h: &History, body: &Body) -> Result<(Rebuilt, History)> {
        let (parts, offsets) = Parts::joined(&[out.kernel_record(), &self.sheets.brep])?;
        let mut parts = parts.with_unchecked(&offsets, &[out.unchecked_faces(), self.sheets.unchecked.clone()]);
        share(&mut parts, &held_after(h, &[body]))?;
        // `out`'s faces come first, here and in the history.
        let (was, now) = (Lying::of(body.kernel_record()), Lying::of(out.kernel_record()));
        let lay = |shell: &b::Shell| was.region_of(*self.faces.get(faces_of(shell).next()?)?);
        let regions: Vec<Option<usize>> =
            self.sheets.brep.shells.iter().map(|shell| lay(shell).and_then(|region| region_after(region, &was, &now, h))).collect();
        let lying = now.with(index(out.kernel_record().shells.len())?, &self.sheets.brep, &regions);
        let rebuilt = Rebuilt::of(parts.canonical()?, &lying, Some)?;
        let h = rebuilt.history(h).ok_or_else(|| reference("a face's or an edge's history"))?;
        Ok((rebuilt, h))
    }
}

/// `body` as an operation on its edges `picked` takes it: of the sheets that a shared corner alone
/// holds to another, those with a picked edge are on corners of their own, and the others are set
/// aside. With no edge named, or none of a sheet, none is set aside. `None` where no sheet is held
/// so. The faces, edges and points are the body's. A body to be taken apart that also holds an edge
/// or a point of no face is refused ([`holds_loose_parts`]).
pub(crate) fn apart(body: &Body, picked: &[usize]) -> Result<Option<(Rebuilt, Option<Aside>)>> {
    let r = body.kernel_record();
    if !has_open_edge(r) {
        return Ok(None);
    }
    let mut parts = parts_of(body)?;
    let (sheets, shells) = (parts.sheets()?, parts.shells()?);
    if shells.len() == sheets.len() {
        return Ok(None);
    }
    if holds_loose_parts(r) {
        return Err(KernelError::Invalid(
            "not supported yet: a round or a chamfer of sheets that meet at a corner alone, in a body that also holds an edge or a point \
             that belongs to no face (the change would lose it): take that edge or point out of the body first"
                .into(),
        ));
    }
    let taken = |sheet: &&Vec<usize>| {
        sheet.iter().filter_map(|f| parts.faces.get(*f)).any(|(face, _)| Parts::uses_of(face).any(|e| picked.contains(&(e as usize))))
    };
    let held = |sheet: &&Vec<usize>| shells.iter().any(|shell| shell.len() > sheet.len() && sheet.first().is_some_and(|f| shell.contains(f)));
    let away: BTreeSet<usize> =
        if sheets.iter().any(|s| taken(&s)) { sheets.iter().filter(|s| !taken(s) && held(s)).flatten().copied().collect() } else { BTreeSet::new() };
    if away.is_empty() {
        return if own_corners(&mut parts)? { Ok(Some((Rebuilt::of(parts.canonical()?, &Lying::of(r), Some)?, None))) } else { Ok(None) };
    }
    let (away, kept): (Vec<usize>, Vec<usize>) = (0..r.faces.len()).partition(|f| away.contains(f));
    let of = |faces: &[usize]| Parts::of_body(body, r, &faces.iter().map(|f| (*f, false)).collect::<Vec<_>>());
    let mut parts = of(&kept)?;
    own_corners(&mut parts)?;
    let mut rebuilt = Rebuilt::of(parts.canonical()?, &Lying::of(r), |f| kept.get(f).copied())?;
    // A record made from the faces `kept` names them by their place there.
    rebuilt.faces = named(&rebuilt.faces, &kept, "a face")?;
    let sheets = of(&away)?.canonical()?;
    let faces = named(&sheets.faces, &away, "a face")?;
    Ok(Some((rebuilt, Some(Aside { sheets, faces }))))
}

/// Whether `r` holds an edge or a point that belongs to no face: a shell of edges alone, a shell
/// that is a point, or edges listed with a shell's faces. [`Parts`] are faces with the edges and
/// vertices they use, so a body made from them would be without it. The kernel's import of a body
/// refuses the same ones ([`solidcraft_smlib::import`]).
fn holds_loose_parts(r: &Brep) -> bool {
    r.shells.iter().any(|shell| match shell {
        b::Shell::Faces { wires, .. } => !wires.is_empty(),
        b::Shell::Wire { .. } | b::Shell::Vertex { .. } => true,
    })
}

/// Gives each sheet of `parts` that a shared corner alone holds to another corners of its own.
/// Whether any was.
fn own_corners(parts: &mut Parts) -> Result<bool> {
    let sheets = parts.sheets()?;
    // The first sheet at a vertex keeps it, every other sheet there takes a copy.
    let mut owner: Vec<Option<usize>> = vec![None; parts.vertices.len()];
    let mut copies: BTreeMap<(u32, usize), u32> = BTreeMap::new();
    let Parts { faces, edges, vertices, .. } = parts;
    let mut own = |v: &mut u32, sheet: usize| -> Result<()> {
        let kept = owner.get_mut(*v as usize).ok_or_else(|| reference("a vertex"))?;
        if *kept.get_or_insert(sheet) == sheet {
            return Ok(());
        }
        *v = match copies.get(&(*v, sheet)) {
            Some(copy) => *copy,
            None => {
                let copy = index(vertices.len())?;
                let corner = vertices.get(*v as usize).cloned().ok_or_else(|| reference("a vertex"))?;
                vertices.push(corner);
                copies.extend([((*v, sheet), copy)]);
                copy
            }
        };
        Ok(())
    };
    for (sheet, members) in sheets.iter().enumerate() {
        // An edge is one sheet's: the faces it joins are in one.
        let mut used: BTreeSet<u32> = BTreeSet::new();
        for f in members {
            let (face, _) = faces.get_mut(*f).ok_or_else(|| reference("a face"))?;
            used.extend(Parts::uses_of(face));
            for l in &mut face.loops {
                if let b::Loop::Vertex { vertex } = l {
                    own(vertex, sheet)?;
                }
            }
        }
        for e in used {
            for v in &mut edges.get_mut(e as usize).ok_or_else(|| reference("an edge"))?.vertices {
                own(v, sheet)?;
            }
        }
    }
    Ok(!copies.is_empty())
}

/// What a vertex alone held together in `operands`, by the faces that each fan there ([`held_corners`])
/// became in the body whose history over them is `h`.
fn held_after(h: &History, operands: &[&Body]) -> Vec<Vec<BTreeSet<usize>>> {
    let mut held: BTreeSet<(usize, Vec<BTreeSet<usize>>)> = BTreeSet::new();
    for (k, operand) in operands.iter().enumerate() {
        held.extend(held_corners(operand.kernel_record()).into_iter().map(|fans| (k, fans)));
    }
    if held.is_empty() {
        return Vec::new();
    }
    // The faces that each operand face became.
    let mut became: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (f, prov) in h.faces.iter().enumerate() {
        for origin in &prov.origins {
            if let crate::history::FaceOrigin::Face { operand, face } | crate::history::FaceOrigin::Offset { operand, face } = *origin {
                became.entry((operand, face)).or_default().push(f);
            }
        }
    }
    held.iter()
        .map(|(operand, fans)| {
            fans.iter().map(|faces| faces.iter().filter_map(|f| became.get(&(*operand, *f))).flatten().copied().collect()).collect()
        })
        .collect()
}

/// `out`, made from `operands` as its history `h` says, with the corners its sheets shared there
/// shared again: where a vertex alone held two sheets of an operand together, the pieces of the
/// two in `out` (their offsets too) share every corner that both have at one point, within the
/// corners' own tolerances. `None` where that joins nothing: every solid, and every surface body
/// made of sheets that shared no corner.
fn rejoin(out: &Body, h: &History, operands: &[&Body]) -> Result<Option<Rebuilt>> {
    let held = held_after(h, operands);
    if held.is_empty() || !has_open_edge(out.kernel_record()) {
        return Ok(None);
    }
    let mut parts = parts_of(out)?;
    if !share(&mut parts, &held)? {
        return Ok(None);
    }
    Rebuilt::of(parts.canonical()?, &Lying::of(out.kernel_record()), Some).map(Some)
}

/// Shares the corners of `parts` that sheets `held` to each other both have at one point, within
/// the corners' own tolerances: each of `held` is what a vertex held together, by the faces here of
/// each fan there. An edge as short as its corners' tolerances keeps its two ends. Which corners
/// are one point, and the tolerance of the one kept, is the kernel's
/// ([`cad_geom::close_points::joined_within`]). Whether that joined any.
fn share(parts: &mut Parts, held: &[Vec<BTreeSet<usize>>]) -> Result<bool> {
    // The corners of what each vertex held, each with the fan it is of.
    let mut sets: Vec<Vec<(usize, usize)>> = Vec::with_capacity(held.len());
    for fans in held {
        let mut corners: BTreeSet<(usize, usize)> = BTreeSet::new();
        for (fan, faces) in fans.iter().enumerate() {
            for f in faces {
                let (face, _) = parts.faces.get(*f).ok_or_else(|| reference("a face"))?;
                corners
                    .extend(face.loops.iter().filter_map(|l| if let b::Loop::Vertex { vertex } = l { Some((*vertex as usize, fan)) } else { None }));
                for e in Parts::uses_of(face) {
                    let edge = parts.edges.get(e as usize).ok_or_else(|| reference("an edge"))?;
                    corners.extend(edge.vertices.map(|v| (v as usize, fan)));
                }
            }
        }
        sets.push(corners.into_iter().collect());
    }
    let points: Vec<Within> = parts.vertices.iter().map(|v| Within { at: v.point, tolerance: v.tolerance }).collect();
    let ends: Vec<[usize; 2]> = parts.edges.iter().map(|e| e.vertices.map(|v| v as usize)).collect();
    let one = joined_within(&points, &sets, &ends);
    if one.iter().enumerate().all(|(v, (kept, _))| v == *kept) {
        return Ok(false);
    }
    let to = one.iter().map(|(kept, _)| index(*kept)).collect::<Result<Vec<u32>>>()?;
    for (vertex, (_, tolerance)) in parts.vertices.iter_mut().zip(&one) {
        vertex.tolerance = *tolerance;
    }
    let kept = |v: &mut u32| -> Result<()> {
        *v = to.get(*v as usize).copied().ok_or_else(|| reference("a vertex"))?;
        Ok(())
    };
    for v in parts.edges.iter_mut().flat_map(|e| e.vertices.iter_mut()) {
        kept(v)?;
    }
    for l in parts.faces.iter_mut().flat_map(|(f, _)| f.loops.iter_mut()) {
        if let b::Loop::Vertex { vertex } = l {
            kept(vertex)?;
        }
    }
    Ok(true)
}

/// `out` (its history over `operands` being `h`) with the corners its sheets shared shared again
/// (`rejoin`), its history, and what became of it where that made another record. `out`'s colour,
/// split lines and the like are the caller's to set, after this.
fn rejoined(out: Body, h: History, operands: &[&Body]) -> Result<(Body, History, Option<Rebuilt>)> {
    let Some(rebuilt) = rejoin(&out, &h, operands)? else { return Ok((out, h, None)) };
    let h = rebuilt.history(&h).ok_or_else(|| reference("a face's or an edge's history"))?;
    Ok((rebuilt.body.clone(), h, Some(rebuilt)))
}

/// `out`, what the operation `what` made of the sheets of `body` it was given, as one body again:
/// the sheets set `aside` put back, and the corners the sheets of `body` shared shared again. `h`
/// is the history of `out` with those sheets after it. Gives what became of `out` where that made
/// another record.
///
/// With no history nothing says which sheets still belong together. A body whose sheets were
/// `parted` ([`apart`]) is refused then: it would come back in pieces with nothing to say so.
pub(crate) fn whole_again(
    out: Body,
    h: Option<History>,
    (parted, aside): (bool, Option<&Aside>),
    body: &Body,
    what: &str,
) -> Result<(Body, Option<History>, Option<Rebuilt>)> {
    match (h, aside) {
        (Some(h), Some(aside)) => {
            let (joined, h) = aside.put_back(&out, &h, body)?;
            Ok((joined.body.clone(), Some(h), Some(joined)))
        }
        (Some(h), None) => rejoined(out, h, &[body]).map(|(out, h, rebuilt)| (out, Some(h), rebuilt)),
        (None, _) if parted => Err(KernelError::Failed(format!(
            "the {what} was built, but not which faces came from which, so the sheets that only touch at a corner could not be joined to it \
             again: make the {what} first and stitch those sheets to it after"
        ))),
        (None, _) => Ok((out, None, None)),
    }
}

/// Whether some edge of `r` bounds one face, once: the record of a sheet, not of solids.
fn has_open_edge(r: &Brep) -> bool {
    r.edges.iter().any(|e| e.uses.len() == 1)
}

/// The corners of `r` where a vertex alone holds sheets together: at each, its fans, a fan being
/// the faces round the vertex that edges ending there join. Fans with a face in common are one: a
/// face that touches itself at a point holds no other sheet there. A vertex of a closed part (every
/// edge of it used twice or more) holds nothing: that part is a shell of its own.
fn held_corners(r: &Brep) -> BTreeSet<Vec<BTreeSet<usize>>> {
    if !has_open_edge(r) {
        return BTreeSet::new();
    }
    // The faces that edges join, and which of those sets are open.
    let mut sheet: Vec<usize> = (0..r.faces.len()).collect();
    for e in &r.edges {
        for pair in e.uses.windows(2) {
            if let [u, v] = pair {
                join(&mut sheet, u.face as usize, v.face as usize);
            }
        }
    }
    let open: BTreeSet<usize> = r.edges.iter().filter_map(|e| if let [u] = e.uses.as_slice() { Some(u.face as usize) } else { None }).collect();
    let open: BTreeSet<usize> = open.into_iter().map(|f| root(&mut sheet, f)).collect();
    // Each end of each edge is a node (2 e + k: end k of edge e). A corner of a face joins the end
    // of a use to the start of the next use round its loop; the corners so joined are a fan. After
    // them each face is a node, for a loop that is a vertex alone.
    let mut fan: Vec<usize> = (0..2 * r.edges.len() + r.faces.len()).collect();
    let mut corners: Vec<(u32, usize, usize)> = Vec::new();
    for (f, face) in r.faces.iter().enumerate() {
        if !open.contains(&root(&mut sheet, f)) {
            continue;
        }
        for l in &face.loops {
            let edges = match l {
                b::Loop::Edges { edges } => edges,
                // The tip of a cone, say: a corner of this face alone.
                b::Loop::Vertex { vertex } => {
                    corners.extend([(*vertex, 2 * r.edges.len() + f, f)]);
                    continue;
                }
            };
            for (u, next) in edges.iter().zip(edges.iter().cycle().skip(1)) {
                let end = usize::from(u.forward);
                let (head, tail) = (2 * u.edge as usize + end, 2 * next.edge as usize + usize::from(!next.forward));
                join(&mut fan, head, tail);
                let vertex = r.edges.get(u.edge as usize).and_then(|e| e.vertices.get(end));
                corners.extend(vertex.map(|v| (*v, head, f)));
            }
        }
    }
    let mut at: BTreeMap<u32, BTreeMap<usize, BTreeSet<usize>>> = BTreeMap::new();
    for (v, node, f) in corners {
        at.entry(v).or_default().entry(root(&mut fan, node)).or_default().extend([f]);
    }
    at.into_values().filter(|fans| fans.len() > 1).map(|fans| disjoint(fans.into_values())).filter(|fans| fans.len() > 1).collect()
}

/// `sets` with those that share a member made one, in order.
fn disjoint(sets: impl Iterator<Item = BTreeSet<usize>>) -> Vec<BTreeSet<usize>> {
    let mut out: Vec<BTreeSet<usize>> = Vec::new();
    for set in sets {
        let (meet, mut rest): (Vec<_>, Vec<_>) = out.into_iter().partition(|s| !s.is_disjoint(&set));
        rest.push(meet.into_iter().fold(set, |mut all, s| {
            all.extend(s);
            all
        }));
        out = rest;
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
    use solidcraft_geom::prelude::*;

    use super::*;
    use crate::surfaces::{extrude_sheet, patch_region, reverse_faces, stitch};
    use crate::validation::{Validation, check_kept, validating};
    use crate::{ExtendLimit, ExtendMode, ExtendOptions, box_solid, extend_surface, measure};

    /// The tips of four walls 40 long from (0, 0), no two in line.
    const TIPS: [(f64, f64); 4] = [(40.0, 0.0), (0.0, 40.0), (-24.0, -32.0), (24.0, -32.0)];

    /// The middle of the line the walls end at.
    fn on_the_line() -> Vec3 {
        Vec3::new(0.0, 0.0, 10.0)
    }

    fn wall(from: (f64, f64), to: (f64, f64)) -> Body {
        let line = Seg2::Line { a: Vec2::new(from.0, from.1), b: Vec2::new(to.0, to.1) };
        extrude_sheet(&Plane::XY, &[vec![line]], 0.0, 20.0).unwrap()
    }

    /// The walls `picked` of [`TIPS`], 20 high, stitched in that order along the line they end at.
    fn star(picked: &[usize]) -> Body {
        let walls: Vec<Body> = picked.iter().map(|k| wall((0.0, 0.0), TIPS[*k])).collect();
        stitch(&walls.iter().collect::<Vec<_>>(), 0.0).unwrap()
    }

    /// The first two walls stitched, and the third stitched to them: the first two share the edge
    /// on the line, at a right angle.
    fn third_onto_a_corner() -> Body {
        stitch(&[&star(&[0, 1]), &wall((0.0, 0.0), TIPS[2])], 0.0).unwrap()
    }

    fn point(v: &b::Vertex) -> Vec3 {
        let [x, y, z] = v.point;
        Vec3::new(x, y, z)
    }

    fn square(x: f64, y: f64, size: f64) -> Body {
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|(a, b)| Vec2::new(x + a * size, y + b * size));
        patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }).unwrap()
    }

    /// (shells, faces, vertices) of the record.
    fn counts(b: &Body) -> (usize, usize, usize) {
        let r = b.record();
        (r.shells.len(), r.faces.len(), r.vertices.len())
    }

    fn holds(b: &Body, want: (usize, usize, usize), area: f64, what: &str) {
        assert_eq!(counts(b), want, "{what}: (shells, faces, vertices)");
        let got = measure(b).unwrap().area;
        assert!((got - area).abs() < 1e-6 * area, "{what}: area {got}, want {area}");
        // the check a feature's body passes at its end
        validating(Validation::EachFeature, || check_kept(b)).0.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(b.history().is_some(), "{what}: no history");
    }

    /// The cosine of the angle between each two walls that share an edge on the line.
    fn angles(b: &Body) -> Vec<f64> {
        let r = b.record();
        let away = |face: u32| {
            let ends = r.edges.iter().filter(|e| e.uses.iter().any(|u| u.face == face)).flat_map(|e| e.vertices);
            let ends = ends.map(|v| point(&r.vertices[v as usize])).map(|p| Vec3::new(p.x, p.y, 0.0));
            ends.max_by(|a, b| a.dot(*a).total_cmp(&b.dot(*b))).unwrap().normalized().unwrap()
        };
        r.edges.iter().filter(|e| e.uses.len() == 2).map(|e| away(e.uses[0].face).dot(away(e.uses[1].face))).collect()
    }

    /// What a round of 2 on the edge two walls 20 high share adds to their area, `cos` the cosine
    /// of the angle between them: each loses 2 / tan(angle / 2) of its length, and the round is an
    /// arc of pi less the angle at 2.
    fn round_adds(cos: f64) -> f64 {
        20.0 * (2.0 * (std::f64::consts::PI - cos.det_acos()) - 4.0 * ((1.0 + cos) / (1.0 - cos)).sqrt())
    }

    /// What a chamfer of 2 there adds: each wall loses 2 of its length, and the chamfer is
    /// 4 sin(angle / 2) wide.
    fn chamfer_adds(cos: f64) -> f64 {
        20.0 * (4.0 * ((1.0 - cos) / 2.0).sqrt() - 4.0)
    }

    /// What a Fillet of 2 on both walls adds there: the circle that touches each 2 from the line, its
    /// radius 2 tan(angle / 2), over a turn of pi less the angle, where each wall loses 2.
    fn two_distances_add(cos: f64) -> f64 {
        20.0 * (2.0 * ((1.0 - cos) / (1.0 + cos)).sqrt() * (std::f64::consts::PI - cos.det_acos()) - 4.0)
    }

    /// The edges of `b` with an end at `p` or running through it halfway, each with the number of
    /// faces it joins, in the body's order.
    fn through(b: &Body, p: Vec3) -> Vec<(usize, usize)> {
        let r = b.record();
        let end = |v: u32| point(&r.vertices[v as usize]);
        let on = |[a, z]: [u32; 2]| end(a).dist(p) < 1e-9 || end(z).dist(p) < 1e-9 || ((end(a) + end(z)) * 0.5).dist(p) < 1e-9;
        (0..).zip(&r.edges).filter(|(_, e)| on(e.vertices)).map(|(i, e)| (i, e.uses.len())).collect()
    }

    /// A blend takes the edge two walls share where another wall's open edge lies on it, or ends at
    /// the point picked with it. Everything else that picks an edge takes the first of them in the
    /// body: a bead, a T-spline's side, a path along edges, and Unstitch, which says that an open edge
    /// is open already.
    #[test]
    fn only_a_blend_passes_over_an_open_edge() {
        let (foot, line) = (Vec3::new(40.0, 0.0, 0.0), on_the_line());
        let row = |order: [usize; 3]| {
            let walls = [wall((0.0, 0.0), TIPS[0]), wall((0.0, 0.0), TIPS[1]), wall((40.0, 0.0), (40.0, 30.0))];
            stitch(&order.map(|k| &walls[k]), 0.0).unwrap()
        };
        let mut bodies: Vec<(Body, Vec3)> = vec![(row([2, 0, 1]), foot), (row([0, 1, 2]), foot)];
        for picked in [[0, 1, 2], [2, 0, 1], [1, 2, 0], [2, 1, 0]] {
            let star = star(&picked);
            // Half as long as the wall it starts from the tip of, and square to it.
            let (x, y) = TIPS[picked[0]];
            let tail = wall((x, y), (x - 0.5 * y, y + 0.5 * x));
            bodies.extend([(stitch(&[&star, &tail], 0.0).unwrap(), line), (stitch(&[&tail, &star], 0.0).unwrap(), line), (star, line)]);
        }
        let mut open_first = 0;
        for (k, (body, at)) in bodies.iter().enumerate() {
            let on = through(body, *at);
            let (first, faces) = on[0];
            let shared: Vec<usize> = on.iter().filter(|(_, faces)| *faces == 2).map(|(e, _)| *e).collect();
            assert!(on.len() > 1 && !shared.is_empty(), "body {k}: {on:?}");
            assert_eq!(crate::blend_edges(body, &[*at]).unwrap(), shared[..1], "body {k}: {on:?}");
            assert_eq!(crate::tangent_chain_edges(body, &[*at]).unwrap()[0], shared[0], "body {k}: {on:?}");
            assert_eq!(crate::picked_edges(body, &[*at]).unwrap(), [first], "body {k}: {on:?}");
            assert_eq!(crate::tangent_chain_edges_with_open(body, &[*at]).unwrap()[0], first, "body {k}: {on:?}");
            assert_eq!(crate::bead::edge_near(body, [at.x, at.y, at.z]).unwrap(), Some(first), "body {k}: {on:?}");
            if faces == 1 {
                open_first += 1;
                let said = crate::surfaces::unstitch_edges(body, &[*at]).unwrap_err().to_string();
                assert!(said.contains("it is open already"), "body {k}: {said}");
            }
        }
        // In the first body the fourth wall's open edge along the foot comes first.
        assert!(open_first > 0 && open_first < bodies.len(), "{open_first} of {} have an open edge first", bodies.len());
    }

    /// Fillet, the G2 round, the Fillet of two distances and Chamfer of 2 on the line of three and of four walls, 800 mm² each,
    /// whichever wall comes first in the body: as stitched, turned over, stitched again and with one
    /// wall made 5 longer (100 mm² more). Two walls that share the edge there take the round, and the
    /// others, which now touch neither, keep the line's two ends: a face and four vertices more, in
    /// two shells. The pick lies on the shared edge and on another wall's own alike.
    #[test]
    fn walls_on_a_line_are_rounded_there() {
        for picked in [vec![0, 1, 2], vec![2, 0, 1], vec![1, 2, 0], vec![2, 1, 0], vec![0, 1, 2, 3], vec![3, 1, 0, 2]] {
            let s = star(&picked);
            let (n, tip) = (picked.len(), TIPS[picked[0]]);
            let by_5 = ExtendOptions { mode: ExtendMode::Natural, limit: ExtendLimit::Distance(5.0), neighbours: true, angle: 0.0 };
            let longer = extend_surface(&s, &[Vec3::new(tip.0, tip.1, 10.0)], &by_5).unwrap();
            let made = [
                ("stitched", s.clone(), 0.0),
                ("turned over", reverse_faces(&s, &[]).unwrap(), 0.0),
                ("stitched again", stitch(&[&s], 0.0).unwrap(), 0.0),
                ("made longer", longer, 100.0),
            ];
            for (how, body, more) in made {
                let what = |op: &str| format!("walls {picked:?} {how}, {op}");
                let area = 800.0 * n as f64 + more;
                holds(&body, (1, n, 2 * n + 2), area, &what("before"));
                let angles = angles(&body);
                let rounded = (2, n + 1, 2 * n + 6);
                let near = |got: f64, adds: fn(f64) -> f64| angles.iter().any(|cos| (got - area - adds(*cos)).abs() < 1e-6 * area);
                for (op, out, adds) in [
                    ("fillet", crate::fillet(&body, &[on_the_line()], 2.0), round_adds as fn(f64) -> f64),
                    ("chamfer", crate::chamfer(&body, &[on_the_line()], 2.0), chamfer_adds),
                    ("two distances", crate::fillet_two_distances(&body, &[on_the_line()], [2.0, 2.0], false), two_distances_add),
                ] {
                    let out = out.unwrap_or_else(|e| panic!("{}: {e}", what(op)));
                    let got = measure(&out).unwrap().area;
                    assert!(near(got, adds), "{}: area {got}, cosines {angles:?}", what(op));
                    holds(&out, rounded, got, &what(op));
                }
                let smooth = crate::fillet_g2(&body, &[on_the_line()], 2.0).unwrap_or_else(|e| panic!("{}: {e}", what("G2")));
                assert_eq!(counts(&smooth), rounded, "{}", what("G2"));
            }
        }
    }

    /// A wall that touches the line on corners of its own, in a shell of its own (as a body saved
    /// before the walls were joined has it), goes into the blend with the pair that shares the edge.
    /// The Fillet of two distances is told which of the two edges there it is, where a point on the
    /// line is as near to both: a face and four vertices more, as [`two_distances_add`].
    #[test]
    fn a_wall_only_touching_the_line_does_not_hide_its_edge() {
        for picked in [[0, 1, 2], [2, 0, 1], [1, 2, 0], [2, 1, 0]] {
            let (body, _) = apart(&star(&picked), &[]).unwrap().unwrap();
            let body = body.body;
            assert_eq!(counts(&body), (2, 3, 10));
            let [cos] = angles(&body)[..] else { panic!("one shared edge") };
            let out = crate::fillet_two_distances(&body, &[on_the_line()], [2.0, 2.0], false).unwrap();
            holds(&out, (2, 4, 12), 2400.0 + two_distances_add(cos), &format!("walls {picked:?}"));
        }
    }

    /// The round of the edge two walls share at a right angle: each loses 2 · 20 and the round is a
    /// quarter of 2 pi 2 · 20. A round on another corner (a fourth wall from the first one's tip, 30
    /// long) leaves the line as it is: one shell, 10 vertices and two more at the round, and the
    /// line can be rounded after it.
    #[test]
    fn a_round_beside_the_line_leaves_the_sheets_joined() {
        let s = third_onto_a_corner();
        let gained = 20.0 * std::f64::consts::PI - 80.0;
        holds(&crate::fillet(&s, &[on_the_line()], 2.0).unwrap(), (2, 4, 12), 2400.0 + gained, "rounded on the line");
        let longer = stitch(&[&s, &wall((40.0, 0.0), (40.0, 30.0))], 0.0).unwrap();
        holds(&longer, (1, 4, 10), 3000.0, "with a fourth wall");
        let corner = Vec3::new(40.0, 0.0, 10.0);
        let beside = crate::fillet(&longer, &[corner], 2.0).unwrap();
        holds(&beside, (1, 5, 12), 3000.0 + gained, "rounded beside the line");
        let cut = 40.0 * std::f64::consts::SQRT_2 - 80.0;
        holds(&crate::chamfer(&longer, &[corner], 2.0).unwrap(), (1, 5, 12), 3000.0 + cut, "chamfered beside the line");
        holds(&reverse_faces(&beside, &[]).unwrap(), (1, 5, 12), 3000.0 + gained, "rounded beside the line, turned over");
        let both = crate::fillet(&beside, &[on_the_line()], 2.0).unwrap();
        holds(&both, (2, 6, 16), 3000.0 + 2.0 * gained, "rounded beside the line, then on it");
    }

    /// A loop that is one vertex (a cone's tip, a pole) holds a sheet as an edge's end does: of two
    /// squares apart, the first given the second's corner as such a loop is one shell with it and
    /// the corner holds the two; with the loop on a copy of the corner, the two share it again.
    #[test]
    fn a_loop_of_one_vertex_holds_a_sheet_too() {
        let (mut parts, _) = Parts::joined(&[square(0.0, 0.0, 20.0).record(), square(-30.0, -30.0, 20.0).record()]).unwrap();
        let corner = parts.edges[4].vertices[0];
        parts.faces[0].0.loops.push(b::Loop::Vertex { vertex: corner });
        assert_eq!(parts.sheets().unwrap().len(), 2);
        assert_eq!(parts.shells().unwrap().len(), 1);
        let r = parts.canonical().unwrap().brep;
        let two = vec![BTreeSet::from([0]), BTreeSet::from([1])];
        assert_eq!(held_corners(&r), BTreeSet::from([two.clone()]));
        // the tip on a copy of its own, at the same point, is shared again
        let copy = u32::try_from(parts.vertices.len()).unwrap();
        parts.vertices.push(parts.vertices[corner as usize].clone());
        *parts.faces[0].0.loops.last_mut().unwrap() = b::Loop::Vertex { vertex: copy };
        assert_eq!(parts.shells().unwrap().len(), 2);
        assert!(share(&mut parts, &[two]).unwrap());
        assert_eq!(parts.shells().unwrap().len(), 1);
    }

    /// Solids and ordinary sheets have nothing to take apart and nothing to share again: a box, a
    /// box open at the top, a sheet of two walls, and two squares apart.
    #[test]
    fn solids_and_ordinary_sheets_are_left_alone() {
        let cube = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let top = crate::surfaces::nearest_face(&cube, Vec3::new(10.0, 10.0, 20.0)).unwrap();
        let open = crate::surfaces::remove_faces(&cube, &[top]).unwrap();
        let two = stitch(&[&square(0.0, 0.0, 20.0), &square(-30.0, -30.0, 20.0)], 0.0).unwrap();
        for (what, body) in [("a box", cube), ("an open box", open), ("two walls", star(&[0, 1])), ("two squares", two)] {
            assert!(held_corners(body.record()).is_empty(), "{what}");
            assert!(apart(&body, &[]).unwrap().is_none() && apart(&body, &[0]).unwrap().is_none(), "{what}");
        }
    }

    /// Three walls on a line, with something no face uses beside them in the same body: an edge of
    /// its own, a point, or an edge that starts at a wall's corner. The walls are one shell of 3
    /// faces, 3 * 4 - 1 = 11 edges and 8 vertices. The edge is a shell, an edge and two vertices
    /// more, the point a shell and a vertex, and the edge at the corner an edge and a vertex. A
    /// blend's body is made from faces, and came back without any of them and with no word of it:
    /// taking the walls apart is refused, and so are the round and the chamfer.
    #[test]
    fn an_edge_or_a_point_of_no_face_is_not_lost() {
        let s = star(&[0, 1, 2]);
        let size = |b: &Body| {
            let r = b.record();
            (r.shells.len(), r.faces.len(), r.edges.len(), r.vertices.len())
        };
        assert_eq!(size(&s), (1, 3, 11, 8));
        let shared = shared_at(&s, on_the_line());
        let vertex = |point: [f64; 3]| b::Vertex { point, tolerance: 1e-7 };
        let line = |start: [f64; 3], end: [f64; 3], vertices: [u32; 2]| b::Edge {
            nurbs: None,
            curve: b::Curve::Line { start, end },
            interval: [0.0, 1.0],
            vertices,
            tolerance: 1e-7,
            uses: Vec::new(),
        };
        let (from, to) = ([60.0, 0.0, 0.0], [60.0, 0.0, 20.0]);
        let mut wire = Brep::clone(s.record());
        wire.vertices.extend([vertex(from), vertex(to)]);
        wire.edges.push(line(from, to, [8, 9]));
        wire.shells.push(b::Shell::Wire { edges: vec![11] });
        wire.regions[0].shells.push(1);
        let mut dot = Brep::clone(s.record());
        dot.vertices.push(vertex(from));
        dot.shells.push(b::Shell::Vertex { vertex: 8 });
        dot.regions[0].shells.push(1);
        let mut spur = Brep::clone(s.record());
        spur.vertices.push(vertex(from));
        spur.edges.push(line(spur.vertices[0].point, from, [0, 8]));
        let b::Shell::Faces { wires, .. } = &mut spur.shells[0] else { panic!("the walls are faces") };
        wires.push(11);
        for (what, r, want) in [("an edge", wire, (2, 3, 12, 10)), ("a point", dot, (2, 3, 11, 9)), ("an edge at a corner", spur, (1, 3, 12, 9))] {
            let body = Body::from_record(r).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(size(&body), want, "{what}");
            assert_eq!(shared_at(&body, on_the_line()), shared, "{what}");
            for (op, said) in [
                ("apart", apart(&body, &[]).err()),
                ("apart, an edge named", apart(&body, &[shared]).err()),
                ("fillet", crate::fillet(&body, &[on_the_line()], 2.0).err()),
                ("chamfer", crate::chamfer(&body, &[on_the_line()], 2.0).err()),
            ] {
                let said = said.unwrap_or_else(|| panic!("{what}, {op}: built without it")).to_string();
                assert!(said.contains("belongs to no face"), "{what}, {op}: {said}");
            }
            assert_eq!(size(&body), want, "{what}: after");
        }
    }

    /// Taken apart, three walls on a line are two shells (the pair that shares the edge, and the
    /// third on two corners of its own, 10 vertices in all), the faces and edges the ones named.
    #[test]
    fn apart_gives_each_sheet_its_own_corners() {
        let s = star(&[0, 1, 2]);
        let (two, none) = apart(&s, &[]).unwrap().unwrap();
        assert!(none.is_none());
        assert_eq!(counts(&two.body), (2, 3, 10));
        let (before, after) = (s.record(), two.body.record());
        for (now, was) in after.faces.iter().zip(&two.faces) {
            assert_eq!(format!("{:?}", now.surface), format!("{:?}", before.faces[*was].surface));
        }
        for (now, was) in after.edges.iter().zip(&two.edges) {
            assert_eq!(format!("{:?}", now.curve), format!("{:?}", before.edges[*was].curve));
        }
        let own = solidcraft_smlib::history::Order::default();
        assert_eq!(two.order_after(two.order_before(own)).faces, vec![0, 1, 2], "there and back");
    }

    /// With an edge named, a blend is given the sheet that has it, and the wall held to it by the
    /// line's ends is set aside: of three walls the two that share the edge go in, one shell of 6
    /// vertices, and named by its own edge the third goes in alone. Put back after a step that
    /// changed nothing, the walls are the body they were, each face and edge from itself.
    #[test]
    fn apart_sets_aside_the_sheets_a_blend_does_not_touch() {
        for picked in [[0, 1, 2], [2, 0, 1], [1, 2, 0], [2, 1, 0]] {
            let s = star(&picked);
            let on = through(&s, on_the_line());
            for (uses, kept) in [(2, (1, 2, 6)), (1, (1, 1, 4))] {
                let (edge, _) = *on.iter().find(|(_, faces)| *faces == uses).unwrap();
                let what = format!("walls {picked:?}, an edge of {uses}");
                let (taken, aside) = apart(&s, &[edge]).unwrap().unwrap();
                let aside = aside.unwrap();
                assert_eq!(counts(&taken.body), kept, "{what}");
                let h = taken.history(&History::identity(&s)).unwrap();
                let h = aside.after(&taken.body, h, &s).unwrap();
                let (back, h) = aside.put_back(&taken.body, &h, &s).unwrap();
                assert_eq!(counts(&back.body), (1, 3, 8), "{what}");
                assert!((measure(&back.body).unwrap().area - 2400.0).abs() < 1e-6, "{what}");
                h.check(&back.body, &[&s]).unwrap();
                let (now, was) = (back.body.record(), s.record());
                for (face, prov) in now.faces.iter().zip(&h.faces) {
                    let [crate::history::FaceOrigin::Face { operand: 0, face: from }] = prov.origins[..] else { panic!("{what}: {prov:?}") };
                    assert_eq!(format!("{:?}", face.surface), format!("{:?}", was.faces[from].surface), "{what}");
                }
                for (e, prov) in now.edges.iter().zip(&h.edges) {
                    let [crate::history::EdgeOrigin::Edge { operand: 0, edge: from }] = prov.origins[..] else { panic!("{what}: {prov:?}") };
                    assert_eq!(e.uses.len(), was.edges[from].uses.len(), "{what}");
                    assert_eq!(format!("{:?}", e.curve), format!("{:?}", was.edges[from].curve), "{what}");
                }
            }
        }
    }

    /// Without a history of the blend, a body whose sheets were taken apart for it is refused: put
    /// together by guesswork or left in pieces, it would be another body with nothing to say so.
    /// With one it is whole again, both with a sheet set aside and with every sheet blended on
    /// corners of its own. A body whose sheets share no corner alone needs none.
    #[test]
    fn sheets_taken_apart_are_not_left_apart_without_a_history() {
        let s = star(&[0, 1, 2]);
        let on = through(&s, on_the_line());
        let shared = on.iter().find(|(_, faces)| *faces == 2).unwrap().0;
        for picked in [vec![shared], Vec::new()] {
            let (taken, aside) = apart(&s, &picked).unwrap().unwrap();
            assert_eq!(aside.is_some(), !picked.is_empty());
            let made = |h: Option<History>| whole_again(taken.body.clone(), h, (true, aside.as_ref()), &s, "fillet");
            let Err(said) = made(None) else { panic!("{picked:?}: built in pieces") };
            assert!(said.to_string().contains("stitch those sheets to it after"), "{said}");
            let h = taken.history(&History::identity(&s)).unwrap();
            let h = if let Some(aside) = &aside { aside.after(&taken.body, h, &s).unwrap() } else { h };
            let (whole, h, _) = made(Some(h)).unwrap();
            assert_eq!(counts(&whole), (1, 3, 8), "{picked:?}");
            h.unwrap().check(&whole, &[&s]).unwrap();
        }
        let two = star(&[0, 1]);
        let (same, h, rebuilt) = whole_again(two.clone(), None, (false, None), &two, "fillet").unwrap();
        assert!(counts(&same) == counts(&two) && h.is_none() && rebuilt.is_none());
    }

    /// A box away from the walls, in one body with them, stays what it is: a closed surface with
    /// nothing inside (stitched to stay a surface), or a solid. That is through taking the walls
    /// apart and putting them together again, with one set aside and with none, and through a round
    /// and a chamfer on their line.
    #[test]
    fn a_closed_surface_beside_the_walls_stays_empty() {
        let cube = box_solid(Vec3::new(100.0, 0.0, 0.0), Vec3::new(120.0, 20.0, 20.0)).unwrap();
        let sides = [(110.0, 10.0, 0.0), (110.0, 10.0, 20.0), (100.0, 10.0, 10.0), (120.0, 10.0, 10.0), (110.0, 0.0, 10.0), (110.0, 20.0, 10.0)];
        let sides: Vec<Body> = sides.iter().map(|&(x, y, z)| crate::surfaces::copy_faces(&cube, &[Vec3::new(x, y, z)]).unwrap()).collect();
        for box_first in [false, true] {
            let mut sheets: Vec<Body> = (0..3).map(|k| wall((0.0, 0.0), TIPS[k])).collect();
            sheets.extend(sides.iter().cloned());
            if box_first {
                sheets.rotate_left(3);
            }
            let sheets: Vec<&Body> = sheets.iter().collect();
            let empty = crate::surfaces::stitch_as_surface(&sheets, 0.0, true, false).unwrap();
            for (body, solids) in [(empty, 0), (stitch(&sheets, 0.0).unwrap(), 1)] {
                let what = format!("box first {box_first}, {solids} solids");
                let is = |b: &Body, want: (usize, usize, usize), op: &str| {
                    assert_eq!(counts(b), want, "{what}, {op}: (shells, faces, vertices)");
                    let inside: Vec<bool> = b.record().regions.iter().skip(1).map(|region| region.void).collect();
                    assert_eq!((inside, b.material_region_count()), (vec![solids == 0], solids), "{what}, {op}");
                };
                is(&body, (2, 9, 16), "stitched");
                let shared = shared_at(&body, on_the_line());
                for (picked, taken_apart) in [(vec![shared], (2, 8, 14)), (Vec::new(), (3, 9, 18))] {
                    let (taken, aside) = apart(&body, &picked).unwrap().unwrap();
                    is(&taken.body, taken_apart, "apart");
                    let h = taken.history(&History::identity(&body)).unwrap();
                    let h = if let Some(aside) = &aside { aside.after(&taken.body, h, &body).unwrap() } else { h };
                    let (whole, h, _) = whole_again(taken.body.clone(), Some(h), (true, aside.as_ref()), &body, "fillet").unwrap();
                    is(&whole, (2, 9, 16), "whole again");
                    h.unwrap().check(&whole, &[&body]).unwrap();
                }
                is(&crate::fillet(&body, &[on_the_line()], 2.0).unwrap(), (3, 10, 20), "fillet");
                is(&crate::chamfer(&body, &[on_the_line()], 2.0).unwrap(), (3, 10, 20), "chamfer");
            }
        }
    }

    /// A cavity stays in the solid it is in: a hollow box beside the walls keeps its two regions,
    /// the solid between its two shells and the empty space in the inner one, and its faces are
    /// named as they were.
    #[test]
    fn a_cavity_beside_the_walls_stays_in_its_solid() {
        let cube = box_solid(Vec3::new(100.0, 0.0, 0.0), Vec3::new(120.0, 20.0, 20.0)).unwrap();
        let hollow = crate::surfaces::thicken(&cube, 2.0, false).unwrap();
        let (parts, _) = Parts::joined(&[hollow.record(), star(&[0, 1, 2]).record()]).unwrap();
        let mut r = parts.canonical().unwrap().brep;
        // The regions of the hollow box, the walls (the third shell) outside it.
        r.regions = hollow.record().regions.clone();
        r.regions[0].shells.push(2);
        let body = Body::from_record(r.canonical().unwrap().brep).unwrap();
        let shape = |b: &Body| -> Vec<(usize, bool)> { b.record().regions.iter().map(|region| (region.shells.len(), region.void)).collect() };
        assert_eq!(shape(&body), [(2, false), (2, false), (1, true)]);
        let shared = shared_at(&body, on_the_line());
        for (picked, outside) in [(vec![shared], 2), (Vec::new(), 3)] {
            let (taken, aside) = apart(&body, &picked).unwrap().unwrap();
            assert_eq!(shape(&taken.body), [(outside, false), (2, false), (1, true)], "{picked:?}");
            for (now, was) in taken.body.record().faces.iter().zip(&taken.faces) {
                assert_eq!(format!("{:?}", now.surface), format!("{:?}", body.record().faces[*was].surface), "{picked:?}");
            }
            let h = taken.history(&History::identity(&body)).unwrap();
            let h = if let Some(aside) = &aside { aside.after(&taken.body, h, &body).unwrap() } else { h };
            let (whole, h, _) = whole_again(taken.body.clone(), Some(h), (true, aside.as_ref()), &body, "fillet").unwrap();
            assert_eq!(shape(&whole), shape(&body), "{picked:?}");
            h.unwrap().check(&whole, &[&body]).unwrap();
        }
    }

    /// Hollow boxes 124 wide and 64 high with walls 2 thick, one round each of `at` on the x axis,
    /// each with three walls on the line there in its cavity: (shells, faces, vertices) = (3, 15,
    /// 24) for each.
    fn walls_in_cavities(at: &[f64]) -> Body {
        let mut pieces = Vec::new();
        for x in at {
            let cavity = box_solid(Vec3::new(x - 60.0, -60.0, -20.0), Vec3::new(x + 60.0, 60.0, 40.0)).unwrap();
            pieces.push(crate::surfaces::thicken(&cavity, 2.0, false).unwrap());
            let walls: Vec<Body> = TIPS[..3].iter().map(|(dx, y)| wall((*x, 0.0), (x + dx, *y))).collect();
            pieces.push(stitch(&walls.iter().collect::<Vec<_>>(), 0.0).unwrap());
        }
        let records: Vec<&Brep> = pieces.iter().map(Body::record).collect();
        let mut r = Parts::joined(&records).unwrap().0.canonical().unwrap().brep;
        // Of each box in turn its outer shell, its inner one and the walls.
        let region = |shells: &[u32], void: bool| b::Region { shells: shells.to_vec(), void };
        let firsts: Vec<u32> = (0..at.len()).map(|k| 3 * u32::try_from(k).unwrap()).collect();
        r.regions = vec![region(&firsts, false)];
        for k in firsts {
            r.regions.extend([region(&[k, k + 1], false), region(&[k + 1, k + 2], true)]);
        }
        let body = Body::from_record(r.canonical().unwrap().brep).unwrap();
        assert_eq!(counts(&body), (3 * at.len(), 15 * at.len(), 24 * at.len()));
        body
    }

    /// The number of shells outside, and for each cavity from the least x on, where its middle is
    /// and how many shells it holds, every one of them between its ends by its corners.
    fn held_in(b: &Body) -> (usize, Vec<(f64, usize)>) {
        let r = b.record();
        let ends = |s: u32| {
            let faces: Vec<usize> = faces_of(&r.shells[s as usize]).collect();
            let edges = r.edges.iter().filter(|e| e.uses.iter().any(|u| faces.contains(&(u.face as usize))));
            let xs = edges.flat_map(|e| e.vertices).map(|v| r.vertices[v as usize].point[0]);
            xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)))
        };
        let mut cavities = Vec::new();
        for region in r.regions.iter().filter(|region| region.void) {
            let (lo, hi) = ends(region.shells[0]);
            for s in &region.shells[1..] {
                let (from, to) = ends(*s);
                assert!(lo < from && to < hi, "a sheet from {from} to {to} in the cavity from {lo} to {hi}");
            }
            cavities.push((((lo + hi) / 2.0).round(), region.shells.len() - 1));
        }
        cavities.sort_by(|a, b| a.0.total_cmp(&b.0));
        (r.regions[0].shells.len(), cavities)
    }

    /// The edge of `b` through `p`, by index, that joins two faces.
    fn shared_at(b: &Body, p: Vec3) -> usize {
        through(b, p).iter().find(|(_, faces)| *faces == 2).unwrap().0
    }

    /// Walls inside a hollow box stay in its cavity: put back round a step that changed nothing, all
    /// three set aside for an edge of the box or one for the line; and through a round of the line,
    /// which the third wall touches no more, of the cavity's own shell, and of the box's outer one.
    #[test]
    fn sheets_in_a_cavity_are_put_back_in_it() {
        let body = walls_in_cavities(&[0.0]);
        assert_eq!(held_in(&body), (1, vec![(0.0, 1)]));
        let (inner, outer) = (Vec3::new(60.0, 60.0, 10.0), Vec3::new(62.0, 62.0, 10.0));
        for at in [on_the_line(), inner, outer] {
            let (taken, aside) = apart(&body, &[shared_at(&body, at)]).unwrap().unwrap();
            let aside = aside.unwrap();
            let h = aside.after(&taken.body, taken.history(&History::identity(&body)).unwrap(), &body).unwrap();
            let (whole, h) = aside.put_back(&taken.body, &h, &body).unwrap();
            assert_eq!((counts(&whole.body), held_in(&whole.body)), (counts(&body), held_in(&body)), "an edge at {at:?}");
            h.check(&whole.body, &[&body]).unwrap();
        }
        // A face more, and two vertices more, or four where the third wall keeps the line's ends.
        for (at, size, want, sheets) in [(on_the_line(), 2.0, (4, 16, 28), 2), (inner, 2.0, (3, 16, 26), 1), (outer, 1.0, (3, 16, 26), 1)] {
            let out = crate::fillet(&body, &[at], size).unwrap_or_else(|e| panic!("at {at:?}: {e}"));
            assert_eq!((counts(&out), held_in(&out)), (want, (1, vec![(0.0, sheets)])), "a round at {at:?}");
        }
    }

    /// With walls in two cavities, each set comes back into its own, whichever set has the edge that
    /// is rounded, and also where what the operation made lists the two boxes the other way round.
    /// Where its history names no face of a cavity's walls, nothing says which space the walls lie
    /// in, and they are not put in some other: that is refused.
    #[test]
    fn sheets_in_two_cavities_go_back_to_their_own() {
        let body = walls_in_cavities(&[0.0, 300.0]);
        assert_eq!(held_in(&body), (2, vec![(0.0, 1), (300.0, 1)]));
        for (x, rounded) in [(0.0, vec![(0.0, 2), (300.0, 1)]), (300.0, vec![(0.0, 1), (300.0, 2)])] {
            for at in [Vec3::new(x, 0.0, 10.0), Vec3::new(x + 60.0, 60.0, 10.0)] {
                let (taken, aside) = apart(&body, &[shared_at(&body, at)]).unwrap().unwrap();
                let aside = aside.unwrap();
                let h = taken.history(&History::identity(&body)).unwrap();
                // The same body, its regions, and so its shells and faces, in another order.
                let mut r = taken.body.record().clone();
                r.regions[1..].rotate_left(2);
                r.regions[0].shells.reverse();
                let part = r.canonical().unwrap();
                let index = |list: Vec<u32>| list.into_iter().map(|i| i as usize).collect::<Vec<_>>();
                let turned = Rebuilt { body: Body::from_record(part.brep).unwrap(), faces: index(part.faces), edges: index(part.edges) };
                let turned_h = turned.history(&h).unwrap();
                for (out, h) in [(&taken.body, h), (&turned.body, turned_h)] {
                    let h = aside.after(out, h, &body).unwrap();
                    let (whole, back) = aside.put_back(out, &h, &body).unwrap();
                    assert_eq!((counts(&whole.body), held_in(&whole.body)), (counts(&body), held_in(&body)), "an edge at {at:?}");
                    back.check(&whole.body, &[&body]).unwrap();
                    let mut lost = h;
                    lost.faces.iter_mut().take(out.face_count()).for_each(|face| face.origins.clear());
                    let Err(said) = aside.put_back(out, &lost, &body) else { panic!("an edge at {at:?}: put somewhere") };
                    assert!(said.to_string().contains("in which closed space"), "{said}");
                }
            }
            let out = crate::fillet(&body, &[Vec3::new(x, 0.0, 10.0)], 2.0).unwrap();
            assert_eq!((counts(&out), held_in(&out)), ((7, 31, 52), (2, rounded)), "a round at {x}");
        }
    }
}

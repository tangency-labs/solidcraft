//! A picked face that a later feature split in pieces, no metal taken (Split Face), is one face to the weld
//! (hunt 28): its part is read with the pieces joined, as it was before the split, by the builder, the symbol
//! and the panel alike (w535). A fillet runs on from piece to piece itself (`pieces`).
//!
//! The picks say which pieces: one face of several picked by itself is that face alone, as a surfaced
//! patch is. A place (a spot, a corner of a seam's path) lies on the whole of its face.

use std::cell::RefCell;

use solidcraft_kernel::Body;
use solidcraft_kernel::api::Vec3;

use super::{TOUCH, beside};
use crate::weld::{WeldPick, WeldSettings};

/// How many parts with their pieces joined are kept ([`joined`]).
const JOINED_KEPT: usize = 16;
/// How many parts with nothing to join are kept: of those only that is.
const PLAIN_KEPT: usize = 64;

/// A weld whose picked faces were split, with its parts as they were before.
pub(super) struct Whole {
    /// The weld, its picks on those parts, one for each face or edge.
    pub(super) asked: WeldSettings,
    /// The parts joined, by their place among the parts.
    joined: Vec<(usize, Body)>,
    /// The parts that are part of another now, the other half of one cut in two: the place of each and of that one.
    gone: Vec<(usize, usize)>,
}

impl Whole {
    /// `parts`, as they were asked about, with the split ones whole.
    pub(super) fn parts<'a>(&'a self, parts: &[(&'a str, &'a Body)]) -> Vec<(&'a str, &'a Body)> {
        let whole = |i: usize| self.joined.iter().find(|(k, _)| *k == i).map(|(_, one)| one);
        let own = parts.iter().enumerate().filter(|(i, _)| !self.gone.iter().any(|(k, _)| k == i));
        own.map(|(i, &(name, body))| (name, whole(i).unwrap_or(body))).collect()
    }

    /// A pick on one of [`Whole::parts`], back on the piece of `parts` it lies on.
    pub(super) fn back(&self, pick: WeldPick, parts: &[(&str, &Body)]) -> WeldPick {
        let host = self.joined.iter().map(|(i, _)| *i).find(|&i| pick.body.as_deref() == Some(parts[i].0));
        match host {
            Some(i) => {
                let halves = self.gone.iter().filter(|(_, host)| *host == i).map(|(k, _)| *k);
                beside::back(pick, parts, &std::iter::once(i).chain(halves).collect::<Vec<_>>())
            }
            None => pick,
        }
    }
}

/// Whether each pick of group `kind` is a place, or a face named by itself: it means the whole of its face.
fn by_itself(weld_type: &str, kind: &str) -> bool {
    matches!(kind, "point" | "start" | "backing") || (weld_type == "seam" && kind == "line")
}

/// The bodies `halves` of one part cut in two made one again, one that touches the rest at a time; `None` where they
/// do not all touch.
fn halves_as_one(halves: &[&Body]) -> Option<Body> {
    let (first, rest) = halves.split_first()?;
    let (mut one, mut rest) = ((*first).clone(), rest.to_vec());
    while !rest.is_empty() {
        let with = |(k, half): (usize, &&Body)| Some((k, beside::united(&one, half).filter(|all| all.material_region_count() == 1)?));
        let (k, all) = rest.iter().enumerate().find_map(with)?;
        rest.remove(k);
        one = all;
    }
    Some(one)
}

/// Whether the bodies `halves` are one part cut in two, no metal gone, whose face at each one's point (its edge, with
/// `edge`) is one across the cut: a weld picked there goes on over them all ([`WeldSettings::halves`]).
pub fn one_in_halves(halves: &[(&Body, Vec3)], edge: bool) -> bool {
    let bodies: Vec<&Body> = halves.iter().map(|(body, _)| *body).collect();
    let Some(one) = halves_as_one(&bodies) else { return false };
    let on = |&(_, at): &(&Body, Vec3)| {
        if edge {
            return one.nearest_edge(at, TOUCH).ok().flatten().filter(|(_, d)| *d <= TOUCH).map(|(e, _)| e);
        }
        one.faces_within(at, TOUCH).ok()?.first().map(|(f, _)| *f)
    };
    let on: Vec<Option<usize>> = halves.iter().map(on).collect();
    on.first().is_some_and(|first| first.is_some() && on.iter().all(|at| at == first))
}

/// The weld `s` on its parts that a later cut halved ([`WeldSettings::halves`]) made one again, each under the name of
/// the half picked; `None` where there are none, or the kernel does not join them.
fn halves_whole(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Whole> {
    if s.halves.is_empty() || s.path.is_some() {
        return None;
    }
    let mut all = Whole { asked: WeldSettings { halves: Vec::new(), ..s.clone() }, joined: Vec::new(), gone: Vec::new() };
    for names in &s.halves {
        let at = |half: &String| parts.iter().position(|(name, _)| *name == half.as_str());
        let Some(own) = names.iter().map(at).collect::<Option<Vec<usize>>>() else { continue };
        let Some((&host, others)) = own.split_first() else { continue };
        let from: Vec<(&str, &Body)> = own.iter().map(|&i| parts[i]).collect();
        let bodies: Vec<&Body> = from.iter().map(|(_, body)| *body).collect();
        if let Some(one) = halves_as_one(&bodies)
            && let Some(asked) = beside::onto(&all.asked, &from, &one)
        {
            all.asked = asked;
            all.joined.push((host, one));
            all.gone.extend(others.iter().map(|&i| (i, host)));
        }
    }
    (!all.joined.is_empty()).then_some(all)
}

/// The weld `s` on its parts with their split faces whole; `None` where none it is picked on is split. Halves of a part
/// cut in two come first, for a fillet as well.
pub(super) fn whole(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Whole> {
    if let Some(one) = halves_whole(s, parts) {
        return Some(one);
    }
    if s.weld_type == "fillet" || s.path.is_some() {
        return None;
    }
    let mut all = Whole { asked: s.clone(), joined: Vec::new(), gone: Vec::new() };
    for (i, &(name, body)) in parts.iter().enumerate() {
        let (mut faces, mut edges, mut places): (Vec<usize>, Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new(), Vec::new());
        for (kind, picks) in &s.picks {
            for pick in picks.iter().filter(|p| p.point.is_none() && p.body.as_deref() == Some(name)) {
                let Some(index) = pick.index else { continue };
                let into = match pick.edge {
                    Some(_) => &mut edges,
                    None if by_itself(&s.weld_type, kind) => &mut places,
                    None => &mut faces,
                };
                if !into.contains(&index) {
                    into.push(index);
                }
            }
        }
        if let Some(one) = joined(body, &faces, &edges, &places)
            && let Some(asked) = onto(&all.asked, (name, body), &one)
        {
            all.asked = asked;
            all.joined.push((i, one));
        }
    }
    (!all.joined.is_empty()).then_some(all)
}

/// `ask` about the weld `s` with its split faces whole, or its surface bodies read as solids; `None` where it has
/// neither: ask about it as it is.
pub(crate) fn asked<R>(s: &WeldSettings, parts: &[(&str, &Body)], ask: impl FnOnce(&WeldSettings, &[(&str, &Body)]) -> R) -> Option<R> {
    let Some(whole) = whole(s, parts) else { return super::surfaces::asked(s, parts, ask) };
    Some(ask(&whole.asked, &whole.parts(parts)))
}

/// Whether the faces `pieces` of `body` (its edges, with `edge`) are one face or edge split with no metal
/// taken: a weld picked on them all is built on the one.
pub fn one_in_pieces(body: &Body, pieces: &[usize], edge: bool) -> bool {
    if !edge {
        return joined(body, pieces, &[], &[]).is_some_and(|one| one.face_count() + pieces.len() == body.face_count() + 1);
    }
    let Some(one) = joined(body, &[], pieces, &[]) else { return false };
    let on = |&piece: &usize| {
        let middle = solidcraft_kernel::edge_middle(body, piece).ok().flatten()?;
        one.nearest_edge(middle, TOUCH).ok().flatten().filter(|(_, d)| *d <= TOUCH).map(|(e, _)| e)
    };
    let on: Vec<Option<usize>> = pieces.iter().map(on).collect();
    on.first().is_some_and(|first| first.is_some() && on.iter().all(|e| e == first))
}

/// `s` with its picks on the part `from` moved onto `one`, that part with its pieces joined: a face or edge
/// picked on several of its pieces is picked once, where it was picked first. `None` where a pick does not lie on it.
fn onto(s: &WeldSettings, (name, from): (&str, &Body), one: &Body) -> Option<WeldSettings> {
    let mut asked = s.clone();
    for (kind, group) in &mut asked.picks {
        let places = by_itself(&s.weld_type, kind);
        // (an edge or not, its number as picked, and on `one`)
        let mut on: Vec<(bool, usize, usize)> = Vec::new();
        let mut kept: Vec<WeldPick> = Vec::with_capacity(group.len());
        for mut pick in std::mem::take(group) {
            if pick.point.is_some() || pick.body.as_deref() != Some(name) {
                kept.push(pick);
                continue;
            }
            let (edge, was, now) = (pick.edge.is_some(), pick.index?, beside::place_on(&pick, from, one)?);
            let again = !places && on.iter().any(|&(e, a, b)| e == edge && b == now && a != was);
            on.push((edge, was, now));
            if !again {
                (pick.index, pick.name) = (Some(now), None);
                kept.push(pick);
            }
        }
        *group = kept;
    }
    Some(asked)
}

/// `body` with the pieces of its split faces joined: the pieces among `faces`, where every piece is there; all
/// pieces of a face in `places`, or beside two or more `edges`. `None` where there are none, or the kernel does not
/// join them. The last ones are kept, and the last parts with nothing to join: a preview builds its weld again at
/// every change, and one build asks several times.
fn joined(body: &Body, faces: &[usize], edges: &[usize], places: &[usize]) -> Option<Body> {
    type Joined = (Body, Vec<usize>, Option<Body>);
    // (a part never changes, a changed one is another part, so what is kept of it never goes stale; the weak
    // identity holds no part in memory)
    type Plain = (solidcraft_kernel::WeakBodyIdentity, [Vec<usize>; 3]);
    thread_local! {
        static MADE: RefCell<Vec<Joined>> = const { RefCell::new(Vec::new()) };
        static PLAIN: RefCell<Vec<Plain>> = const { RefCell::new(Vec::new()) };
    }
    if body.is_mesh() || (faces.len() < 2 && edges.len() < 2 && places.is_empty()) {
        return None;
    }
    let asked = [faces, edges, places];
    if PLAIN.with_borrow(|plain| plain.iter().any(|(b, of)| of.iter().map(Vec::as_slice).eq(asked) && b.matches(body))) {
        return None;
    }
    let all = body.edge_faces_and_points();
    let mut by_edges: Vec<usize> = Vec::new();
    if edges.len() > 1 {
        for (sides, _) in edges.iter().filter_map(|&e| all.get(e)) {
            by_edges.extend(sides.iter().map(|&f| f as usize));
        }
    }
    let (mut seen, mut taken): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    for (&face, picked) in places.iter().chain(&by_edges).map(|f| (f, false)).chain(faces.iter().map(|f| (f, true))) {
        if seen.contains(&face) {
            continue;
        }
        let run = pieces_of(body, face, &all);
        if !picked || run.iter().all(|f| faces.contains(f)) {
            taken.extend(run.iter().skip(1));
        }
        seen.extend(run);
    }
    if taken.is_empty() {
        PLAIN.with_borrow_mut(|plain| {
            plain.truncate(PLAIN_KEPT - 1);
            plain.insert(0, (body.weak_identity(), asked.map(<[usize]>::to_vec)));
        });
        return None;
    }
    taken.sort_unstable();
    if let Some(one) = MADE.with_borrow(|made| made.iter().find(|(b, t, _)| b.same(body) && *t == taken).map(|(_, _, one)| one.clone())) {
        return one;
    }
    let _span = solidcraft_profile::span("weld", "split_faces_joined");
    // (Delete Face on all but one piece of a flat face joins them across the lines between them, their cut
    // edges too, and moves nothing: #32212)
    let one = solidcraft_kernel::delete_faces(body, &taken).ok().filter(|one| one.face_count() + taken.len() == body.face_count());
    MADE.with_borrow_mut(|made| {
        made.truncate(JOINED_KEPT - 1);
        made.insert(0, (body.clone(), taken, one.clone()));
    });
    one
}

/// Face `face` of `body` and the faces it goes on in across an edge, on one plane and facing one way.
/// `all`: the body's edges, each with its faces. A face that is not flat is by itself.
fn pieces_of(body: &Body, face: usize, all: &[(Vec<u32>, Vec<Vec3>)]) -> Vec<usize> {
    let mut run = vec![face];
    let mut next = 0;
    while let Some(&f) = run.get(next) {
        next += 1;
        let mut near: Vec<usize> = Vec::new();
        for (faces, _) in all.iter().filter(|(faces, _)| faces.contains(&(f as u32))) {
            near.extend(faces.iter().map(|&g| g as usize).filter(|g| !run.contains(g)));
        }
        near.sort_unstable();
        near.dedup();
        if !near.is_empty() {
            run.extend(body.faces_flush_with(f, &near).unwrap_or_default());
        }
    }
    run
}

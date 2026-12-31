//! Take out the points a cut added that the shape does not need.
//!
//! Where a triangle's edge crosses the other mesh, the cut puts a point, although the surface goes
//! on flat on both sides of it. Left in, such points are crossed again by the next cut, and a plate
//! with many holes grows several times over. A point goes when all triangles round it lie in one
//! plane, or in two and the point is on a straight run of the line where these meet. What it leaves
//! open is triangulated over the corners round it. No corner the meshes were given goes.
//!
//! A plane is met to within the rounding of the coordinates ([`super::NOISE`]), since a mesh cut
//! before has its corners rounded; which way a new triangle turns is exact.

use super::{
    edges, matched, pace, stop, undirected, CombineError, Combined, Edge, HashMap, HashSet, Points,
    Result, Tri, P,
};
use crate::math::Vec3;

/// A triangle and the one it is a piece of.
type Piece = (Tri, (bool, u32));

/// The outline of a flat patch and its triangles.
type Flat = (Vec<Edge>, Vec<usize>);

/// Most corners round a point that is taken out.
const MOST_ROUND: usize = 64;

struct Net<'a> {
    points: &'a Points,
    pieces: Vec<Option<Piece>>,
    /// The piece left of each edge, near the points that may go.
    left: HashMap<Edge, usize>,
    /// The pieces round each point that may go.
    at: HashMap<u32, Vec<usize>>,
    /// The ends of the edges several pieces run along one way.
    held: HashSet<u32>,
    noise: f64,
}

/// Corners in a plane, in order, seen along `axis` with this turn.
struct Patch {
    round: Vec<u32>,
    axis: usize,
    sign: i8,
    source: (bool, u32),
}

/// The pieces without the points that are not needed.
pub(super) fn clean(
    points: &Points,
    kept: Vec<Piece>,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<Vec<Piece>> {
    let mut at: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut near: HashSet<u32> = HashSet::new();
    let mut largest = 0.0f64;
    for (n, (t, _)) in kept.iter().enumerate() {
        pace(n, cancel)?;
        for p in points.corners(*t)? {
            largest = p.iter().fold(largest, |m, x| m.max(x.abs()));
        }
        for id in t.iter().filter(|id| !points.is_corner(**id)) {
            at.entry(*id).or_default().push(n);
            near.extend(t);
        }
    }
    if at.is_empty() {
        return Ok(kept);
    }
    let mut net = Net {
        points,
        pieces: kept.into_iter().map(Some).collect(),
        left: HashMap::new(),
        at,
        held: HashSet::new(),
        noise: largest * super::NOISE,
    };
    for (n, piece) in net.pieces.iter().enumerate() {
        pace(n, cancel)?;
        for edge in piece.iter().flat_map(|(t, _)| edges(*t)) {
            if edge.iter().all(|id| near.contains(id)) && net.left.insert(edge, n).is_some() {
                net.held.extend(edge);
            }
        }
    }
    let mut open: Vec<u32> = net.at.keys().copied().collect();
    open.sort_unstable();
    // One that could not go for an edge in its way may do so once its neighbours are gone.
    for _ in 0..3 {
        let before = open.len();
        let mut stay = Vec::new();
        for (n, id) in open.into_iter().enumerate() {
            if n % 16 == 15 {
                stop(cancel)?;
            }
            if !net.take_out(id)? {
                stay.push(id);
            }
        }
        if stay.len() == before {
            break;
        }
        open = stay;
    }
    Ok(net.pieces.into_iter().flatten().collect())
}

/// The place `i` steps round a circle of `len`.
fn turned(i: usize, len: usize) -> usize {
    i.checked_rem(len).unwrap_or(0)
}

impl Net<'_> {
    fn place(&self, id: u32) -> Result<Vec3> {
        self.points.near(id).map(|p: P| Vec3::from(p))
    }

    /// Take the point out if the shape stays as it is without it.
    fn take_out(&mut self, id: u32) -> Result<bool> {
        let Some((round, slots)) = self.round(id)? else {
            return Ok(false);
        };
        let Some(patches) = self.patches(id, &round, &slots)? else {
            return Ok(false);
        };
        let mut new = Vec::new();
        for patch in &patches {
            let Some(triangles) = self.fill(patch)? else {
                return Ok(false);
            };
            new.extend(triangles.into_iter().map(|t| (t, patch.source)));
        }
        for &slot in &slots {
            let piece = self.pieces.get_mut(slot).ok_or(CombineError::Internal)?;
            let (t, _) = piece.take().ok_or(CombineError::Internal)?;
            for edge in edges(t) {
                self.left.remove(&edge);
            }
            for corner in t {
                if let Some(list) = self.at.get_mut(&corner) {
                    list.retain(|n| *n != slot);
                }
            }
        }
        // Two triangles fewer than there were, so each finds a free place.
        for (slot, (t, source)) in slots.into_iter().zip(new) {
            *self.pieces.get_mut(slot).ok_or(CombineError::Internal)? = Some((t, source));
            for edge in edges(t) {
                self.left.insert(edge, slot);
            }
            for corner in t {
                if let Some(list) = self.at.get_mut(&corner) {
                    list.push(slot);
                }
            }
        }
        Ok(true)
    }

    /// The corners round a point in order, and the piece from each to the next; `None` where they
    /// are not one simple round.
    fn round(&self, id: u32) -> Result<Option<(Vec<u32>, Vec<usize>)>> {
        let slots = self.at.get(&id).map_or(&[][..], Vec::as_slice);
        if slots.len() < 3 || slots.len() > MOST_ROUND || self.held.contains(&id) {
            return Ok(None);
        }
        let mut slot = *slots.first().ok_or(CombineError::Internal)?;
        let (mut round, mut order) = (Vec::new(), Vec::new());
        for _ in 0..slots.len() {
            let Some(Some((t, _))) = self.pieces.get(slot) else {
                return Err(CombineError::Internal);
            };
            let [a, b] = match *t {
                [v, a, b] if v == id => [a, b],
                [b, v, a] if v == id => [a, b],
                [a, b, _] => [a, b],
            };
            if round.contains(&a) {
                return Ok(None);
            }
            round.push(a);
            order.push(slot);
            match self.left.get(&[id, b]) {
                Some(next) => slot = *next,
                None => return Ok(None),
            }
        }
        Ok((Some(&slot) == order.first()).then_some((round, order)))
    }

    /// The one or two flat parts round a point; `None` where the surface bends there.
    fn patches(&self, id: u32, round: &[u32], slots: &[usize]) -> Result<Option<Vec<Patch>>> {
        let origin = self.place(id)?;
        let arms = round
            .iter()
            .map(|a| Ok(self.place(*a)? - origin))
            .collect::<Result<Vec<Vec3>>>()?;
        let next = |i: usize| turned(i + 1, round.len());
        let arm = |i: usize| arms.get(i).copied().ok_or(CombineError::Internal);
        // The plane of the widest of some triangles, by its unit normal.
        let widest = |among: &[usize]| -> Result<Option<(usize, Vec3)>> {
            let mut best: Option<(usize, Vec3, f64)> = None;
            for &i in among {
                let normal = arm(i)?.cross(arm(next(i))?);
                let area = normal.length();
                if best.as_ref().is_none_or(|(_, _, a)| area > *a) {
                    best = Some((i, normal, area));
                }
            }
            Ok(best
                .filter(|(_, _, area)| *area > 0.0)
                .map(|(i, normal, area)| (i, normal / area)))
        };
        let all: Vec<usize> = (0..round.len()).collect();
        let Some((start, normal)) = widest(&all)? else {
            return Ok(None);
        };
        let on = |normal: Vec3, i: usize| Ok(arm(i)?.dot(normal).abs() <= self.noise);
        let (mut first, mut last) = (start, next(start));
        let mut count = 1;
        while count < round.len() && on(normal, next(last))? {
            last = next(last);
            count += 1;
        }
        let before = |i: usize| turned(i + round.len() - 1, round.len());
        while count < round.len() && on(normal, before(first))? {
            first = before(first);
            count += 1;
        }
        let run = |from: usize, count: usize| -> Vec<usize> {
            (0..count).map(|k| turned(from + k, round.len())).collect()
        };
        if count == round.len() {
            let patch = self.patch(id, round, slots, normal, &all, &all)?;
            return Ok(patch.map(|patch| vec![patch]));
        }
        let rest = run(last, round.len() - count);
        let Some((_, other)) = widest(&rest)? else {
            return Ok(None);
        };
        for i in run(last, round.len() - count + 1) {
            if !on(other, i)? {
                return Ok(None);
            }
        }
        // On the line from one end of the bend to the other, between them.
        let (p, q) = (arm(first)?, arm(last)?);
        if !self.between(p, q) {
            return Ok(None);
        }
        // They get an edge between them, which must not be there already.
        let end = |i: usize| round.get(i).copied().ok_or(CombineError::Internal);
        let (a, b) = (end(first)?, end(last)?);
        if self.left.contains_key(&[a, b]) || self.left.contains_key(&[b, a]) {
            return Ok(None);
        }
        let one = self.patch(
            id,
            round,
            slots,
            normal,
            &run(first, count),
            &run(first, count + 1),
        )?;
        let two = self.patch(
            id,
            round,
            slots,
            other,
            &rest,
            &run(last, round.len() - count + 1),
        )?;
        Ok(one.zip(two).map(|(one, two)| vec![one, two]))
    }

    /// Whether a point is on the line between two others, given from it.
    fn between(&self, p: Vec3, q: Vec3) -> bool {
        let along = q - p;
        p.dot(q) < 0.0 && p.cross(along).length() <= self.noise * along.length()
    }

    /// The flat part made of the triangles `of`, whose outline has these `corners`; `None` where
    /// it is folded, or is of both meshes. A triangle with no width beside the point is no fold.
    fn patch(
        &self,
        id: u32,
        round: &[u32],
        slots: &[usize],
        normal: Vec3,
        of: &[usize],
        corners: &[usize],
    ) -> Result<Option<Patch>> {
        let sizes = [normal.x.abs(), normal.y.abs(), normal.z.abs()];
        let most = sizes.iter().fold(0.0, |m: f64, x| m.max(*x));
        let axis = sizes.iter().position(|x| *x == most).unwrap_or(2);
        let corner = |i: usize| {
            let i = turned(i, round.len());
            round.get(i).copied().ok_or(CombineError::Internal)
        };
        let sign = match axis {
            0 => normal.x,
            1 => normal.y,
            _ => normal.z,
        };
        let sign = if sign > 0.0 { 1 } else { -1 };
        let origin = self.place(id)?;
        let mut source = None;
        for &i in of {
            let turn = self.points.turn(id, corner(i)?, corner(i + 1)?, axis)?;
            let slot = *slots.get(i).ok_or(CombineError::Internal)?;
            let Some(Some((_, from))) = self.pieces.get(slot) else {
                return Err(CombineError::Internal);
            };
            let (p, q) = (self.place(corner(i)?)?, self.place(corner(i + 1)?)?);
            if self.between(p - origin, q - origin) {
                continue;
            }
            let from = *from;
            if turn != sign || source.get_or_insert(from).0 != from.0 {
                return Ok(None);
            }
        }
        let round = corners
            .iter()
            .map(|i| corner(*i))
            .collect::<Result<Vec<u32>>>()?;
        Ok(source.map(|source| Patch {
            round,
            axis,
            sign,
            source,
        }))
    }

    /// Triangles over the corners of a flat part: the best shaped one that takes a corner off, over
    /// and over. `None` where one would need an edge that is there already. Both sides of a cut get
    /// the same ones, whichever way and from whichever corner the corners go round, so that the two
    /// parts put together again leave nothing between them.
    fn fill(&self, patch: &Patch) -> Result<Option<Vec<Tri>>> {
        let turn = |a, b, c| Ok(self.points.turn(a, b, c, patch.axis)? * patch.sign);
        let mut round = patch.round.clone();
        let mut new = Vec::new();
        while round.len() > 3 {
            let mut best: Option<((f64, Tri), Tri)> = None;
            for (n, &b) in round.iter().enumerate() {
                let step = |by: usize| {
                    let i = turned(n + by, round.len());
                    round.get(i).copied().ok_or(CombineError::Internal)
                };
                let (a, c) = (step(round.len() - 1)?, step(1)?);
                let mut name = [a, b, c];
                name.sort_unstable();
                let shape = (self.shape(name)?, name);
                if best.as_ref().is_some_and(|(found, _)| *found >= shape)
                    || self.left.contains_key(&[a, c])
                    || self.left.contains_key(&[c, a])
                    || turn(a, b, c)? <= 0
                {
                    continue;
                }
                let mut free = true;
                for &d in round.iter().filter(|d| ![a, b, c].contains(d)) {
                    if turn(a, b, d)? >= 0 && turn(b, c, d)? >= 0 && turn(c, a, d)? >= 0 {
                        free = false;
                        break;
                    }
                }
                if free {
                    best = Some((shape, [a, b, c]));
                }
            }
            let Some((_, t)) = best else {
                return Ok(None);
            };
            round.retain(|c| *c != t[1]);
            new.push(t);
        }
        let &[a, b, c] = round.as_slice() else {
            return Ok(None);
        };
        if turn(a, b, c)? <= 0 {
            return Ok(None);
        }
        new.push([a, b, c]);
        Ok(Some(new))
    }

    /// How far a triangle is from having no width: its height over its longest side.
    fn shape(&self, [a, b, c]: Tri) -> Result<f64> {
        let (a, b, c) = (self.place(a)?, self.place(b)?, self.place(c)?);
        let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));
        Ok((b - a).cross(c - a).length() / (longest * longest))
    }
}

/// Take out the walls of no thickness: two flat patches back to back over one outline, as two parts
/// a cut made leave between them when they are joined again, a last digit apart. The outlines are
/// the same edges the other way, so a closed mesh stays closed. Patches that only share a part of
/// their outline stay.
pub(super) fn walls(
    mesh: &mut Combined,
    noise: f64,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<()> {
    let mut along: HashMap<Edge, Vec<usize>> = HashMap::new();
    for (n, t) in mesh.triangles.iter().enumerate() {
        pace(n, cancel)?;
        for edge in edges(*t) {
            along.entry(edge).or_default().push(n);
        }
    }
    let place = |id: u32| -> Result<Vec3> {
        let p = mesh.positions.get(id as usize);
        p.map(|p| Vec3::from(*p)).ok_or(CombineError::Internal)
    };
    let crowded = |edge: Edge| along.get(&edge).is_some_and(|list| list.len() > 1);
    // The first triangle of the patch each is in.
    let mut seen: Vec<Option<usize>> = vec![None; mesh.triangles.len()];
    let mut looked = 0;
    // The patches on the crowded edges, by the edge each has first in its outline.
    let mut found: HashMap<Edge, Vec<Option<Flat>>> = HashMap::new();
    let mut gone = HashSet::new();
    let starts = (0..mesh.triangles.len()).filter(|n| {
        let t = mesh.triangles.get(*n);
        t.is_some_and(|t| edges(*t).into_iter().any(crowded))
    });
    for start in starts {
        if seen.get(start) != Some(&None) {
            continue;
        }
        let t = *mesh.triangles.get(start).ok_or(CombineError::Internal)?;
        let origin = place(t[0])?;
        let mut normal = Vec3::from([0.0; 3]);
        let mut open = vec![start];
        let (mut patch, mut outline) = (Vec::new(), Vec::new());
        while let Some(n) = open.pop() {
            looked += 1;
            pace(looked, cancel)?;
            let slot = seen.get_mut(n).ok_or(CombineError::Internal)?;
            if slot.is_some() {
                continue;
            }
            *slot = Some(start);
            patch.push(n);
            let t = *mesh.triangles.get(n).ok_or(CombineError::Internal)?;
            let [a, b, c] = [place(t[0])?, place(t[1])?, place(t[2])?];
            let across = (b - a).cross(c - a);
            // The plane of the widest triangle so far.
            if across.length() > normal.length() {
                normal = across;
            }
            for [u, v] in edges(t) {
                let next = match (along.get(&[u, v]), along.get(&[v, u])) {
                    (Some(one), Some(other)) if one.len() == 1 && other.len() == 1 => {
                        other.first().copied()
                    }
                    _ => None,
                };
                let flat = |n: usize| -> Result<bool> {
                    let t = *mesh.triangles.get(n).ok_or(CombineError::Internal)?;
                    let [a, b, c] = [place(t[0])?, place(t[1])?, place(t[2])?];
                    let across = (b - a).cross(c - a);
                    let far = |p: Vec3| (p - origin).dot(normal).abs() > noise * normal.length();
                    Ok(across.dot(normal) > 0.0 && !far(a) && !far(b) && !far(c))
                };
                match next {
                    Some(next) if seen.get(next) == Some(&Some(start)) => {}
                    Some(next) if seen.get(next) == Some(&None) && flat(next)? => open.push(next),
                    _ => outline.push([u, v]),
                }
            }
        }
        outline.sort_unstable();
        let mut other: Vec<Edge> = outline.iter().map(|[u, v]| [*v, *u]).collect();
        other.sort_unstable();
        let (Some(first), Some(opposite)) = (outline.first(), other.first()) else {
            continue;
        };
        let list = found.entry(*opposite).or_default();
        let back = list
            .iter_mut()
            .find(|flat| flat.as_ref().is_some_and(|(round, _)| *round == other))
            .and_then(Option::take);
        if let Some((_, back)) = back {
            gone.extend(patch);
            gone.extend(back);
        } else {
            found
                .entry(*first)
                .or_default()
                .push(Some((outline, patch)));
        }
    }
    if gone.is_empty() {
        return Ok(());
    }
    stop(cancel)?;
    let mut n = 0;
    mesh.triangles.retain(|_| (!gone.contains(&n), n += 1).0);
    n = 0;
    mesh.sources.retain(|_| (!gone.contains(&n), n += 1).0);
    let sides = mesh.triangles.iter().flat_map(|t| edges(*t));
    let sides = sides.map(|e| (undirected(e), e == undirected(e))).collect();
    mesh.touching = matched(sides).map_err(|_| CombineError::Internal)?;
    // Corners only the walls had.
    let mut now: Vec<Option<u32>> = vec![None; mesh.positions.len()];
    let mut positions = Vec::new();
    for id in mesh.triangles.iter_mut().flatten() {
        let slot = now.get_mut(*id as usize).ok_or(CombineError::Internal)?;
        *id = if let Some(new) = slot {
            *new
        } else {
            let new = u32::try_from(positions.len()).map_err(|_| CombineError::Internal)?;
            let p = mesh.positions.get(*id as usize);
            positions.push(*p.ok_or(CombineError::Internal)?);
            *slot = Some(new);
            new
        };
    }
    mesh.positions = positions;
    Ok(())
}

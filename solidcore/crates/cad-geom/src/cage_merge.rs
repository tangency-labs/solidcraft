//! Merges two rims of a cage of controls into one, so that the faces on both sides share the
//! edges where the two rims were.
//!
//! A rim is a run of open edges, the edges with a face on one side only: a whole opening or a
//! stretch of one. Both rims have the same number of edges. Their controls are paired one to one
//! along the runs, and each pair becomes one control: halfway between the two, or where either of
//! them was. A face runs along its edges in one direction, and two faces that share an edge run
//! along it in opposite directions. So two rims of one piece pair in one way only: against each
//! other's direction. Two rims of separate pieces also pair the other way round, and the piece
//! of the second rim is then turned over. Of the pairings the layout allows, the one with the
//! least sum of squared distances between the paired controls is taken; between two whole
//! openings that includes every rotation. Of pairings that are exactly as near, the one that
//! turns nothing over is taken, and between rotations the first along the second opening from its
//! lowest control.
//!
//! [`nearest`] finds the second rim for a first one: the stretch of the openings of another part
//! of the cage that lies nearest by the same measure. [`runs`] sorts edges into the rims they
//! make.
//!
//! Where a refusal names controls, they are those of the cage before the merge, and a merged pair
//! goes by its control on the first rim.
//!
//! Plain maths on the controls and their faces, with no kernel.
use std::collections::{BTreeMap, BTreeSet};

pub use crate::cage_symmetry::Cage;
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;

#[cfg(test)]
mod tests;

/// The most edges of one rim.
pub const MAX_RIM: usize = 2048;
/// The most pairs of controls [`nearest`] measures.
const NEAREST_WORK: usize = 50_000_000;
/// A face has no area when it spans at most this part of the square on its longest side.
pub const NO_AREA: f64 = 1e-9;

/// Where a merged pair of controls goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Keep {
    /// Halfway between the two.
    #[default]
    Middle,
    /// Where the control of the first rim was.
    First,
    /// Where the control of the second rim was.
    Second,
}

/// A cage with two of its rims merged.
#[derive(Clone, Debug, PartialEq)]
pub struct Merged {
    /// The controls. A merged pair has the place of its first control in the cage it came from;
    /// the controls after a dropped one move up.
    pub points: Vec<Vec3>,
    /// The corners of each face, in the order of the faces of the cage it came from.
    pub faces: Vec<Vec<usize>>,
    /// For each control of the cage it came from, the control it is now.
    pub map: Vec<usize>,
    /// The merged pairs along the first rim, as controls of the cage they came from: that of the
    /// first rim, then that of the second. A control both rims end at is no pair.
    pub pairs: Vec<[usize; 2]>,
    /// The largest distance between the two controls of a pair before.
    pub gap: f64,
    /// Whether the piece of the second rim was turned over, every face of it reversed.
    pub flipped: bool,
}

/// Why two rims were not merged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unmerged {
    /// The faces are no surface: a corner that is no control, a face with fewer than three
    /// corners, an edge with a third face or with two faces along it in the same direction, a
    /// control at which two openings touch, or a control of a rim that is no finite point.
    Layout,
    /// A rim has no edge.
    Empty {
        /// Whether it is the first rim.
        first: bool,
    },
    /// These two controls are not the ends of an open edge.
    NotOpen {
        /// The two controls.
        edge: [usize; 2],
    },
    /// The edges of a rim are not one run along one opening.
    Apart {
        /// Whether it is the first rim.
        first: bool,
    },
    /// A rim has more than [`MAX_RIM`] edges.
    TooLong {
        /// Whether it is the first rim.
        first: bool,
    },
    /// This edge is in both rims.
    Shared {
        /// Its two controls.
        edge: [usize; 2],
    },
    /// One rim is a whole opening and the other is a stretch with two ends.
    Ends {
        /// Whether the first rim is the whole opening.
        first_closed: bool,
    },
    /// The rims have different numbers of edges.
    Uneven {
        /// The edges of the first rim.
        first: usize,
        /// The edges of the second rim.
        second: usize,
    },
    /// These two controls would become one, but they are corners of one face, which would lose
    /// a side.
    Collapsed {
        /// The two controls.
        points: [usize; 2],
    },
    /// The edge between these two controls would have more than two faces, or two faces along it
    /// in the same direction.
    Overlapping {
        /// The two controls, the lower one first.
        edge: [usize; 2],
    },
    /// Two faces would have the same corners.
    Doubled {
        /// The corners, ascending.
        corners: Vec<usize>,
    },
    /// The faces around this control would not be one fan.
    Pinched {
        /// The control.
        point: usize,
    },
    /// A merged control would lie exactly where a control it shares an edge with lies, and that
    /// edge would have no length.
    NoLength {
        /// The two controls of the edge, the lower one first.
        edge: [usize; 2],
    },
    /// A face with a merged control would have no area and has one now: its corners would lie on
    /// one line, or so nearly that it spans at most [`NO_AREA`] of the square on its longest side.
    NoArea {
        /// The corners of the face, in its order.
        corners: Vec<usize>,
    },
    /// No opening the search may use has a stretch of the wanted kind.
    NoStretch {
        /// The edges of the first rim.
        edges: usize,
        /// Whether the first rim is a whole opening.
        closed: bool,
        /// The numbers of edges of the openings searched, ascending.
        rims: Vec<usize>,
    },
    /// The search reached its work limit.
    TooMuchWork,
}

/// Merges the rim of the open edges `second` into the rim of the open edges `first`. Each edge is
/// given by its two controls, in any order, and the edges of a rim in any order.
pub fn merged(
    cage: Cage<'_>,
    first: &[[usize; 2]],
    second: &[[usize; 2]],
    keep: Keep,
) -> Result<Merged, Unmerged> {
    let open = Open::of(cage)?;
    let a = open.rim(first, true)?;
    let b = open.rim(second, false)?;
    if let Some(&from) = a
        .starts()
        .find(|from| b.starts().any(|other| other == *from))
    {
        return Err(Unmerged::Shared {
            edge: [from, open.after(from).unwrap_or(from)],
        });
    }
    if a.closed != b.closed {
        return Err(Unmerged::Ends {
            first_closed: a.closed,
        });
    }
    if a.edges() != b.edges() {
        return Err(Unmerged::Uneven {
            first: a.edges(),
            second: b.edges(),
        });
    }
    let mut pieces = Pieces::of(cage);
    let turned = pieces.piece(a.points.first()) != pieces.piece(b.points.first());
    let last = b.points.len().saturating_sub(1);
    let mut best: Option<Lined> = None;
    for forward in [false, true] {
        if forward && !turned {
            continue;
        }
        // A stretch pairs end to end: against its direction from its far end.
        let starts = match (b.closed, forward) {
            (true, _) => 0..=last,
            (false, true) => 0..=0,
            (false, false) => last..=last,
        };
        for start in starts {
            let lined = Lined::of(cage.points, &a.points, &b.points, start, forward)?;
            if best.as_ref().is_none_or(|best| lined.spread < best.spread) {
                best = Some(lined);
            }
        }
    }
    let lined = best.ok_or(Unmerged::Layout)?;
    let pairs: Vec<[usize; 2]> = (0..a.points.len())
        .filter_map(|i| Some([*a.points.get(i)?, lined.partner(&b.points, i)?]))
        .collect();
    let second_piece = pieces.piece(b.points.first());
    let flip = |face: &[usize]| lined.forward && pieces.piece(face.first()) == second_piece;
    let mut merged = joined(cage, &pairs, keep, flip)?;
    merged.flipped = lined.forward;
    Ok(merged)
}

/// The stretch of open edges that lies nearest the rim of the open edges `first`, to merge with
/// it: among the openings whose controls all have the index `from` or a higher one, a stretch
/// with as many edges, or a whole opening for a whole opening. Nearest is the least sum of
/// squared distances between the controls as [`merged`] would pair them.
pub fn nearest(
    cage: Cage<'_>,
    first: &[[usize; 2]],
    from: usize,
) -> Result<Vec<[usize; 2]>, Unmerged> {
    let open = Open::of(cage)?;
    let a = open.rim(first, true)?;
    let mut pieces = Pieces::of(cage);
    let own = pieces.piece(a.points.first());
    let loops = open.loops(from)?;
    let mut work = 0_usize;
    // The least spread, with its opening, the start of the stretch along it and its direction.
    let mut best: Option<(Lined, usize)> = None;
    for (at, rim) in loops.iter().enumerate() {
        let fits = if a.closed {
            rim.len() == a.points.len()
        } else {
            rim.len() >= a.points.len()
        };
        if !fits {
            continue;
        }
        let turned = pieces.piece(rim.first()) != own;
        for forward in [false, true] {
            if forward && !turned {
                continue;
            }
            for start in 0..rim.len() {
                work = work.saturating_add(a.points.len());
                if work > NEAREST_WORK {
                    return Err(Unmerged::TooMuchWork);
                }
                let lined = Lined::of(cage.points, &a.points, rim, start, forward)?;
                if best
                    .as_ref()
                    .is_none_or(|(best, _)| lined.spread < best.spread)
                {
                    best = Some((lined, at));
                }
            }
        }
    }
    let Some((lined, at)) = best else {
        let mut rims: Vec<usize> = loops.iter().map(Vec::len).collect();
        rims.sort_unstable();
        return Err(Unmerged::NoStretch {
            edges: a.edges(),
            closed: a.closed,
            rims,
        });
    };
    let rim = loops.get(at).ok_or(Unmerged::Layout)?;
    let stretch: Vec<usize> = (0..a.points.len())
        .filter_map(|i| lined.partner(rim, i))
        .collect();
    let ends = stretch.iter().zip(stretch.iter().skip(1));
    let mut edges: Vec<[usize; 2]> = ends.map(|(&p, &q)| [p, q]).collect();
    if let (true, Some(&last), Some(&start)) = (a.closed, stretch.last(), stretch.first()) {
        edges.push([last, start]);
    }
    Ok(edges)
}

/// The runs of open edges among `edges`: each a stretch of one opening or a whole opening, with
/// its edges as they were given and in order along the opening, a whole opening from its lowest
/// control. The run with the edge given first comes first. What is no open edge is left out, and
/// an edge given twice counts once.
pub fn runs(cage: Cage<'_>, edges: &[[usize; 2]]) -> Result<Vec<Vec<[usize; 2]>>, Unmerged> {
    let open = Open::of(cage)?;
    // Each picked edge by the control it starts at: its place among the given ones, and as given.
    let mut picked = BTreeMap::new();
    for (given, &[a, b]) in edges.iter().enumerate() {
        let from = if open.after(a) == Some(b) {
            a
        } else if open.after(b) == Some(a) {
            b
        } else {
            continue;
        };
        picked.entry(from).or_insert((given, [a, b]));
    }
    // A stretch starts at the edge with no picked edge before it. What is left when the stretches
    // are taken are whole openings.
    let leads = |from: &usize| {
        let back = open.before.get(*from).copied().flatten();
        back.is_none_or(|back| !picked.contains_key(&back))
    };
    let mut stretches = picked.keys().copied().filter(leads);
    let mut left: BTreeSet<usize> = picked.keys().copied().collect();
    let mut runs = Vec::new();
    while let Some(start) = stretches.next().or_else(|| left.first().copied()) {
        let mut first = usize::MAX;
        let mut run = Vec::new();
        let mut at = start;
        while left.remove(&at) {
            if let Some(&(given, edge)) = picked.get(&at) {
                first = first.min(given);
                run.push(edge);
            }
            let Some(next) = open.after(at) else { break };
            at = next;
        }
        if !run.is_empty() {
            runs.push((first, run));
        }
    }
    runs.sort_by_key(|&(first, _)| first);
    Ok(runs.into_iter().map(|(_, run)| run).collect())
}

/// The open edges of a cage: each runs from one control to the next along its only face.
struct Open {
    /// For each control, the control its open edge runs to.
    next: Vec<Option<usize>>,
    /// For each control, the control the open edge to it comes from.
    before: Vec<Option<usize>>,
}

impl Open {
    fn of(cage: Cage<'_>) -> Result<Open, Unmerged> {
        let count = cage.points.len();
        let sides = sides(cage.faces, count)?;
        let mut next = vec![None; count];
        let mut before = vec![None; count];
        for &(a, b) in &sides {
            if sides.contains(&(b, a)) {
                continue;
            }
            let (out, back) = (next.get_mut(a), before.get_mut(b));
            let (Some(out @ None), Some(back @ None)) = (out, back) else {
                return Err(Unmerged::Layout);
            };
            *out = Some(b);
            *back = Some(a);
        }
        Ok(Open { next, before })
    }

    fn after(&self, point: usize) -> Option<usize> {
        self.next.get(point).copied().flatten()
    }

    /// The run the given open edges make, along their direction.
    fn rim(&self, edges: &[[usize; 2]], first: bool) -> Result<Rim, Unmerged> {
        let mut picked = BTreeSet::new();
        for &[a, b] in edges {
            let from = if self.after(a) == Some(b) {
                a
            } else if self.after(b) == Some(a) {
                b
            } else {
                return Err(Unmerged::NotOpen { edge: [a, b] });
            };
            picked.insert(from);
        }
        if picked.len() > MAX_RIM {
            return Err(Unmerged::TooLong { first });
        }
        let apart = Unmerged::Apart { first };
        // A run starts at the edge with no picked edge before it; a whole opening has no such.
        let leads = |&from: &usize| {
            let back = self.before.get(from).copied().flatten();
            back.is_none_or(|back| !picked.contains(&back))
        };
        let mut leading = picked.iter().copied().filter(leads);
        let (start, closed) = match (leading.next(), leading.next()) {
            (Some(start), None) => (start, false),
            (None, _) => (*picked.first().ok_or(Unmerged::Empty { first })?, true),
            (Some(_), Some(_)) => return Err(apart),
        };
        let mut points = vec![start];
        let mut at = start;
        for _ in 0..picked.len() {
            if !picked.contains(&at) || (at == start && points.len() > 1) {
                return Err(apart);
            }
            at = self.after(at).ok_or(Unmerged::Layout)?;
            points.push(at);
        }
        if closed && points.pop() != Some(start) {
            return Err(apart);
        }
        Ok(Rim { points, closed })
    }

    /// The openings whose controls all have the index `from` or a higher one, each as its controls
    /// along its direction from its lowest one.
    fn loops(&self, from: usize) -> Result<Vec<Vec<usize>>, Unmerged> {
        let mut seen = vec![false; self.next.len()];
        let mut loops = Vec::new();
        for start in 0..self.next.len() {
            if self.after(start).is_none() || seen.get(start) != Some(&false) {
                continue;
            }
            let mut points = Vec::new();
            let mut at = start;
            loop {
                *seen.get_mut(at).ok_or(Unmerged::Layout)? = true;
                points.push(at);
                at = self.after(at).ok_or(Unmerged::Layout)?;
                if at == start {
                    break;
                }
                if seen.get(at) != Some(&false) {
                    return Err(Unmerged::Layout);
                }
            }
            if start >= from {
                loops.push(points);
            }
        }
        Ok(loops)
    }
}

/// A run of open edges: its controls along the direction of the edges. A whole opening lists each
/// control once, a stretch lists both its ends.
struct Rim {
    points: Vec<usize>,
    closed: bool,
}

impl Rim {
    fn edges(&self) -> usize {
        self.points.len() - usize::from(!self.closed)
    }

    /// The controls its edges start at.
    fn starts(&self) -> impl Iterator<Item = &usize> {
        self.points.iter().take(self.edges())
    }
}

/// One way to pair the controls of a run with those of another: control `i` of the first with the
/// one `i` steps from `start` in the second, along its direction or against it, around the end.
struct Lined {
    start: usize,
    forward: bool,
    /// The sum of the squared distances between the paired controls.
    spread: f64,
}

impl Lined {
    fn of(
        points: &[Vec3],
        a: &[usize],
        b: &[usize],
        start: usize,
        forward: bool,
    ) -> Result<Lined, Unmerged> {
        let mut lined = Lined {
            start,
            forward,
            spread: 0.0,
        };
        for (i, &p) in a.iter().enumerate() {
            let q = lined.partner(b, i).ok_or(Unmerged::Layout)?;
            let (p, q) = (points.get(p), points.get(q));
            let (Some(&p), Some(&q)) = (p, q) else {
                return Err(Unmerged::Layout);
            };
            lined.spread += (p - q).len2();
        }
        if lined.spread.is_finite() {
            Ok(lined)
        } else {
            Err(Unmerged::Layout)
        }
    }

    /// The control of the run `b` that control `i` of the first run is paired with.
    fn partner(&self, b: &[usize], i: usize) -> Option<usize> {
        let count = b.len();
        let step = i.checked_rem(count)?;
        let at = if self.forward {
            self.start + step
        } else {
            self.start + count - step
        };
        b.get(at.checked_rem(count)?).copied()
    }
}

/// The pieces of a cage: controls joined by faces.
struct Pieces(Vec<usize>);

impl Pieces {
    fn of(cage: Cage<'_>) -> Pieces {
        let mut pieces = Pieces((0..cage.points.len()).collect());
        for face in cage.faces {
            for (&a, &b) in face.iter().zip(face.iter().skip(1)) {
                let (a, b) = (pieces.root(a), pieces.root(b));
                if let Some(up) = pieces.0.get_mut(a.max(b)) {
                    *up = a.min(b);
                }
            }
        }
        pieces
    }

    fn root(&mut self, mut point: usize) -> usize {
        while let Some(&up) = self.0.get(point) {
            if up == point {
                break;
            }
            let over = self.0.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.0.get_mut(point) {
                *slot = over;
            }
            point = up;
        }
        point
    }

    fn piece(&mut self, point: Option<&usize>) -> Option<usize> {
        point.map(|&point| self.root(point))
    }
}

/// The sides of all faces, each from one corner to the next. `Err` for a face that is none or a
/// side that two faces run along in the same direction.
fn sides(faces: &[Vec<usize>], count: usize) -> Result<BTreeSet<(usize, usize)>, Unmerged> {
    let mut sides = BTreeSet::new();
    for face in faces {
        if face.len() < 3 || face.iter().any(|&corner| corner >= count) {
            return Err(Unmerged::Layout);
        }
        let around = face.iter().zip(face.iter().cycle().skip(1));
        for (&a, &b) in around {
            if a == b || !sides.insert((a, b)) {
                return Err(Unmerged::Layout);
            }
        }
    }
    Ok(sides)
}

/// The cage with each pair of controls made one, and the faces `flip` names reversed.
fn joined(
    cage: Cage<'_>,
    pairs: &[[usize; 2]],
    keep: Keep,
    mut flip: impl FnMut(&[usize]) -> bool,
) -> Result<Merged, Unmerged> {
    let count = cage.points.len();
    let mut placed = cage.points.to_vec();
    // The control each control becomes, and the control dropped for each kept one.
    let mut onto: Vec<usize> = (0..count).collect();
    let mut dropped = BTreeMap::new();
    let mut met = BTreeSet::new();
    let mut gap = 0.0_f64;
    let mut merged = Vec::new();
    for &[p, q] in pairs {
        if !met.insert(p) || (p != q && !met.insert(q)) {
            return Err(Unmerged::Layout);
        }
        if p == q {
            continue;
        }
        let (Some(&at), Some(&other)) = (cage.points.get(p), cage.points.get(q)) else {
            return Err(Unmerged::Layout);
        };
        gap = gap.max(at.dist(other));
        let to = match keep {
            Keep::Middle => at.lerp(other, 0.5),
            Keep::First => at,
            Keep::Second => other,
        };
        *placed.get_mut(p).ok_or(Unmerged::Layout)? = to;
        *onto.get_mut(q).ok_or(Unmerged::Layout)? = p;
        dropped.insert(p, q);
        merged.push([p, q]);
    }
    let mut faces = Vec::with_capacity(cage.faces.len());
    let mut corner_sets = BTreeSet::new();
    let mut sides = BTreeSet::new();
    for face in cage.faces {
        let mut corners: Vec<usize> = face.iter().filter_map(|&v| onto.get(v).copied()).collect();
        if corners.len() != face.len() {
            return Err(Unmerged::Layout);
        }
        if flip(face) {
            corners.reverse();
        }
        let mut sorted = corners.clone();
        sorted.sort_unstable();
        let twice = sorted.iter().zip(sorted.iter().skip(1));
        if let Some((&p, _)) = twice.clone().find(|(p, q)| p == q) {
            let q = dropped.get(&p).copied().ok_or(Unmerged::Layout)?;
            return Err(Unmerged::Collapsed { points: [p, q] });
        }
        for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            if !sides.insert((a, b)) {
                return Err(Unmerged::Overlapping {
                    edge: [a.min(b), a.max(b)],
                });
            }
        }
        if !corner_sets.insert(sorted.clone()) {
            return Err(Unmerged::Doubled { corners: sorted });
        }
        faces.push(corners);
    }
    if let Some(point) = pinched(&faces, count) {
        return Err(Unmerged::Pinched { point });
    }
    // A merged control that lands on a neighbour leaves the edge between the two no length.
    for face in &faces {
        for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
            let moved = dropped.contains_key(&a) || dropped.contains_key(&b);
            if moved && placed.get(a) == placed.get(b) {
                return Err(Unmerged::NoLength {
                    edge: [a.min(b), a.max(b)],
                });
            }
        }
    }
    // Merged controls that land in line with the other corners of a face leave it all its sides
    // and no area. A face that had none before is left as it was found.
    for (before, face) in cage.faces.iter().zip(&faces) {
        if no_area(&placed, face) && !no_area(cage.points, before) {
            return Err(Unmerged::NoArea {
                corners: face.clone(),
            });
        }
    }
    // The dropped controls go, and the ones after them move up.
    let mut kept = 0;
    let mut map = vec![0; count];
    let mut points = Vec::with_capacity(count.saturating_sub(dropped.len()));
    for (v, (&to, &at)) in onto.iter().zip(&placed).enumerate() {
        if to == v {
            *map.get_mut(v).ok_or(Unmerged::Layout)? = kept;
            kept += 1;
            points.push(at);
        }
    }
    for (v, &to) in onto.iter().enumerate() {
        if to != v {
            *map.get_mut(v).ok_or(Unmerged::Layout)? = map.get(to).copied().unwrap_or_default();
        }
    }
    for corner in faces.iter_mut().flatten() {
        *corner = map.get(*corner).copied().ok_or(Unmerged::Layout)?;
    }
    Ok(Merged {
        points,
        faces,
        map,
        pairs: merged,
        gap,
        flipped: false,
    })
}

/// Whether a face has no area: its corners lie on one line, or so nearly that it spans at most
/// [`NO_AREA`] of the square on its longest side. The area is that of the triangles from the
/// first corner to each side beyond it, each counted as it is, so a face folded over itself
/// still has one.
fn no_area(points: &[Vec3], face: &[usize]) -> bool {
    let mut corners = face.iter().filter_map(|&v| points.get(v).copied());
    let Some(first) = corners.next() else {
        return true;
    };
    let mut twice = 0.0;
    let mut longest = 0.0_f64;
    let mut before: Option<Vec3> = None;
    for corner in corners {
        let now = corner - first;
        if let Some(before) = before {
            twice += before.cross(now).len();
            longest = longest.max((now - before).len2());
        } else {
            longest = longest.max(now.len2());
        }
        before = Some(now);
    }
    if let Some(last) = before {
        longest = longest.max(last.len2());
    }
    twice <= 2.0 * NO_AREA * longest
}

/// The lowest control whose faces are not one fan: going from face to face across the edges at
/// the control does not reach them all. The sides of the faces are all different.
fn pinched(faces: &[Vec<usize>], count: usize) -> Option<usize> {
    // For each control, the corner after it in a face by the corner before it.
    let mut around: Vec<BTreeMap<usize, usize>> = vec![BTreeMap::new(); count];
    for face in faces {
        let corners = face.len();
        for (i, &corner) in face.iter().enumerate() {
            let before = face.get((i + corners - 1).checked_rem(corners)?)?;
            let after = face.get((i + 1).checked_rem(corners)?)?;
            around.get_mut(corner)?.insert(*before, *after);
        }
    }
    around.iter().position(|fan| {
        // A fan with open ends starts at the corner no face comes to; a closed one anywhere.
        let ends: BTreeSet<usize> = fan.values().copied().collect();
        let Some(start) = fan
            .keys()
            .find(|v| !ends.contains(v))
            .or_else(|| fan.keys().next())
        else {
            return false;
        };
        let mut reached = 0;
        let mut at = *start;
        while let Some(&next) = fan.get(&at) {
            reached += 1;
            at = next;
            if at == *start || reached == fan.len() {
                break;
            }
        }
        reached != fan.len()
    })
}

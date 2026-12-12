//! Which control of a cage a mirror carries onto which, read from the face layout.
//!
//! A mirror carries every face onto a face and reverses the order of its corners. One face and its
//! image fix the images of the neighbours through the shared edges, so one start decides a whole
//! connected shell, or carries it onto another one (two separate wing halves). The positions only
//! choose between the starts the layout allows. That is why a cage with one side pulled far out, or
//! a plane tilted against the layout, still pairs every control with its counterpart.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::Cage;
use cad_geom::ring::around;
use cad_geom::symmetry::MirrorPlane;
use cad_geom::vec_geom::Vec3Geom;
use cad_values::Vec3;

/// Faces of each shell tried as the image of a start, nearest first.
const IMAGES: usize = 8;
/// A control this close to the plane lies on it.
pub(super) const ON_FIXED: f64 = 1e-9;
/// Pairings are compared by how many controls miss their partner by more than this, in mm. It is not
/// the tolerance of the command, which only counts in the report.
const MISSED: f64 = 0.01;
/// What one command may spend: faces looked at for an image, corners visited and links undone.
const MAX_WORK: usize = 200_000_000;

/// The controls a mirror carries onto each other.
#[derive(Debug)]
pub(super) struct Pairing {
    /// The control each control is carried onto; its own for one that belongs on the plane.
    pub partners: Vec<usize>,
    /// The controls of the half on the side of the normal, by layout: some may have strayed across.
    pub upper: Vec<bool>,
    /// The controls joined to each control by an edge.
    pub neighbours: Vec<Vec<usize>>,
}

/// Why no pairing was found.
#[derive(Debug, PartialEq)]
pub(super) enum Unpaired {
    /// The layout is not mirrored.
    Layout,
    /// The work limit was reached first.
    Work,
}

/// What is left to spend; `None` once a step did not fit.
pub(super) struct Work(Option<usize>);

impl Work {
    pub(super) fn new() -> Self {
        Self(Some(MAX_WORK))
    }
    fn spend(&mut self, units: usize) -> Option<()> {
        self.0 = self.0.and_then(|left| left.checked_sub(units));
        self.0.map(drop)
    }
}

/// Pairs the controls of a valid cage, shell by shell. Of the pairings the layout allows, the one
/// with the fewest controls of the shell that miss their partner wins, then the smallest total miss.
/// That one is the mirror of the layout: when its halves meet beside the plane, the layout is
/// mirrored about another plane and not about this one.
pub(super) fn pair(
    cage: Cage<'_>,
    plane: &MirrorPlane,
    work: &mut Work,
) -> Result<Pairing, Unpaired> {
    let mut search = Search::new(cage, plane, work);
    let mut upper = vec![false; cage.points.len()];
    let shells = search.shells();
    for (id, shell) in shells.iter().enumerate() {
        search.seat(id, shell);
    }
    for shell in &shells {
        // A shell carried onto another one has decided both.
        if shell
            .first()
            .is_some_and(|&face| search.faces.image(face).is_some())
        {
            continue;
        }
        let best = search.best(shell);
        if search.work.0.is_none() {
            return Err(Unpaired::Work);
        }
        let best = best.filter(|best| !best.aside).ok_or(Unpaired::Layout)?;
        for &v in &best.upper {
            if let Some(slot) = upper.get_mut(v) {
                *slot = true;
            }
        }
        search.keep(best).ok_or(Unpaired::Layout)?;
    }
    let partners = search
        .controls
        .image
        .into_iter()
        .collect::<Option<_>>()
        .ok_or(Unpaired::Layout)?;
    Ok(Pairing {
        partners,
        upper,
        neighbours: search.neighbours,
    })
}

/// Which item goes onto which, and back. The log lets a trial be taken back.
struct Links {
    image: Vec<Option<usize>>,
    log: Vec<(usize, usize)>,
}

impl Links {
    fn new(count: usize) -> Self {
        Self {
            image: vec![None; count],
            log: Vec::new(),
        }
    }
    fn image(&self, from: usize) -> Option<usize> {
        *self.image.get(from)?
    }
    /// Links `from` and `to`: whether that is new, or `None` when one of them goes elsewhere.
    fn link(&mut self, from: usize, to: usize) -> Option<bool> {
        match (self.image(from), self.image(to)) {
            (Some(known), _) if known == to => return Some(false),
            (None, None) => {}
            _ => return None,
        }
        self.set(from, to)?;
        Some(true)
    }
    fn set(&mut self, from: usize, to: usize) -> Option<()> {
        *self.image.get_mut(from)? = Some(to);
        *self.image.get_mut(to)? = Some(from);
        self.log.push((from, to));
        Some(())
    }
    fn undo(&mut self) {
        while let Some((from, to)) = self.log.pop() {
            for item in [from, to] {
                if let Some(image) = self.image.get_mut(item) {
                    *image = None;
                }
            }
        }
    }
}

/// How many controls miss their partner, and the total miss.
type Score = (usize, f64);

/// A pairing of one shell that fits.
struct Trial {
    controls: Vec<(usize, usize)>,
    faces: Vec<(usize, usize)>,
    score: Score,
    upper: Vec<usize>,
    /// Whether the halves meet beside the plane.
    aside: bool,
}

/// `face` goes onto `image`, its corner `i` onto corner `offset - i`.
struct Start {
    face: usize,
    image: usize,
    offset: usize,
}

/// Where a face lies in its shell.
#[derive(Clone, Copy, Default)]
struct Seat {
    shell: usize,
    /// Its centre from the middle of the shell.
    arm: Vec3,
}

struct Search<'a> {
    cage: Cage<'a>,
    plane: &'a MirrorPlane,
    work: &'a mut Work,
    /// Directed edge to the face that holds it and the corner it starts from.
    half_edges: BTreeMap<(usize, usize), (usize, usize)>,
    neighbours: Vec<Vec<usize>>,
    centres: Vec<Vec3>,
    seats: Vec<Seat>,
    /// How many faces meet at each corner of a face, ascending. A symmetry keeps it.
    valences: Vec<Vec<usize>>,
    controls: Links,
    faces: Links,
    /// Of the running trial.
    score: Score,
}

impl<'a> Search<'a> {
    fn new(cage: Cage<'a>, plane: &'a MirrorPlane, work: &'a mut Work) -> Self {
        let mut half_edges = BTreeMap::new();
        let mut neighbours = vec![BTreeSet::new(); cage.points.len()];
        let mut valence = vec![0_usize; cage.points.len()];
        for (id, face) in cage.faces.iter().enumerate() {
            for (at, (&a, &b)) in around(face).enumerate() {
                half_edges.insert((a, b), (id, at));
                for (v, w) in [(a, b), (b, a)] {
                    if let Some(joined) = neighbours.get_mut(v) {
                        joined.insert(w);
                    }
                }
                if let Some(count) = valence.get_mut(a) {
                    *count += 1;
                }
            }
        }
        let corners = |face: &Vec<usize>| {
            let mut out: Vec<usize> = face
                .iter()
                .filter_map(|&v| valence.get(v).copied())
                .collect();
            out.sort_unstable();
            out
        };
        let centre = |face: &Vec<usize>| mean(face.iter().filter_map(|&v| cage.points.get(v)));
        Self {
            cage,
            plane,
            work,
            half_edges,
            neighbours: neighbours
                .into_iter()
                .map(|joined| joined.into_iter().collect())
                .collect(),
            centres: cage.faces.iter().map(centre).collect(),
            seats: vec![Seat::default(); cage.faces.len()],
            valences: cage.faces.iter().map(corners).collect(),
            controls: Links::new(cage.points.len()),
            faces: Links::new(cage.faces.len()),
            score: (0, 0.0),
        }
    }

    /// The faces joined through edges, shell by shell.
    fn shells(&self) -> Vec<Vec<usize>> {
        let mut seen = vec![false; self.cage.faces.len()];
        let mut out = Vec::new();
        for first in 0..self.cage.faces.len() {
            let (mut shell, mut open) = (Vec::new(), vec![first]);
            while let Some(id) = open.pop() {
                let (Some(seen), Some(face)) = (seen.get_mut(id), self.cage.faces.get(id)) else {
                    continue;
                };
                if !std::mem::replace(seen, true) {
                    shell.push(id);
                    open.extend(
                        around(face)
                            .filter_map(|(&a, &b)| self.half_edges.get(&(b, a)))
                            .map(|&(twin, _)| twin),
                    );
                }
            }
            if !shell.is_empty() {
                out.push(shell);
            }
        }
        out
    }

    fn seat(&mut self, shell: usize, faces: &[usize]) {
        let middle = mean(faces.iter().filter_map(|&face| self.centres.get(face)));
        for &face in faces {
            if let (Some(seat), Some(&centre)) = (self.seats.get_mut(face), self.centres.get(face))
            {
                *seat = Seat {
                    shell,
                    arm: centre - middle,
                };
            }
        }
    }

    /// Whether a shell can be its own image: it has controls on both sides of the plane.
    fn astride(&self, shell: &[usize]) -> bool {
        let faces = shell.iter().filter_map(|&face| self.cage.faces.get(face));
        let points = faces.flatten().filter_map(|&v| self.cage.points.get(v));
        let mut heights = points.map(|&p| self.plane.height(p));
        heights.clone().any(|h| h > ON_FIXED) && heights.any(|h| h < -ON_FIXED)
    }

    /// The best pairing of a shell. It starts from the faces with the rarest corners, which have the
    /// fewest images: the one nearest the plane and the farthest one. `None` when none fits
    /// or the work runs out.
    fn best(&mut self, shell: &[usize]) -> Option<Trial> {
        let mut alike: BTreeMap<&Vec<usize>, Vec<usize>> = BTreeMap::new();
        for &face in shell {
            alike
                .entry(self.valences.get(face)?)
                .or_default()
                .push(face);
        }
        let (corners, rarest) = alike.into_iter().min_by_key(|(_, faces)| faces.len())?;
        let corners = corners.clone();
        let starts = by_distance(rarest, |id| {
            Some(self.plane.height(*self.centres.get(id)?).abs())
        });
        let astride = self.astride(shell);
        let mut best: Option<Trial> = None;
        for (at, &face) in starts.iter().enumerate() {
            if at > 0 && at + 1 < starts.len() {
                continue;
            }
            for image in self.images(face, &corners)? {
                let own = self.seats.get(image)?.shell == self.seats.get(face)?.shell;
                if own && !astride {
                    continue;
                }
                for offset in 0..corners.len() {
                    let start = Start {
                        face,
                        image,
                        offset,
                    };
                    let fits = self.grow(start, own, best.as_ref().map(|best| best.score.0));
                    let score = self.score;
                    if fits.is_some() && best.as_ref().is_none_or(|best| score < best.score) {
                        if let Some(upper) = self.halves() {
                            best = Some(Trial {
                                controls: self.controls.log.clone(),
                                faces: self.faces.log.clone(),
                                score,
                                aside: self.aside(&upper, !own),
                                upper,
                            });
                        }
                    }
                    self.work
                        .spend(self.controls.log.len() + self.faces.log.len())?;
                    self.controls.undo();
                    self.faces.undo();
                    self.score = (0, 0.0);
                }
            }
        }
        best
    }

    /// Faces with the same corners and no image yet, first those that lie in their shell where `face`
    /// is carried: a part that was moved as a whole keeps its place there.
    fn images(&mut self, face: usize, corners: &[usize]) -> Option<Vec<usize>> {
        self.work.spend(self.centres.len())?;
        let arm = self.plane.reflect_vector(self.seats.get(face)?.arm);
        let open = (0..self.centres.len())
            .filter(|&id| self.faces.image(id).is_none())
            .filter(|&id| self.valences.get(id).is_some_and(|other| other == corners));
        let mut sorted = by_distance(open, |id| Some(self.seats.get(id)?.arm.dist(arm)));
        let mut tried = BTreeMap::new();
        sorted.retain(|&id| {
            let tried = tried.entry(self.seats.get(id).map(|seat| seat.shell));
            *tried.and_modify(|tried| *tried += 1).or_insert(1) <= IMAGES
        });
        Some(sorted)
    }

    /// Links everything the start decides. `None` when the layout contradicts it, when more than
    /// `limit` controls miss, or when the work runs out.
    fn grow(&mut self, start: Start, own: bool, limit: Option<usize>) -> Option<()> {
        let cage = self.cage;
        let mut open = VecDeque::from([start]);
        while let Some(Start {
            face,
            image,
            offset,
        }) = open.pop_front()
        {
            if !self.faces.link(face, image)? {
                continue;
            }
            let (corners, onto) = (cage.faces.get(face)?, cage.faces.get(image)?);
            let n = corners.len();
            if onto.len() != n {
                return None;
            }
            self.work.spend(2 * n)?;
            for (i, &from) in corners.iter().enumerate() {
                self.assign(
                    from,
                    *onto.get((offset + n - i).checked_rem(n)?)?,
                    own,
                    limit,
                )?;
            }
            for (&a, &b) in around(corners) {
                let across = (self.controls.image(a)?, self.controls.image(b)?);
                match (self.half_edges.get(&(b, a)), self.half_edges.get(&across)) {
                    (Some(&(face, at_b)), Some(&(image, at))) => {
                        // The corner `at_b` goes onto the end of the edge that starts `at`.
                        open.push_back(Start {
                            face,
                            image,
                            offset: at + 1 + at_b,
                        });
                    }
                    (None, None) => {}
                    _ => return None,
                }
            }
        }
        Some(())
    }

    fn assign(&mut self, from: usize, to: usize, own: bool, limit: Option<usize>) -> Option<()> {
        if !self.controls.link(from, to)? {
            return Some(());
        }
        let (p, partner) = (*self.cage.points.get(from)?, *self.cage.points.get(to)?);
        // Between two controls of the shell a link stands for both.
        let count = if own && from != to { 2 } else { 1 };
        let miss = self.plane.reflect(p).dist(partner);
        self.score.1 += miss * count as f64;
        if miss > MISSED {
            self.score.0 += count;
        }
        limit
            .is_none_or(|limit| self.score.0 <= limit)
            .then_some(())
    }

    /// The half of the trial's controls on the side of the normal. A mirror splits a layout along the
    /// controls and edges it carries onto themselves; `None` when they do not split it, or when the
    /// halves lie beside each other along the plane instead of on either side.
    fn halves(&self) -> Option<Vec<usize>> {
        let height = |&v: &usize| {
            let p = self.cage.points.get(v);
            p.map_or(0.0, |&p| self.plane.height(p))
        };
        let mut first = BTreeMap::new();
        let (mut upper, mut lower) = (Vec::new(), Vec::new());
        for &(start, onto) in &self.controls.log {
            if start == onto || first.contains_key(&start) {
                continue;
            }
            let (mut half, mut images, mut next) = (vec![start], vec![onto], 0);
            first.extend([(start, true), (onto, false)]);
            while let Some(&v) = half.get(next) {
                next += 1;
                for &w in self.neighbours.get(v)? {
                    let image = self.controls.image(w)?;
                    if image == w || image == v {
                        continue;
                    }
                    match first.get(&w) {
                        Some(true) => {}
                        Some(false) => return None,
                        None => {
                            first.extend([(w, true), (image, false)]);
                            half.push(w);
                            images.push(image);
                        }
                    }
                }
            }
            let heights = || half.iter().map(height).zip(images.iter().map(height));
            let above = heights().filter(|(a, b)| a > b).count();
            if above < heights().filter(|(a, b)| a < b).count() {
                std::mem::swap(&mut half, &mut images);
            }
            upper.extend(half);
            lower.extend(images);
        }
        // Each half of a mirrored cage starts at the plane, so most of it lies closer to its median
        // distance than the medians lie to each other.
        let away = |half: &[usize], sign: f64| {
            let distances: Vec<f64> = half.iter().map(|v| sign * height(v)).collect();
            let middle = median(distances.clone())?;
            let depths: Vec<f64> = distances.iter().map(|d| (d - middle).abs()).collect();
            Some((middle, depths))
        };
        let (above, mut depths) = away(&upper, 1.0)?;
        let (below, others) = away(&lower, -1.0)?;
        depths.extend(others);
        (above + below > median(depths)?).then_some(upper)
    }

    /// Whether the halves of the trial meet beside the plane. They meet where a control is joined to
    /// its partner, or to a control that is its own partner. If of those controls the upper half has
    /// one above the plane and the lower half none below it, or the other way round, one half begins
    /// on the plane or beyond it: the layout is mirrored about a plane beside this one, and the
    /// pairing would move that half instead of mirroring it. Two separate shells (`apart`) meet
    /// nowhere, so all their controls count: a shell that lies wholly on the side of its image
    /// would be moved across the plane.
    fn aside(&self, upper: &[usize], apart: bool) -> bool {
        let height = |v: usize| {
            let p = self.cage.points.get(v);
            p.map_or(0.0, |&p| self.plane.height(p))
        };
        // Of each control of the upper half that meets the lower one, its height and its partner's.
        let meeting = |&v: &usize| {
            let image = self.controls.image(v)?;
            let mut joined = self.neighbours.get(v)?.iter();
            (apart || joined.any(|&w| w == image || self.controls.image(w) == Some(w)))
                .then(|| (height(v), height(image)))
        };
        let heights: Vec<(f64, f64)> = upper.iter().filter_map(meeting).collect();
        let above = heights.iter().any(|&(over, _)| over > ON_FIXED);
        let below = heights.iter().any(|&(_, under)| under < -ON_FIXED);
        above != below
    }

    fn keep(&mut self, trial: Trial) -> Option<()> {
        for (links, kept) in [
            (&mut self.controls, trial.controls),
            (&mut self.faces, trial.faces),
        ] {
            for (from, to) in kept {
                links.set(from, to)?;
            }
            links.log.clear();
        }
        Some(())
    }
}

fn mean<'a>(points: impl Iterator<Item = &'a Vec3>) -> Vec3 {
    let (sum, count) = points.fold((Vec3::ZERO, 0.0), |(s, n), &p| (s + p, n + 1.0));
    sum / count
}

/// Faces sorted by a distance, the first of equals first.
fn by_distance(
    faces: impl IntoIterator<Item = usize>,
    distance: impl Fn(usize) -> Option<f64>,
) -> Vec<usize> {
    let faces = faces.into_iter();
    let mut sorted: Vec<(f64, usize)> = faces
        .filter_map(|face| Some((distance(face)?, face)))
        .collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    sorted.into_iter().map(|(_, face)| face).collect()
}

/// The upper one of two in the middle.
fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Once the limit is reached the search stops with its own answer, not with "no such layout".
    #[test]
    fn the_work_limit_has_its_own_answer() {
        // A strip of eight quads along x, from -4 to 4.
        let points: Vec<Vec3> = (0..18)
            .map(|i| Vec3::new(f64::from(i / 2) - 4.0, f64::from(i % 2), 0.0))
            .collect();
        let faces: Vec<Vec<usize>> = (0..8)
            .map(|k| 2 * k)
            .map(|k| vec![k, k + 2, k + 3, k + 1])
            .collect();
        let cage = Cage {
            points: &points,
            faces: &faces,
        };
        let plane = MirrorPlane::new(Vec3::X, 0.0).unwrap();
        assert_eq!(
            pair(cage, &plane, &mut Work(Some(50))).unwrap_err(),
            Unpaired::Work
        );
        assert!(pair(cage, &plane, &mut Work(Some(100_000))).is_ok());
    }
}

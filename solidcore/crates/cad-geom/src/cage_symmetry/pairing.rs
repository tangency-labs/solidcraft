//! Which control of a cage a symmetry carries onto which, read from the face layout.
//!
//! A symmetry carries every face onto a face: a mirror reverses the order of its corners, a turn
//! keeps it. One face and its image fix the images of the neighbours through the shared edges, so
//! one start decides a whole connected shell, or carries it onto another one (two separate wing
//! halves, the blades around a hub). The positions only choose between the starts the layout
//! allows. That is why a cage with one side pulled far out, or a plane tilted against the layout,
//! still pairs every control with its counterpart.
use crate::sort::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::Cage;
use crate::ring::around;
use crate::symmetry::{CircularAxis, MirrorPlane, SymmetryMap};
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;

/// Faces of each shell tried as the image of a start, nearest first.
const IMAGES: usize = 8;
/// A control this close to the plane or the axis lies on it.
pub(super) const ON_FIXED: f64 = 1e-9;
/// Pairings are compared by how many controls miss their partner by more than this, in mm. It is not
/// the tolerance of the command, which only counts in the report.
const MISSED: f64 = 0.01;
/// What one command may spend: faces looked at for an image, corners visited and links undone.
const MAX_WORK: usize = 200_000_000;

/// The controls a symmetry carries onto each other.
#[derive(Debug)]
pub(super) struct Pairing {
    /// The control each control is carried onto; its own for one that belongs on the plane or axis.
    pub partners: Vec<usize>,
    /// The controls of the half a mirror has on the side of its normal, by layout: some may have
    /// strayed across. A turn has none.
    pub upper: Vec<bool>,
    /// The controls joined to each control by an edge.
    pub neighbours: Vec<Vec<usize>>,
}

/// Why no pairing was found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Unpaired {
    /// The layout does not have the symmetry.
    Layout,
    /// The layout has a turn of as many steps, but the controls do not lie around the axis that
    /// way.
    Places,
    /// The work limit was reached first.
    Work,
}

/// What is left to spend; `None` once a step did not fit.
pub(super) struct Work(Option<usize>);

impl Work {
    pub(super) fn new() -> Self {
        Self(Some(MAX_WORK))
    }
    /// A smaller allowance, for a search whose answer can be done without.
    pub(super) fn of(units: usize) -> Self {
        Self(Some(units.min(MAX_WORK)))
    }
    fn spend(&mut self, units: usize) -> Option<()> {
        self.0 = self.0.and_then(|left| left.checked_sub(units));
        self.0.map(drop)
    }
}

/// Pairs the controls of a valid cage, shell by shell. Of the pairings the layout allows, the one
/// with the fewest controls of the shell that miss their partner wins, then the smallest total miss.
/// For a mirror that one is the mirror of the layout: when its halves meet beside the plane, the
/// layout is mirrored about another plane and not about this one.
pub(super) fn pair(
    cage: Cage<'_>,
    map: &SymmetryMap,
    work: &mut Work,
) -> Result<Pairing, Unpaired> {
    let mut search = Search::new(cage, map, work);
    let mut upper = vec![false; cage.points.len()];
    let shells = search.shells();
    for (id, shell) in shells.iter().enumerate() {
        search.seat(id, shell);
    }
    for shell in &shells {
        // A mirror that carries one shell onto another has decided both.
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
        let refused = if search.elsewhere {
            Unpaired::Places
        } else {
            Unpaired::Layout
        };
        let best = best.filter(|best| !best.aside).ok_or(refused)?;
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

/// Which item goes onto which. The log lets a trial be taken back.
struct Links {
    image: Vec<Option<usize>>,
    source: Vec<Option<usize>>,
    /// A mirror's links run both ways.
    both_ways: bool,
    log: Vec<(usize, usize)>,
}

impl Links {
    fn new(count: usize, both_ways: bool) -> Self {
        Self {
            image: vec![None; count],
            source: vec![None; count],
            both_ways,
            log: Vec::new(),
        }
    }
    fn image(&self, from: usize) -> Option<usize> {
        *self.image.get(from)?
    }
    fn source(&self, to: usize) -> Option<usize> {
        *self.source.get(to)?
    }
    /// Links `from` to `to`: whether that is new, or `None` when one of them goes elsewhere.
    fn link(&mut self, from: usize, to: usize) -> Option<bool> {
        match (self.image(from), self.source(to)) {
            (Some(known), _) if known == to => return Some(false),
            (None, None) => {}
            _ => return None,
        }
        self.set(from, to)?;
        if self.both_ways && from != to {
            self.set(to, from)?;
        }
        Some(true)
    }
    fn set(&mut self, from: usize, to: usize) -> Option<()> {
        *self.image.get_mut(from)? = Some(to);
        *self.source.get_mut(to)? = Some(from);
        self.log.push((from, to));
        Some(())
    }
    fn undo(&mut self) {
        while let Some((from, to)) = self.log.pop() {
            if let (Some(image), Some(source)) = (self.image.get_mut(from), self.source.get_mut(to))
            {
                (*image, *source) = (None, None);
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

/// `face` goes onto `image`, its corner `i` onto corner `offset + i`, or `offset - i` for a mirror.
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

/// The controls about an axis: the angle and the distance of each, and the mean distance.
struct Around {
    places: Vec<(f64, f64)>,
    mean_distance: f64,
}

impl Around {
    fn new(cage: Cage<'_>, axis: CircularAxis) -> Self {
        let map = SymmetryMap::Circular(axis);
        let points = cage.points.iter();
        let places: Vec<(f64, f64)> = points.map(|&p| (axis.angle(p), map.distance(p))).collect();
        let total: f64 = places.iter().map(|(_, distance)| distance).sum();
        Self {
            mean_distance: total / places.len() as f64,
            places,
        }
    }
}

struct Search<'a> {
    cage: Cage<'a>,
    map: &'a SymmetryMap,
    work: &'a mut Work,
    /// Directed edge to the face that holds it and the corner it starts from.
    half_edges: BTreeMap<(usize, usize), (usize, usize)>,
    neighbours: Vec<Vec<usize>>,
    centres: Vec<Vec3>,
    seats: Vec<Seat>,
    /// How many faces meet at each corner of a face, ascending. A symmetry keeps it.
    valences: Vec<Vec<usize>>,
    /// Each control after one step.
    carried: Vec<Vec3>,
    /// For a turn, where the controls lie about its axis, and about the parallel one through the
    /// middle of a cage beside it.
    around: Vec<Around>,
    controls: Links,
    faces: Links,
    /// Of the running trial.
    score: Score,
    /// Whether a trial of the shell at hand had the turns of the layout, but not about the axis.
    elsewhere: bool,
}

impl<'a> Search<'a> {
    fn new(cage: Cage<'a>, map: &'a SymmetryMap, work: &'a mut Work) -> Self {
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
            out.sort_erased();
            out
        };
        let centre = |face: &Vec<usize>| mean(face.iter().filter_map(|&v| cage.points.get(v)));
        let mirror = matches!(map, SymmetryMap::Mirror(_));
        let around = match map {
            SymmetryMap::Mirror(_) => Vec::new(),
            SymmetryMap::Circular(axis) => [*axis, axis.at(mean(cage.points.iter()))]
                .map(|axis| Around::new(cage, axis))
                .into(),
        };
        Self {
            cage,
            map,
            work,
            half_edges,
            neighbours: neighbours
                .into_iter()
                .map(|joined| joined.into_iter().collect())
                .collect(),
            centres: cage.faces.iter().map(centre).collect(),
            seats: vec![Seat::default(); cage.faces.len()],
            valences: cage.faces.iter().map(corners).collect(),
            carried: cage.points.iter().map(|&p| map.point(p, 1)).collect(),
            around,
            controls: Links::new(cage.points.len(), mirror),
            faces: Links::new(cage.faces.len(), mirror),
            score: (0, 0.0),
            elsewhere: false,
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

    /// Whether a shell can be its own image: for a mirror, it has controls on both sides of the plane.
    fn astride(&self, shell: &[usize]) -> bool {
        let SymmetryMap::Mirror(plane) = self.map else {
            return true;
        };
        let faces = shell.iter().filter_map(|&face| self.cage.faces.get(face));
        let points = faces.flatten().filter_map(|&v| self.cage.points.get(v));
        let mut heights = points.map(|&p| plane.height(p));
        heights.clone().any(|h| h > ON_FIXED) && heights.any(|h| h < -ON_FIXED)
    }

    /// The best pairing of a shell. It starts from the faces with the rarest corners, which have the
    /// fewest images: the one nearest the plane or axis and the farthest one. `None` when none fits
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
        let starts = by_distance(rarest, |id| Some(self.map.distance(*self.centres.get(id)?)));
        let astride = self.astride(shell);
        let mut best: Option<Trial> = None;
        self.elsewhere = false;
        for (at, &face) in starts.iter().enumerate() {
            if at > 0 && at + 1 < starts.len() {
                continue;
            }
            for image in self.images(face, &corners)? {
                let own = self.seats.get(image)?.shell == self.seats.get(face)?.shell;
                if own && !astride {
                    continue;
                }
                // Between two controls of the shell a mirror's link stands for both.
                let both = own && matches!(self.map, SymmetryMap::Mirror(_));
                for offset in 0..corners.len() {
                    let start = Start {
                        face,
                        image,
                        offset,
                    };
                    let fits = self.grow(start, both, best.as_ref().map(|best| best.score.0));
                    let score = self.score;
                    if fits.is_some() && best.as_ref().is_none_or(|best| score < best.score) {
                        let upper = match self.map {
                            SymmetryMap::Mirror(plane) => self.halves(plane),
                            SymmetryMap::Circular(axis) => {
                                let around = self.goes_around(axis);
                                self.elsewhere |= around == Some(false);
                                around.and_then(|around| around.then(Vec::new))
                            }
                        };
                        if let Some(upper) = upper {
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

    /// Faces with the same corners and no source yet, first those that lie in their shell where `face`
    /// is carried: a part that was moved as a whole keeps its place there.
    fn images(&mut self, face: usize, corners: &[usize]) -> Option<Vec<usize>> {
        self.work.spend(self.centres.len())?;
        let arm = self.map.vector(self.seats.get(face)?.arm, 1);
        let open = (0..self.centres.len())
            .filter(|&id| self.faces.source(id).is_none())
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
    fn grow(&mut self, start: Start, both: bool, limit: Option<usize>) -> Option<()> {
        let (cage, mirror) = (self.cage, matches!(self.map, SymmetryMap::Mirror(_)));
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
                let at = if mirror { offset + n - i } else { offset + i };
                self.assign(from, *onto.get(at.checked_rem(n)?)?, both, limit)?;
            }
            for (&a, &b) in around(corners) {
                let (a_image, b_image) = (self.controls.image(a)?, self.controls.image(b)?);
                let across = if mirror {
                    (a_image, b_image)
                } else {
                    (b_image, a_image)
                };
                match (self.half_edges.get(&(b, a)), self.half_edges.get(&across)) {
                    (Some(&(face, at_b)), Some(&(image, at))) => {
                        // The corner `at_b` goes onto `at`, or onto the end of that edge for a mirror.
                        let offset = if mirror {
                            at + 1 + at_b
                        } else {
                            at + cage.faces.get(face)?.len() - at_b
                        };
                        open.push_back(Start {
                            face,
                            image,
                            offset,
                        });
                    }
                    (None, None) => {}
                    _ => return None,
                }
            }
        }
        Some(())
    }

    fn assign(&mut self, from: usize, to: usize, both: bool, limit: Option<usize>) -> Option<()> {
        if !self.controls.link(from, to)? {
            return Some(());
        }
        let count = if both && from != to { 2 } else { 1 };
        let miss = self.carried.get(from)?.dist(*self.cage.points.get(to)?);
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
    fn halves(&self, plane: &MirrorPlane) -> Option<Vec<usize>> {
        let height = |&v: &usize| {
            let p = self.cage.points.get(v);
            p.map_or(0.0, |&p| plane.height(p))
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
    /// would be moved across the plane. A turn has no halves.
    fn aside(&self, upper: &[usize], apart: bool) -> bool {
        let SymmetryMap::Mirror(plane) = self.map else {
            return false;
        };
        let height = |v: usize| {
            let p = self.cage.points.get(v);
            p.map_or(0.0, |&p| plane.height(p))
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

    /// Whether the trial turns the controls around the axis: each group of copies closes after one or
    /// all steps, or may still do so, and most of them go around once, a sector at a time. The
    /// layout has other turns: a cube's about its diagonal, a tube's around its own section. `None`
    /// when the trial is no turn of the layout in as many steps: a group closes too early or too
    /// late, or it leaves every control where it is and they do not all lie on the axis.
    fn goes_around(&self, axis: &CircularAxis) -> Option<bool> {
        let order = axis.sectors();
        let step = TAU / order as f64;
        let mut seen = BTreeSet::new();
        let mut groups = Vec::new();
        let mut turns = false;
        for &(start, _) in &self.controls.log {
            if seen.contains(&start) {
                continue;
            }
            let back = |&v: &usize| self.controls.source(v).filter(|&v| v != start);
            let first = std::iter::successors(Some(start), back)
                .take(order + 1)
                .last()
                .unwrap_or(start);
            let on = |&v: &usize| self.controls.image(v).filter(|&v| v != first);
            let mut group: Vec<usize> = std::iter::successors(Some(first), on)
                .take(order + 1)
                .collect();
            let closed = group.last().and_then(|&v| self.controls.image(v)) == Some(first);
            if group.len() > order || (closed && group.len() != 1 && group.len() != order) {
                return None;
            }
            turns |= group.len() > 1;
            seen.extend(group.iter().copied());
            if closed {
                group.push(first);
            }
            groups.push(group);
        }
        // About the given axis, or about the parallel one through the middle of a cage beside it.
        let around = self.around.iter().any(|about| {
            let (places, mean_distance) = (&about.places, about.mean_distance);
            // All groups and those that go around, all links and those out of place, each weighed by
            // its distance from the axis: a control that drifted near it says little.
            let (mut all, mut once, mut links, mut misplaced) = (0.0, 0.0, 0.0, 0.0);
            for group in &groups {
                let places = group.iter().filter_map(|&v| places.get(v).copied());
                let distances = places.clone().map(|(_, distance)| distance);
                if matches!(group.as_slice(), [v, w] if v == w) {
                    // It belongs on the axis and to every sector. Far off it was only dragged away.
                    all += order as f64 * distances.fold(0.0, f64::max).min(mean_distance);
                    continue;
                }
                let (mut turned, mut opposite) = (0.0, true);
                for ((a, from), (b, to)) in places.clone().zip(places.skip(1)) {
                    let angle = (b - a + PI).rem_euclid(TAU) - PI;
                    turned += angle;
                    opposite &= angle.abs() > FRAC_PI_2 - 1e-9;
                    links += from.max(to);
                    if ((b - a).rem_euclid(TAU) - step).abs() >= 0.5 * step - 1e-9 {
                        misplaced += from.max(to);
                    }
                }
                let weight: f64 = distances.take(order).sum();
                all += weight;
                // Half a turn has no direction, so for two sectors the angles do not add up.
                let steps = group.len() as f64 - 1.0;
                if if order == 2 {
                    opposite
                } else {
                    (turned - steps * step).abs() < 0.5 * step
                } {
                    once += weight;
                }
            }
            4.0 * once >= 3.0 * all && 2.0 * misplaced <= links
        });
        (around || turns).then_some(around)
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
    sorted.sort_by_erased(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    sorted.into_iter().map(|(_, face)| face).collect()
}

/// The upper one of two in the middle.
fn median(mut values: Vec<f64>) -> Option<f64> {
    crate::sort::f64_total(&mut values);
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
        let map = SymmetryMap::Mirror(MirrorPlane::new(Vec3::X, 0.0).unwrap());
        assert_eq!(
            pair(cage, &map, &mut Work(Some(50))).unwrap_err(),
            Unpaired::Work
        );
        assert!(pair(cage, &map, &mut Work(Some(100_000))).is_ok());
    }

    /// A closed 4 by 4 grid turned by quarters about its control (0, 0). Controls (2, 0) and (0, 2)
    /// change places, so they return after two quarters. The others lie a quarter turn apart.
    #[test]
    fn groups_that_close_early_are_refused() {
        let id = |i: i32, j: i32| (4 * i.rem_euclid(4) + j.rem_euclid(4)) as usize;
        let quarter = |p: Vec3| Vec3::new(-p.y, p.x, p.z);
        let mut points = vec![Vec3::ZERO; 16];
        points[id(0, 0)] = Vec3::Z * -5.0;
        points[id(2, 2)] = Vec3::Z * 10.0;
        points[id(2, 0)] = Vec3::new(1.0, 0.0, 5.0);
        points[id(0, 2)] = Vec3::new(-1.0, 0.0, 5.0);
        for (i, j, p) in [
            (1, 0, Vec3::X * 10.0),
            (1, 1, Vec3::new(10.0, 10.0, 0.0)),
            (2, 1, Vec3::new(30.0, 0.0, 5.0)),
        ] {
            points[id(i, j)] = p;
            points[id(-j, i)] = quarter(p);
            points[id(-i, -j)] = quarter(quarter(p));
            points[id(j, -i)] = quarter(quarter(quarter(p)));
        }
        let cells = (0..4).flat_map(|i| (0..4).map(move |j| (i, j)));
        let faces: Vec<Vec<usize>> = cells
            .map(|(i, j)| vec![id(i, j), id(i + 1, j), id(i + 1, j + 1), id(i, j + 1)])
            .collect();
        let cage = Cage {
            points: &points,
            faces: &faces,
        };
        let map = SymmetryMap::Circular(CircularAxis::new(Vec3::ZERO, Vec3::Z, 4).unwrap());
        // The grid's own shifts have four steps, so it is where the controls lie that refuses it.
        assert!(matches!(
            pair(cage, &map, &mut Work::new()),
            Err(Unpaired::Places)
        ));
    }
}

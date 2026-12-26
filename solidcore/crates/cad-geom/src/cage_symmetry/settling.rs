//! Where the paired controls go.
use std::f64::consts::{PI, TAU};

use super::Cage;
use super::pairing::Pairing;
use crate::ring::{Ring, around};
use crate::symmetry::SymmetryMap;
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;

/// Controls of one group this close to the plane or axis would end in one place.
const APART: f64 = 2e-6;
/// An edge that turns this far around the axis runs across it; an edge along a third of a ring
/// turns by 120 degrees.
const ACROSS: f64 = 0.75 * PI;

/// Why the controls were not settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unsettled {
    /// This many groups ended on the plane or axis, or on the wrong side of the plane, and no
    /// neighbour places them.
    Unplaced(usize),
    /// The cage folds where this many groups were placed by their neighbours.
    Folds(usize),
}
impl Unsettled {
    /// The groups that strayed.
    pub(super) fn groups(self) -> usize {
        match self {
            Self::Unplaced(groups) | Self::Folds(groups) => groups,
        }
    }
}

/// A control and its copies, from partner to partner.
pub(super) fn group(partners: &[usize], first: usize) -> impl Iterator<Item = usize> + '_ {
    let next = move |&v: &usize| partners.get(v).copied().filter(|&v| v != first);
    std::iter::successors(Some(first), next)
}

/// All groups, each once from its first control on.
pub(super) fn groups(partners: &[usize]) -> impl Iterator<Item = Vec<usize>> + '_ {
    (0..partners.len())
        .filter(|&first| group(partners, first).all(|v| v >= first))
        .map(|first| group(partners, first).collect())
}

/// The symmetric positions. A control on the plane or axis is projected onto it, any other group
/// goes to the mean of its `kept` copies. If that lies on the wrong side of the plane, or on the axis,
/// the kept copy has strayed; it is placed by its neighbours instead. An error counts the groups
/// that could not be placed, or all that strayed when the cage folds there.
pub(super) fn settled(
    cage: Cage<'_>,
    map: &SymmetryMap,
    pairing: &Pairing,
    kept: &[bool],
) -> Result<Vec<Vec3>, Unsettled> {
    let order = map.order();
    let position = |v: usize| cage.points.get(v).copied().unwrap_or(Vec3::ZERO);
    let placed = |v: usize, p: Vec3| match map {
        SymmetryMap::Mirror(plane) if pairing.upper.get(v) == Some(&true) => {
            plane.height(p) > APART
        }
        SymmetryMap::Mirror(plane) => plane.height(p) < -APART,
        SymmetryMap::Circular(_) => map.distance(p) > APART,
    };
    let mut out = vec![None; cage.points.len()];
    let mut strays = Vec::new();
    for group in groups(&pairing.partners) {
        // Starting at the first kept copy.
        let first = group.iter().position(|&v| kept.get(v) == Some(&true));
        let cycle = group.iter().copied().cycle().skip(first.unwrap_or(0));
        let group: Vec<usize> = cycle.take(group.len()).collect();
        let copies = group.iter().map(|&v| position(v)).enumerate();
        let copies = copies
            .zip(&group)
            .filter(|(_, v)| kept.get(**v) == Some(&true));
        match (group.as_slice(), map.mean(copies.map(|(copy, _)| copy))) {
            (&[v], _) => spread(&mut out, map, &group, map.project(position(v))),
            (&[v, ..], Some(p)) if placed(v, p) => spread(&mut out, map, &group, p),
            _ => strays.push(group),
        }
    }
    let strayed = strays.len();
    while !strays.is_empty() {
        let before = strays.len();
        strays.retain(|group| {
            let place = (0..order).find_map(|k| {
                let p = beside(&out, map, pairing, group, k, &position)?;
                placed(*group.first()?, p).then_some(p)
            });
            if let Some(p) = place {
                spread(&mut out, map, group, p);
            }
            place.is_none()
        });
        if strays.len() == before {
            return Err(Unsettled::Unplaced(before));
        }
    }
    let placed = out.into_iter().enumerate();
    let points: Vec<Vec3> = placed
        .map(|(v, p)| p.unwrap_or_else(|| position(v)))
        .collect();
    if strayed > 0 && folded(cage, map, &pairing.partners, &points) {
        return Err(Unsettled::Folds(strayed));
    }
    Ok(points)
}

/// Puts a group's first control at `p` and the others at its images.
fn spread(out: &mut [Option<Vec3>], map: &SymmetryMap, group: &[usize], p: Vec3) {
    for (k, &v) in group.iter().enumerate() {
        if let Some(slot) = out.get_mut(v) {
            *slot = Some(map.point(p, k));
        }
    }
}

/// Where copy `k` of a group puts its first control: carried back, and moved as the carried-back
/// copies of the neighbours have to move to where those are settled. Of their moves the one nearest
/// to all others counts, so one neighbour that was pulled away does not.
fn beside(
    out: &[Option<Vec3>],
    map: &SymmetryMap,
    pairing: &Pairing,
    group: &[usize],
    k: usize,
    position: &impl Fn(usize) -> Vec3,
) -> Option<Vec3> {
    let back = |v: usize| map.point(position(v), map.order() - k);
    let partner = |v: &usize| pairing.partners.get(*v).copied();
    let moves: Vec<Vec3> = pairing
        .neighbours
        .get(*group.first()?)?
        .iter()
        .filter(|&&w| partner(&w) != Some(w))
        .filter_map(|&w| {
            let copy = std::iter::successors(Some(w), partner).nth(k)?;
            Some((*out.get(w)?)? - back(copy))
        })
        .collect();
    let apart = |a: &Vec3| moves.iter().map(|b| a.dist(*b)).sum::<f64>();
    let by = moves.iter().min_by(|a, b| apart(a).total_cmp(&apart(b)))?;
    Some(back(*group.get(k)?) + *by)
}

/// Whether a face points the other way than every copy of it did, an edge runs across the axis and
/// so crosses its own turned copies, or the axis passes through a face that is not its own copy, so
/// that its copies lie in each other. A face whose corners are the copies of one control is a regular
/// polygon around the axis wherever that control is: it cannot fold, and it points the other way
/// than before only where a control had turned it over.
///
/// These are all the tests there are. Faces are not tested against each other, so copies that
/// overlap anywhere else are not found.
pub(super) fn folded(
    cage: Cage<'_>,
    map: &SymmetryMap,
    partners: &[usize],
    after: &[Vec3],
) -> bool {
    let area = |points: &[Vec3], face: &[usize]| {
        let corners = face.iter().filter_map(|&v| points.get(v).copied());
        corners.collect::<Ring<Vec3>>().area_vector()
    };
    let across = |a: usize, b: usize| match (map, after.get(a), after.get(b)) {
        (SymmetryMap::Circular(axis), Some(&p), Some(&q)) if axis.sectors() > 2 => {
            let turn = (axis.angle(p) - axis.angle(q) + PI).rem_euclid(TAU) - PI;
            map.distance(p).min(map.distance(q)) > APART && turn.abs() > ACROSS
        }
        _ => false,
    };
    let regular = |face: &[usize]| {
        let copies = |&first: &usize| group(partners, first).filter(|v| face.contains(v));
        matches!(map, SymmetryMap::Circular(_))
            && face.len() == map.order()
            && face
                .first()
                .map(copies)
                .is_some_and(|c| c.count() == face.len())
    };
    // The axis passes through the face, clear of its edges: its corners lead once around the axis.
    // Every turned copy then passes through the same point of the axis, so the face has to be
    // its own copy.
    let pierced = |face: &[usize]| {
        let SymmetryMap::Circular(axis) = map else {
            return false;
        };
        let corners: Vec<Vec3> = face.iter().filter_map(|&v| after.get(v).copied()).collect();
        let out = |p: Vec3| p - map.project(p);
        let clear = |(&p, &q): (&Vec3, &Vec3)| Vec3::ZERO.dist_to_segment(out(p), out(q)) > APART;
        let turn =
            |(&p, &q): (&Vec3, &Vec3)| (axis.angle(q) - axis.angle(p) + PI).rem_euclid(TAU) - PI;
        let own = |v: &usize| partners.get(*v).is_some_and(|copy| face.contains(copy));
        around(&corners).all(clear)
            && around(&corners).map(turn).sum::<f64>().abs() > PI
            && !face.iter().all(own)
    };
    cage.faces.iter().any(|face| {
        let now = area(after, face);
        let mut copy = face.clone();
        let over = (0..map.order()).all(|k| {
            let before = map.vector(area(cage.points, &copy), map.order() - k);
            for v in &mut copy {
                *v = partners.get(*v).copied().unwrap_or(*v);
            }
            // A mirror reverses the corners of the copy.
            let reversed = matches!(map, SymmetryMap::Mirror(_)) && k == 1;
            before.dot(now) * if reversed { -1.0 } else { 1.0 } < 0.0
        });
        (over && !regular(face)) || around(face).any(|(&a, &b)| across(a, b)) || pierced(face)
    })
}

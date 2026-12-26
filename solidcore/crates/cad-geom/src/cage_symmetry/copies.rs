//! The whole of a cage of which one half or one sector is there: the missing copies are added and
//! joined to it along its open rim.
use std::collections::BTreeSet;

use super::pairing::ON_FIXED;
use super::{Cage, Symmetric, Unsymmetric, symmetric};
use crate::symmetry::{MirrorPlane, SymmetryMap};
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;

/// Adds the copies of `cage` under `map`. The given controls and faces come first and keep their
/// numbers. Rim controls within `tolerance` of the plane or the axis go onto it. Two rim controls
/// one step apart, but for `tolerance`, become one, in the middle. A part that meets no copy stays
/// a part of its own, and so do its copies.
pub(super) fn completed(
    cage: Cage<'_>,
    map: &SymmetryMap,
    tolerance: f64,
) -> Result<Symmetric, Unsymmetric> {
    let (order, count) = (map.order(), cage.points.len());
    let near = tolerance.max(ON_FIXED);
    if let SymmetryMap::Mirror(plane) = map {
        one_sided(cage, plane, near)?;
    }
    let next = meeting(cage, map, near)?;
    let (joined, rim) = joined(cage, map, &next)?;

    let mut previous = vec![None; count];
    let mut points = cage.points.to_vec();
    for (v, &w) in next.iter().enumerate() {
        let (Some(&p), Some(w)) = (cage.points.get(v), w) else {
            continue;
        };
        let q = cage.points.get(w).copied().unwrap_or(p);
        let place = if v == w {
            map.project(p)
        } else {
            map.mean([(0, p), (1, q)]).unwrap_or(p)
        };
        for (at, steps) in [(w, 1), (v, 0)] {
            if let Some(slot) = points.get_mut(at) {
                *slot = map.point(place, steps);
            }
        }
        if let Some(slot) = previous.get_mut(w) {
            *slot = Some(v);
        }
    }
    // The control each given one is after no step, after one, and so on.
    let mut copies: Vec<Vec<usize>> = vec![(0..count).collect()];
    for step in 1..order {
        let before = copies.last().cloned().unwrap_or_default();
        let mut row = Vec::with_capacity(count);
        for v in 0..count {
            let on = next.get(v).copied().flatten();
            let back = previous.get(v).copied().flatten();
            row.push(match (on, back) {
                (Some(w), _) => before.get(w).copied().unwrap_or(v),
                (None, Some(back)) if step + 1 == order => back,
                _ => {
                    let p = points.get(v).copied().unwrap_or(Vec3::ZERO);
                    points.push(map.point(p, step));
                    points.len() - 1
                }
            });
        }
        copies.push(row);
    }
    let mut partners = vec![0; points.len()];
    let after = copies.iter().cycle().skip(1);
    for (from, to) in copies.iter().zip(after) {
        for (&v, &w) in from.iter().zip(to) {
            if let Some(slot) = partners.get_mut(v) {
                *slot = w;
            }
        }
    }
    let mut faces = cage.faces.to_vec();
    for row in copies.iter().skip(1) {
        faces.extend(cage.faces.iter().map(|face| {
            let mut copy: Vec<usize> = face.iter().filter_map(|&v| row.get(v).copied()).collect();
            // A mirror turns the face over; its first corner stays the first.
            if let (SymmetryMap::Mirror(_), Some((_, others))) = (map, copy.split_first_mut()) {
                others.reverse();
            }
            copy
        }));
    }
    let kept = (0..points.len()).map(|v| v < count).collect();
    let mut made = symmetric(cage, map, points, partners, kept, tolerance);
    // Nothing had a partner to miss before.
    (made.report.mismatched, made.report.deviation) = (0, 0.0);
    (made.report.joined, made.report.rim) = (joined, rim);
    made.faces = faces;
    Ok(made)
}

/// Refuses a cage with controls on both sides of the plane.
fn one_sided(cage: Cage<'_>, plane: &MirrorPlane, near: f64) -> Result<(), Unsymmetric> {
    let beyond = |side: f64| -> Vec<usize> {
        let heights = cage.points.iter().map(|&p| plane.height(p) * side);
        let far = heights.enumerate().filter(|&(_, h)| h > near);
        far.map(|(v, _)| v).collect()
    };
    let fewer = std::cmp::min_by_key(beyond(-1.0), beyond(1.0), Vec::len);
    if fewer.is_empty() {
        return Ok(());
    }
    Err(Unsymmetric::BothSides(fewer))
}

/// The control each control meets one step on: itself on the plane or axis, another one on the rim
/// of the next sector, `None` for one that meets nothing.
fn meeting(
    cage: Cage<'_>,
    map: &SymmetryMap,
    near: f64,
) -> Result<Vec<Option<usize>>, Unsymmetric> {
    let controls = || cage.points.iter().copied().enumerate();
    let mut next: Vec<Option<usize>> = controls()
        .map(|(v, p)| (map.distance(p) <= near).then_some(v))
        .collect();
    // The copies of a cage on one side of a plane lie on the other.
    let SymmetryMap::Circular(_) = map else {
        return Ok(next);
    };
    // Sorted along a direction in which the rows of a cage seldom share a place.
    let along = |p: Vec3| Vec3::new(0.36, 0.48, 0.8).dot(p);
    let mut sorted: Vec<(f64, usize, Vec3)> = controls().map(|(v, p)| (along(p), v, p)).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut taken, mut wrong) = (BTreeSet::new(), BTreeSet::new());
    for (v, p) in controls() {
        let Some(slot) = next.get_mut(v).filter(|slot| slot.is_none()) else {
            continue;
        };
        // More than half way round, a copy meets what the ones before it met from the other side.
        for step in 1..=map.order() / 2 {
            let q = map.point(p, step);
            let start = sorted.partition_point(|c| c.0 < along(q) - near);
            let window = sorted.iter().skip(start);
            let mut met = window
                .take_while(|c| c.0 <= along(q) + near)
                .filter(|c| c.2.dist(q) <= near);
            match (met.next(), met.next()) {
                (None, _) => {}
                // The axis belongs to all sectors, so nothing else may be carried onto it.
                (Some(&(_, w, r)), None)
                    if step == 1 && w != v && map.distance(r) > near && taken.insert(w) =>
                {
                    *slot = Some(w);
                }
                _ => {
                    wrong.insert(v);
                }
            }
        }
    }
    refused(wrong)?;
    Ok(next)
}

/// How many rim edges meet a copy, and how many there are. Refuses controls that meet a copy in any
/// other way.
fn joined(
    cage: Cage<'_>,
    map: &SymmetryMap,
    next: &[Option<usize>],
) -> Result<(usize, usize), Unsymmetric> {
    let corners = |face: &'_ Vec<usize>| {
        let on = face.iter().copied().cycle().skip(1);
        face.iter().copied().zip(on).collect::<Vec<_>>()
    };
    let edges: BTreeSet<(usize, usize)> = cage.faces.iter().flat_map(corners).collect();
    let rim = |&(a, b): &(usize, usize)| edges.contains(&(a, b)) && !edges.contains(&(b, a));
    let image = |v: usize| next.get(v).copied().flatten();
    let (mut seams, mut wrong) = (BTreeSet::new(), BTreeSet::new());
    for &(a, b) in &edges {
        let (Some(c), Some(d)) = (image(a), image(b)) else {
            continue;
        };
        // The copy of the face runs from c to d, mirrored from d to c; its neighbour the other way.
        let beside = match map {
            SymmetryMap::Mirror(_) => (c, d),
            SymmetryMap::Circular(_) => (d, c),
        };
        if rim(&(a, b)) && rim(&beside) {
            seams.extend([(a, b), beside]);
        } else if edges.contains(&(c, d)) || edges.contains(&(d, c)) {
            wrong.extend([a, b]);
        }
    }
    // A face in the plane is its own copy; turned half way round, one through the axis may be too.
    let faces: BTreeSet<BTreeSet<usize>> = (cage.faces.iter())
        .map(|face| face.iter().copied().collect())
        .collect();
    let covered = |face: &&Vec<usize>| {
        let copy: Option<BTreeSet<usize>> = face.iter().map(|&v| image(v)).collect();
        copy.is_some_and(|copy| faces.contains(&copy))
    };
    wrong.extend(cage.faces.iter().filter(covered).flatten());
    let along: BTreeSet<usize> = seams.iter().flat_map(|&(a, b)| [a, b]).collect();
    let meets = next.iter().enumerate().filter_map(|(v, &w)| Some([v, w?]));
    wrong.extend(meets.flatten().filter(|v| !along.contains(v)));
    refused(wrong)?;
    Ok((seams.len(), edges.iter().filter(|edge| rim(edge)).count()))
}

fn refused(wrong: BTreeSet<usize>) -> Result<(), Unsymmetric> {
    if wrong.is_empty() {
        return Ok(());
    }
    Err(Unsymmetric::OffRim(wrong.into_iter().collect()))
}

//! Makes a cage of controls symmetric: finds which controls belong together from the face layout and
//! moves them so that the cage is mirrored about a plane or repeats around an axis. Plain maths on
//! the controls and their faces (moved from solidcore-forms' `form_symmetry`, which re-exports it),
//! so an application takes it here with no kernel.
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};

use crate::symmetry::{CircularAxis, MAX_SECTORS, MirrorPlane, SymmetryMap};
use crate::vec_geom::{EPS, Vec3Geom};
use cad_values::Vec3;
use pairing::{ON_FIXED, Pairing, Unpaired, Work, pair};
use settling::{Unsettled, folded, group, groups, settled};

mod pairing;
mod settling;

/// Controls and the faces they span. A face lists its corners in order; two faces that share an edge
/// run along it in opposite directions.
#[derive(Clone, Copy, Debug)]
pub struct Cage<'a> {
    /// The controls.
    pub points: &'a [Vec3],
    /// The corners of each face, as indices of `points`.
    pub faces: &'a [Vec<usize>],
}

/// Which half of a cage a mirror keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MirrorKeep {
    /// The side the plane's normal points to.
    Positive,
    /// The other side.
    Negative,
    /// Neither: both halves meet in the middle.
    Average,
}

/// Which sector of a cage a circular repeat keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CircularKeep {
    /// None: all sectors meet in the middle.
    Average,
    /// The one around this control.
    Sector(usize),
}

/// The controls of a cage made symmetric.
#[derive(Debug)]
pub struct Symmetric {
    /// Where the controls go.
    pub points: Vec<Vec3>,
    /// The control each control is carried onto; its own for one on the plane or axis.
    pub partners: Vec<usize>,
    /// The controls of the kept side or sector, with those on the plane or axis; all of them when
    /// the copies were averaged.
    pub kept: Vec<bool>,
    /// What was done.
    pub report: Report,
}

/// What was done to the controls. Lengths are in the unit of the controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    /// Mirrored pairs, or groups of one control per sector.
    pub groups: usize,
    /// Controls that now lie on the plane or the axis.
    pub fixed: usize,
    /// Controls that moved by more than the tolerance.
    pub moved: usize,
    /// The largest move.
    pub largest_move: f64,
    /// Controls whose image missed their partner by more than the tolerance before.
    pub mismatched: usize,
    /// The largest miss.
    pub deviation: f64,
}

/// Why a cage was not made symmetric.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unsymmetric {
    /// No control lies on one side of the plane.
    PlaneMisses,
    /// The controls do not lie all around the axis.
    AxisMisses,
    /// The layout is not mirrored about the plane.
    NotMirrored,
    /// The plane does not lie between the two halves: this many kept controls lie on the other side.
    Across(usize),
    /// The layout does not repeat around the axis this many times.
    NotRepeated {
        /// The number of sectors asked for.
        sectors: usize,
        /// The numbers of sectors the layout does repeat, ascending. `None` when the work limit was
        /// reached before all were tried.
        fits: Option<Vec<usize>>,
    },
    /// The result would fold: a face turned over, an edge across the axis, or a face the axis passes
    /// through that is not its own copy. Copies that overlap anywhere else are not searched for.
    Folded,
    /// This many groups of copies would end on the axis, all in one place, and no neighbour shows
    /// where they belong: their kept controls lie on the axis, or cancel in the average.
    OnAxis(usize),
    /// The cage has no such control to name the kept sector.
    NoControl,
    /// The control that should name the kept sector lies on the axis or belongs there.
    NoSector,
    /// The search reached its work limit.
    TooMuchWork,
}

/// Mirrors a cage about `plane`. Partners come from the face layout, so the two sides may differ by
/// any distance; `tolerance` only says which differences the report counts.
pub fn mirrored(
    cage: Cage<'_>,
    plane: MirrorPlane,
    keep: MirrorKeep,
    tolerance: f64,
) -> Result<Symmetric, Unsymmetric> {
    let mut heights = cage.points.iter().map(|&p| plane.height(p));
    if heights.clone().all(|h| h > -ON_FIXED) || heights.all(|h| h < ON_FIXED) {
        return Err(Unsymmetric::PlaneMisses);
    }
    let map = SymmetryMap::Mirror(plane);
    let pairing = pair(cage, &map, &mut Work::new()).map_err(unsymmetric)?;
    let side = |above: bool| {
        let sides = pairing.upper.iter().zip(&pairing.partners).enumerate();
        sides
            .map(|(v, (&upper, &partner))| upper == above || partner == v)
            .collect()
    };
    let kept = match keep {
        MirrorKeep::Positive => side(true),
        MirrorKeep::Negative => side(false),
        MirrorKeep::Average => vec![true; cage.points.len()],
    };
    let points =
        settled(cage, &map, &pairing, &kept).map_err(|why| Unsymmetric::Across(why.groups()))?;
    Ok(symmetric(
        cage,
        &map,
        points,
        pairing.partners,
        kept,
        tolerance,
    ))
}

/// Repeats a cage around `axis`. Partners come from the face layout, as for [`mirrored`].
pub fn repeated(
    cage: Cage<'_>,
    axis: CircularAxis,
    keep: CircularKeep,
    tolerance: f64,
) -> Result<Symmetric, Unsymmetric> {
    if matches!(keep, CircularKeep::Sector(control) if control >= cage.points.len()) {
        return Err(Unsymmetric::NoControl);
    }
    if !surrounded(cage, axis) {
        return Err(Unsymmetric::AxisMisses);
    }
    let map = SymmetryMap::Circular(axis);
    let pairing = pair(cage, &map, &mut Work::new()).map_err(|why| match why {
        Unpaired::Work => Unsymmetric::TooMuchWork,
        refused => Unsymmetric::NotRepeated {
            sectors: axis.sectors(),
            fits: fitting_sectors(cage, axis, refused == Unpaired::Layout),
        },
    })?;
    let kept = match keep {
        CircularKeep::Average => vec![true; cage.points.len()],
        CircularKeep::Sector(control) => {
            let p = *cage.points.get(control).ok_or(Unsymmetric::NoControl)?;
            if pairing.partners.get(control) == Some(&control) || map.distance(p) <= ON_FIXED {
                return Err(Unsymmetric::NoSector);
            }
            sector(cage, axis, &pairing, control, p)
        }
    };
    let points = settled(cage, &map, &pairing, &kept).map_err(|why| match why {
        Unsettled::Unplaced(groups) => Unsymmetric::OnAxis(groups),
        Unsettled::Folds(_) => Unsymmetric::Folded,
    })?;
    if folded(cage, &map, &pairing.partners, &points) {
        return Err(Unsymmetric::Folded);
    }
    Ok(symmetric(
        cage,
        &map,
        points,
        pairing.partners,
        kept,
        tolerance,
    ))
}

/// The control each control of `cage` is carried onto by a mirror about `plane` (its own for one
/// that belongs on the plane), from the face layout alone, as [`mirrored`] pairs them; nothing
/// moves.
///
/// # Errors
/// [`Unsymmetric::NotMirrored`] for a layout not mirrored about the plane,
/// [`Unsymmetric::TooMuchWork`] when the search reaches its work limit.
pub fn partners(cage: Cage<'_>, plane: &MirrorPlane) -> Result<Vec<usize>, Unsymmetric> {
    pair(cage, &SymmetryMap::Mirror(*plane), &mut Work::new())
        .map(|pairing| pairing.partners)
        .map_err(unsymmetric)
}

/// Why controls that move cannot keep the symmetry of their cage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Torn {
    /// Two copies move to places that are not each other's images.
    Copies,
    /// A control on the plane or axis leaves it.
    Fixed,
}

/// New `places` of some controls of a symmetric cage, by control, with those of their copies: a
/// control that ends farther than [`EPS`] from where it is in `points` takes its copies along, also
/// one that `places` leaves there. `partners` is the control each is carried onto by `map`, as
/// [`Symmetric::partners`]; `partners` must lead every control back to itself.
///
/// # Errors
/// [`Torn`] where a mean would have to stand in for places that contradict each other by more than
/// `tolerance`.
pub fn with_images(
    points: &[Vec3],
    partners: &[usize],
    map: &SymmetryMap,
    places: &BTreeMap<usize, Vec3>,
    tolerance: f64,
) -> Result<BTreeMap<usize, Vec3>, Torn> {
    let mut out = places.clone();
    for copies in groups(partners) {
        if let &[fixed] = copies.as_slice() {
            if let Some(place) = out.get_mut(&fixed) {
                if map.distance(*place) > tolerance {
                    return Err(Torn::Fixed);
                }
                *place = map.project(*place);
            }
            continue;
        }
        // Where each moved copy puts the first one.
        let mut moved = copies.iter().enumerate().filter_map(|(k, v)| {
            let (from, &to) = (points.get(*v)?, places.get(v)?);
            (from.dist(to) > EPS).then(|| map.mean([(k, to)]))?
        });
        let Some(lead) = moved.next() else { continue };
        if moved.any(|other| other.dist(lead) > tolerance) {
            return Err(Torn::Copies);
        }
        let images = copies.iter().enumerate();
        out.extend(images.map(|(k, &v)| (v, map.point(lead, k))));
    }
    Ok(out)
}

/// Where a control goes along: the control that leads it, the steps of the symmetry from there, and
/// its turn, about its direction by its length. One that leads itself takes no step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Led {
    pub lead: usize,
    pub steps: usize,
    pub turn: Vec3,
}

/// The `turns` of some controls with those of their copies: as in [`with_images`] the first copy that
/// turns takes along those that do not. A mirror turns the other way about the direction's image.
pub(crate) fn turns_with_images(
    symmetry: Option<(&[usize], &SymmetryMap)>,
    turns: &BTreeMap<usize, Vec3>,
) -> BTreeMap<usize, Led> {
    let alone = |(&lead, &turn)| {
        (
            lead,
            Led {
                lead,
                steps: 0,
                turn,
            },
        )
    };
    let mut out: BTreeMap<_, _> = turns.iter().map(alone).collect();
    let Some((partners, map)) = symmetry else {
        return out;
    };
    for copies in groups(partners).filter(|copies| copies.len() > 1) {
        // Rounding may leave a copy at the start of the stretch a trace of a turn.
        let turns_itself = |v: &usize| turns.get(v).is_some_and(|turn| turn.len() > EPS);
        let turning =
            |(k, v): (usize, &usize)| Some((k, *v, *turns.get(v).filter(|_| turns_itself(v))?));
        let Some((first, lead, turn)) = copies.iter().enumerate().find_map(turning) else {
            continue;
        };
        let led = copies.iter().enumerate().filter(|(_, v)| !turns_itself(v));
        out.extend(led.map(|(k, &v)| {
            let steps = (k + map.order() - first) % map.order();
            let image = map.vector(turn, steps);
            let mirrored = matches!(map, SymmetryMap::Mirror(_)) && steps == 1;
            let turn = if mirrored { -image } else { image };
            (v, Led { lead, steps, turn })
        }));
    }
    out
}

/// Why no pairing was found, as [`mirrored`] reports it.
fn unsymmetric(why: Unpaired) -> Unsymmetric {
    match why {
        Unpaired::Layout | Unpaired::Places => Unsymmetric::NotMirrored,
        Unpaired::Work => Unsymmetric::TooMuchWork,
    }
}

/// The controls of the sector around `control`, at `p`, and those on the axis. The sector grows from
/// the control along the edges, always to the control nearest by angle, and takes one copy of each
/// group. So it stays one piece where the angles alone cannot tell the copies apart. Pieces it does
/// not reach add their nearest copies.
fn sector(
    cage: Cage<'_>,
    axis: CircularAxis,
    pairing: &Pairing,
    control: usize,
    p: Vec3,
) -> Vec<bool> {
    // Of two copies half a sector either way, the one farther on is nearer.
    let middle = axis.angle(p) + 1e-9;
    let away = |q: Vec3| ((axis.angle(q) - middle + PI).rem_euclid(TAU) - PI).abs();
    // The bits of numbers that are not negative sort like the numbers.
    let ranked = |v: usize| Some((away(*cage.points.get(v)?).to_bits(), v));
    let partners = pairing.partners.iter().enumerate();
    let mut kept: Vec<bool> = partners.map(|(v, &partner)| v == partner).collect();
    let mut taken = kept.clone();
    let mark = |flags: &mut Vec<bool>, v: usize| flags.get_mut(v).map(|flag| *flag = true);
    let mut open = BTreeSet::from([(0, control)]);
    let mut all: BTreeSet<_> = (0..kept.len()).filter_map(ranked).collect();
    while let Some((_, nearest)) = open.pop_first().or_else(|| all.pop_first()) {
        if taken.get(nearest) != Some(&false) {
            continue;
        }
        mark(&mut kept, nearest);
        for copy in group(&pairing.partners, nearest) {
            mark(&mut taken, copy);
        }
        let beside = pairing.neighbours.get(nearest).into_iter().flatten();
        open.extend(beside.filter_map(|&w| ranked(w)));
    }
    kept
}

/// Whether the controls off the axis lie all around it: no plane through the axis has them all on
/// one side.
fn surrounded(cage: Cage<'_>, axis: CircularAxis) -> bool {
    let map = SymmetryMap::Circular(axis);
    let mut angles: Vec<f64> = cage
        .points
        .iter()
        .filter(|&&p| map.distance(p) > ON_FIXED)
        .map(|&p| axis.angle(p))
        .collect();
    angles.sort_by(f64::total_cmp);
    let Some(&first) = angles.first() else {
        return false;
    };
    let next = angles
        .iter()
        .skip(1)
        .copied()
        .chain(std::iter::once(first + TAU));
    angles.iter().zip(next).all(|(a, b)| b - a < PI)
}

/// What the search for the other numbers of sectors may spend. They only word a refusal, and a
/// preview is refused again with every change of its inputs, so this is a small part of what a
/// pairing may spend: enough for a cage of some hundred controls.
const FITS_WORK: usize = 5_000_000;

/// The other numbers of sectors the layout repeats, ascending. A layout that repeats some number of
/// times also repeats any divisor of it times, so the multiples of a number the layout does not
/// repeat are not tried; `by_layout` says that of the number asked for. A number refused for where
/// the controls lie rules out no other. `None` when [`FITS_WORK`] is spent first.
fn fitting_sectors(cage: Cage<'_>, axis: CircularAxis, by_layout: bool) -> Option<Vec<usize>> {
    let mut work = Work::of(FITS_WORK);
    let mut fits = Vec::new();
    let mut misfits: Vec<usize> = by_layout.then_some(axis.sectors()).into_iter().collect();
    for n in 2..=MAX_SECTORS {
        let ruled_out = |&misfit: &usize| n.checked_rem(misfit) == Some(0);
        if n == axis.sectors() || misfits.iter().any(ruled_out) {
            continue;
        }
        let map =
            CircularAxis::new(axis.point(), axis.direction(), n).map(SymmetryMap::Circular)?;
        match pair(cage, &map, &mut work) {
            Ok(_) => fits.push(n),
            Err(Unpaired::Layout) => misfits.push(n),
            Err(Unpaired::Places) => {}
            Err(Unpaired::Work) => return None,
        }
    }
    Some(fits)
}

/// The result with its report.
fn symmetric(
    cage: Cage<'_>,
    map: &SymmetryMap,
    points: Vec<Vec3>,
    partners: Vec<usize>,
    kept: Vec<bool>,
    tolerance: f64,
) -> Symmetric {
    let count = |distances: &[f64]| distances.iter().filter(|&&by| by > tolerance).count();
    let largest = |distances: &[f64]| distances.iter().copied().fold(0.0, f64::max);
    let before = cage.points;
    let moves: Vec<f64> = before
        .iter()
        .zip(&points)
        .map(|(p, q)| p.dist(*q))
        .collect();
    let misses: Vec<f64> = before
        .iter()
        .zip(&partners)
        .filter_map(|(&p, &partner)| Some(map.point(p, 1).dist(*before.get(partner)?)))
        .collect();
    let fixed = partners.iter().enumerate().filter(|&(v, &p)| v == p);
    let report = Report {
        groups: groups(&partners).filter(|group| group.len() > 1).count(),
        fixed: fixed.count(),
        moved: count(&moves),
        largest_move: largest(&moves),
        mismatched: count(&misses),
        deviation: largest(&misses),
    };
    Symmetric {
        points,
        partners,
        kept,
        report,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn led(
        points: &[Vec3],
        partners: &[usize],
        map: &SymmetryMap,
        places: &[(usize, Vec3)],
    ) -> Result<Vec<(usize, Vec3)>, Torn> {
        let places = places.iter().copied().collect();
        with_images(points, partners, map, &places, 2e-6).map(|out| out.into_iter().collect())
    }

    /// Mirrored about x = 0: 0 and 1 are partners at x = 5 and -5, 2 lies on the plane.
    #[test]
    fn a_moved_control_takes_its_mirror_image_along() {
        let map = SymmetryMap::Mirror(MirrorPlane::new(Vec3::X, 0.0).unwrap());
        let [a, b, c] = [5.0, -5.0, 0.0].map(|x| Vec3::new(x, 1.0, 0.0));
        let led = |places: &[(usize, Vec3)]| led(&[a, b, c], &[1, 0, 2], &map, places);
        let (up, image) = (Vec3::new(6.0, 1.0, 3.0), Vec3::new(-6.0, 1.0, 3.0));
        // Whether the copy is none of the controls or one that stays, and whichever moves.
        assert_eq!(led(&[(0, up)]), Ok(vec![(0, up), (1, image)]));
        assert_eq!(led(&[(0, up), (1, b)]), Ok(vec![(0, up), (1, image)]));
        assert_eq!(led(&[(0, a), (1, image)]), Ok(vec![(0, up), (1, image)]));
        assert_eq!(led(&[(0, up), (1, image)]), Ok(vec![(0, up), (1, image)]));
        assert_eq!(led(&[(0, a)]), Ok(vec![(0, a)]));
        // Both rise, but by 3 and 2.
        let other = Vec3::new(-6.0, 1.0, 2.0);
        assert_eq!(led(&[(0, up), (1, other)]), Err(Torn::Copies));
        let along = Vec3::new(0.0, 4.0, 4.0);
        assert_eq!(led(&[(2, along)]), Ok(vec![(2, along)]));
        assert_eq!(led(&[(2, Vec3::new(0.1, 1.0, 0.0))]), Err(Torn::Fixed));
    }

    /// Three sectors about z, the copies at 0, 120 and 240 degrees: the second one moved out to
    /// twice its distance and up by 1 takes the others there, each at its own angle.
    #[test]
    fn a_moved_control_takes_its_turned_copies_along() {
        let axis = CircularAxis::new(Vec3::ZERO, Vec3::Z, 3).unwrap();
        let map = SymmetryMap::Circular(axis);
        let side = 3.0_f64.sqrt() / 2.0;
        let ring = [[1.0, 0.0], [-0.5, side], [-0.5, -side]].map(|[x, y]| Vec3::new(x, y, 0.0));
        let out = ring.map(|p| p * 2.0 + Vec3::Z);
        let got = led(&ring, &[1, 2, 0], &map, &[(1, out[1])]).unwrap();
        assert_eq!(got.len(), 3);
        for (v, p) in got {
            assert!(p.dist(out[v]) < 1e-12, "{v} went to {p:?}");
        }
        let places = [(0, out[0]), (1, out[0])];
        assert_eq!(led(&ring, &[1, 2, 0], &map, &places), Err(Torn::Copies));
    }
}

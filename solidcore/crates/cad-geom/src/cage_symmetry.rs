//! Makes a cage of controls symmetric: finds which controls belong together from the face layout and
//! moves them so that the cage is mirrored about a plane or repeats around an axis, or adds the copies
//! that a half or a sector lacks. Plain maths on
//! the controls and their faces (moved from solidcore-forms' `form_symmetry`, which re-exports it),
//! so an application takes it here with no kernel.
use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};

use crate::symmetry::{CircularAxis, MAX_SECTORS, MirrorPlane, SymmetryMap};
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;
use pairing::{ON_FIXED, Pairing, Unpaired, Work, pair};
use settling::{Unsettled, folded, group, groups, settled};

mod copies;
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
    /// All of the cage, which lies on one side: its mirror image is added.
    All,
}

/// Which sector of a cage a circular repeat keeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CircularKeep {
    /// None: all sectors meet in the middle.
    Average,
    /// The one around this control.
    Sector(usize),
    /// All of the cage, which is one sector: its turned copies are added.
    All,
}

/// The controls of a cage made symmetric.
#[derive(Debug)]
pub struct Symmetric {
    /// Where the controls go; added ones follow the given ones.
    pub points: Vec<Vec3>,
    /// The given faces, then those of added copies.
    pub faces: Vec<Vec<usize>>,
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
    /// Rim edges of the given cage that meet an added copy: 0 when nothing was added or the copies
    /// are parts of their own.
    pub joined: usize,
    /// All rim edges of the given cage when copies were added, 0 otherwise.
    pub rim: usize,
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
    /// The cage lies on both sides of the plane, so its mirror image would run through it. These
    /// are the controls on the side with fewer, or the one the normal points away from.
    BothSides(Vec<usize>),
    /// Added copies would meet the cage at these controls other than along edges of its open rim, or
    /// along an edge on the axis, or a face would land on a face.
    OffRim(Vec<usize>),
    /// The search reached its work limit.
    TooMuchWork,
}

/// Mirrors a cage about `plane`. Partners come from the face layout, so the two sides may differ by
/// any distance; `tolerance` only says which differences the report counts. With
/// [`MirrorKeep::All`] it also says how near the plane a control goes onto it.
///
/// # Errors
/// The [`Unsymmetric`] that says why; nothing is made.
pub fn mirrored(
    cage: Cage<'_>,
    plane: MirrorPlane,
    keep: MirrorKeep,
    tolerance: f64,
) -> Result<Symmetric, Unsymmetric> {
    if keep == MirrorKeep::All {
        return copies::completed(cage, &SymmetryMap::Mirror(plane), tolerance);
    }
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
        MirrorKeep::Average | MirrorKeep::All => vec![true; cage.points.len()],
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

/// Repeats a cage around `axis`. Partners come from the face layout, as for [`mirrored`]. With
/// [`CircularKeep::All`] `tolerance` also says how near each other two rims join.
///
/// # Errors
/// The [`Unsymmetric`] that says why; nothing is made.
pub fn repeated(
    cage: Cage<'_>,
    axis: CircularAxis,
    keep: CircularKeep,
    tolerance: f64,
) -> Result<Symmetric, Unsymmetric> {
    if keep == CircularKeep::All {
        return copies::completed(cage, &SymmetryMap::Circular(axis), tolerance);
    }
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
        CircularKeep::Average | CircularKeep::All => vec![true; cage.points.len()],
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
        joined: 0,
        rim: 0,
    };
    Symmetric {
        points,
        faces: cage.faces.to_vec(),
        partners,
        kept,
        report,
    }
}

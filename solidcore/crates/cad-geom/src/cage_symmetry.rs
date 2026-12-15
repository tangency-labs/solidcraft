//! Makes a cage of controls symmetric: finds which controls belong together from the face layout and
//! moves them so that the cage is mirrored about a plane. Plain maths on the controls and their
//! faces (moved from solidcore-forms' `form_symmetry`, which re-exports it), so an application
//! takes it here with no kernel.
use crate::symmetry::MirrorPlane;
use crate::vec_geom::Vec3Geom;
use cad_values::Vec3;
use pairing::{ON_FIXED, Unpaired, Work, pair};
use settling::settled;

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

/// The controls of a cage made symmetric.
#[derive(Debug)]
pub struct Symmetric {
    /// Where the controls go.
    pub points: Vec<Vec3>,
    /// The mirror image of each control; its own for one on the plane.
    pub partners: Vec<usize>,
    /// The controls of the kept side, with those on the plane; all of them when both sides were
    /// averaged.
    pub kept: Vec<bool>,
    /// What was done.
    pub report: Report,
}

/// What was done to the controls. Lengths are in the unit of the controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Report {
    /// Mirrored pairs.
    pub groups: usize,
    /// Controls that now lie on the plane.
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
    /// The layout is not mirrored about the plane.
    NotMirrored,
    /// The plane does not lie between the two halves: this many kept controls lie on the other side.
    Across(usize),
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
    let pairing = pair(cage, &plane, &mut Work::new()).map_err(unsymmetric)?;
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
    let points = settled(cage, &plane, &pairing, &kept).map_err(Unsymmetric::Across)?;
    Ok(symmetric(
        cage,
        &plane,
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
    pair(cage, plane, &mut Work::new())
        .map(|pairing| pairing.partners)
        .map_err(unsymmetric)
}

/// Why no pairing was found, as [`mirrored`] reports it.
fn unsymmetric(why: Unpaired) -> Unsymmetric {
    match why {
        Unpaired::Layout => Unsymmetric::NotMirrored,
        Unpaired::Work => Unsymmetric::TooMuchWork,
    }
}

/// The result with its report.
fn symmetric(
    cage: Cage<'_>,
    plane: &MirrorPlane,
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
        .filter_map(|(&p, &partner)| Some(plane.reflect(p).dist(*before.get(partner)?)))
        .collect();
    let fixed = partners
        .iter()
        .enumerate()
        .filter(|&(v, &p)| v == p)
        .count();
    let report = Report {
        groups: (partners.len() - fixed) / 2,
        fixed,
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

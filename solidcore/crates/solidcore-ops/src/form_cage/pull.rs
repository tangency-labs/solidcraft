//! Pull a Form's points onto a target body: the kernel's landing walk
//! (`solidcore::form_cage::pull`) in portable coordinates. The caller measures the
//! target on its exact geometry and hands each measurement in as a [`Probe`].

use solidcore::form_cage::pull as kernel;
use solidcore_convert::{record_vec3, vec3};
use solidcore_record::Vec3;

pub use kernel::{Side, MAX_OFFSET};

/// What the caller measured at a point against the target's exact geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    /// The target's point nearest the measured point.
    pub foot: Vec3,
    /// The side of the material the measured point lies on (never inside an open target).
    pub side: Side,
    /// The target's outward normal at the foot, where the caller has it; a point
    /// [`Side::On`] the target needs it.
    pub normal: Option<Vec3>,
}

impl Probe {
    fn kernel(self) -> kernel::Probe {
        kernel::Probe {
            foot: vec3(self.foot),
            side: self.side,
            normal: self.normal.map(vec3),
        }
    }
}

/// The signed distance of a point from the target's material (positive outside) and the unit
/// direction in which it grows fastest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Distance {
    /// Distance from the material in mm, negative inside.
    pub value: f64,
    /// Unit direction in which the distance grows fastest.
    pub gradient: Vec3,
}

/// How a point is walked to its offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aim {
    /// Along the distance's gradient (a point pulled to its nearest target point).
    Nearest,
    /// Along this line, either way.
    Line(Vec3),
}

impl Aim {
    fn kernel(self) -> kernel::Aim {
        match self {
            Aim::Nearest => kernel::Aim::Nearest,
            Aim::Line(direction) => kernel::Aim::Line(vec3(direction)),
        }
    }
}

/// A point to land: where its walk starts and how it walks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Start {
    /// Where the walk starts.
    pub point: Vec3,
    /// How it walks.
    pub aim: Aim,
}

/// Where a point landed ([`land`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Landing {
    /// At this point, measured at the offset.
    At(Vec3),
    /// No place at the offset was found; the nearest to it the walk came is this distance from the
    /// material.
    Missed(f64),
    /// The target could not be measured where the walk went.
    Unmeasured,
}

/// The signed distance of `point` from the target as `probe` measured it
/// (`solidcore::form_cage::pull::signed_distance`).
#[must_use]
pub fn signed_distance(point: Vec3, probe: Probe) -> Option<Distance> {
    kernel::signed_distance(vec3(point), probe.kernel()).map(|d| Distance {
        value: d.value,
        gradient: record_vec3(d.gradient),
    })
}

/// The point to classify to learn which side of the target `point` lies on next to `foot`
/// (`solidcore::form_cage::pull::side_probe`).
#[must_use]
pub fn side_probe(point: Vec3, foot: Vec3, on_target: f64) -> Option<Vec3> {
    kernel::side_probe(vec3(point), vec3(foot), on_target).map(record_vec3)
}

/// Where a point pulled to its nearest target point goes first
/// (`solidcore::form_cage::pull::first_guess`).
///
/// # Errors
/// As the kernel's.
pub fn first_guess(
    point: Vec3,
    foot: Vec3,
    side: Side,
    normal: Option<Vec3>,
    offset: f64,
    on_target: f64,
) -> solidcore::Result<Vec3> {
    kernel::first_guess(
        vec3(point),
        vec3(foot),
        side,
        normal.map(vec3),
        offset,
        on_target,
    )
    .map(record_vec3)
}

/// The points ahead of and behind a line's crossing to classify
/// (`solidcore::form_cage::pull::line_probes`).
#[must_use]
pub fn line_probes(crossing: Vec3, direction: Vec3, on_target: f64) -> Option<[Vec3; 2]> {
    kernel::line_probes(vec3(crossing), vec3(direction), on_target).map(|p| p.map(record_vec3))
}

/// Where a walk along a line through a solid target's crossing starts
/// (`solidcore::form_cage::pull::line_start`).
#[must_use]
pub fn line_start(
    crossing: Vec3,
    direction: Vec3,
    ahead: Side,
    behind: Side,
    offset: f64,
    on_target: f64,
) -> Option<Vec3> {
    kernel::line_start(
        vec3(crossing),
        vec3(direction),
        ahead,
        behind,
        offset,
        on_target,
    )
    .map(record_vec3)
}

/// Where a walk along a line through an open target's crossing starts
/// (`solidcore::form_cage::pull::sheet_line_start`).
#[must_use]
pub fn sheet_line_start(
    point: Vec3,
    crossing: Vec3,
    direction: Vec3,
    normal: Option<Vec3>,
    on_target: f64,
) -> Option<Vec3> {
    kernel::sheet_line_start(
        vec3(point),
        vec3(crossing),
        vec3(direction),
        normal.map(vec3),
        on_target,
    )
    .map(record_vec3)
}

fn kernel_starts(starts: &[Start]) -> Vec<kernel::Start> {
    let kernel = |s: &Start| kernel::Start {
        point: vec3(s.point),
        aim: s.aim.kernel(),
    };
    starts.iter().map(kernel).collect()
}

fn kernel_measure<F>(mut measure: F) -> impl FnMut(&[solidcore::Vec3]) -> Vec<Option<kernel::Probe>>
where
    F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
{
    move |points| {
        let points: Vec<Vec3> = points.iter().copied().map(record_vec3).collect();
        let probes = measure(&points).into_iter();
        probes.map(|p| p.map(Probe::kernel)).collect()
    }
}

/// Land each of `starts` at the offset; `measure` answers a probe for each point it is given
/// (`solidcore::form_cage::pull::land`).
///
/// # Errors
/// As the kernel's.
pub fn land<F>(
    starts: &[Start],
    offset: f64,
    tolerance: f64,
    measure: F,
) -> solidcore::Result<Vec<Landing>>
where
    F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
{
    let starts = kernel_starts(starts);
    let landings = kernel::land(&starts, offset, tolerance, kernel_measure(measure))?;
    Ok(landings
        .into_iter()
        .map(|l| match l {
            kernel::Landing::At(point) => Landing::At(record_vec3(point)),
            kernel::Landing::Missed(distance) => Landing::Missed(distance),
            kernel::Landing::Unmeasured => Landing::Unmeasured,
        })
        .collect())
}

/// The way each landed point goes on from the offset
/// (`solidcore::form_cage::pull::raise_ways`).
///
/// # Errors
/// As the kernel's.
pub fn raise_ways<F>(
    landed: &[Start],
    offset: f64,
    measure: F,
) -> solidcore::Result<Vec<Option<Vec3>>>
where
    F: FnMut(&[Vec3]) -> Vec<Option<Probe>>,
{
    let ways = kernel::raise_ways(&kernel_starts(landed), offset, kernel_measure(measure))?;
    Ok(ways.into_iter().map(|w| w.map(record_vec3)).collect())
}

/// The Form's unit normal at each control from the vector areas of the faces around it; `None`
/// where no face uses the control or its faces cancel out.
///
/// # Errors
/// As the kernel's.
pub fn point_normals(
    points: &[Vec3],
    faces: &[Vec<usize>],
) -> solidcore::Result<Vec<Option<Vec3>>> {
    if points.len() > super::MAX_POINTS {
        return Err(solidcore::SolidError::InvalidInput {
            operation: "form cage",
            reason: "editable cage budget exceeded",
        });
    }
    let points: Vec<solidcore::Vec3> = points.iter().copied().map(vec3).collect();
    kernel::point_normals(&points, faces)
        .map(|normals| normals.into_iter().map(|n| n.map(record_vec3)).collect())
}

/// The landed points raised, each its raise along its way
/// (`solidcore::form_cage::pull::raised`).
#[must_use]
pub fn raised(landed: &[Vec3], ways: &[Vec3], raises: &[f64]) -> Vec<Vec3> {
    let kernel =
        |points: &[Vec3]| -> Vec<solidcore::Vec3> { points.iter().copied().map(vec3).collect() };
    let higher = kernel::raised(&kernel(landed), &kernel(ways), raises);
    higher.into_iter().map(record_vec3).collect()
}

/// The farthest any point went from `from` to `to`
/// (`solidcore::form_cage::pull::largest_move`).
#[must_use]
pub fn largest_move(from: &[Vec3], to: &[Vec3]) -> f64 {
    let kernel =
        |points: &[Vec3]| -> Vec<solidcore::Vec3> { points.iter().copied().map(vec3).collect() };
    kernel::largest_move(&kernel(from), &kernel(to))
}

/// The straight way from `from` to `to`, to cast the ray along whose crossings
/// [`crosses_target`] takes; `None` where they are one point
/// (`solidcore::form_cage::pull::way_between`).
#[must_use]
pub fn way_between(from: Vec3, to: Vec3) -> Option<Vec3> {
    kernel::way_between(vec3(from), vec3(to)).map(record_vec3)
}

/// Whether a point that went straight from `from` to `to` passed the target between the two:
/// one of `crossings`, where the ray along [`way_between`] meets the target's faces, lies more
/// than `on_target` from either (`solidcore::form_cage::pull::crosses_target`).
#[must_use]
pub fn crosses_target(from: Vec3, to: Vec3, crossings: &[Vec3], on_target: f64) -> bool {
    let crossings: Vec<solidcore::Vec3> = crossings.iter().copied().map(vec3).collect();
    kernel::crosses_target(vec3(from), vec3(to), &crossings, on_target)
}

/// How the controls move when a pulled point goes one unit of its way: `rest` and `moved` are
/// where it and the points that follow it stand before and after, `inverse` the surface points
/// of the edit that placed them and each control's share of each point's move
/// (`solidcore::form_cage::pull::lever`).
#[must_use]
pub fn lever(
    rest: &[(usize, Vec3)],
    moved: &[(usize, Vec3)],
    inverse: Option<(&[usize], &[Vec<f64>])>,
) -> Vec<(usize, Vec3)> {
    let kernel = |points: &[(usize, Vec3)]| -> Vec<(usize, solidcore::Vec3)> {
        points.iter().map(|&(id, at)| (id, vec3(at))).collect()
    };
    let by = kernel::lever(&kernel(rest), &kernel(moved), inverse);
    by.into_iter()
        .map(|(id, by)| (id, record_vec3(by)))
        .collect()
}

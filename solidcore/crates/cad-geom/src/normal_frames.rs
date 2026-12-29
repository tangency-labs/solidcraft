//! The stations of a sweep that keeps its profile at a fixed angle to the faces its path lies on:
//! where they stand along the path, the direction of travel and the faces' normal at each
//! ([`stations_on_faces`]), and what a sweep reads from them. At every station the section's frame
//! is the direction of travel, the normal made square to it, and the two crossed
//! ([`SweepStation::frame`]), so a section carried from one station's frame to another's keeps
//! whatever angle it has to the faces.
//!
//! The faces are asked through a caller's function (their nearest points and normals are a
//! kernel's to find); where to ask, which face counts where several meet, how close the stations
//! stand and when the path is not one such a sweep can follow are decided here.

use std::ops::Range;

use cad_values::{Plane, Vec3};

use crate::det::DetMath;
use crate::path::{PathSpan, rotate_about};
use crate::vec_geom::Vec3Geom;

/// The most the section turns from one station to the next, where the station limit allows it.
const STEP: f64 = std::f64::consts::PI / 180.0;
/// Fewest steps between the stations of one run.
const MIN_STEPS: usize = 16;
/// Most steps between the stations of one run.
const MAX_STEPS: usize = 2048;
/// A step is at most this many times as long as the one beside it, so a cubic skin through the
/// sections does not swing where close stations end.
const STEP_RATIO: f64 = 2.0;
/// Two normals this far apart (radians), and a section this far from where a corner takes it, are
/// apart: the turn below which a path runs on smoothly through a joint.
const APART: f64 = 1e-3;
/// Faces no further than this (mm) behind the nearest one meet it at the point asked about.
const MEET: f64 = 1e-6;
/// The path is checked against the faces at points this far apart (mm), within
/// [`CHECKS`] points in all.
const CHECK_STEP: f64 = 0.1;
/// Fewest and most points of the path checked against the faces.
const CHECKS: [usize; 2] = [256, 2048];

/// One station of a sweep over faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweepStation {
    /// How far along the path it stands, by length.
    pub along: f64,
    /// The point of the path.
    pub at: Vec3,
    /// The unit direction of travel there.
    pub tangent: Vec3,
    /// The unit normal of the face the path lies on there.
    pub normal: Vec3,
}

impl SweepStation {
    /// The section's frame: the direction of travel, the normal made square to it, and the two
    /// crossed. `None` where the normal runs along the path.
    #[must_use]
    pub fn frame(&self) -> Option<[Vec3; 3]> {
        let t = self.tangent.normalized()?;
        let across = self.normal - t * t.dot(self.normal);
        if across.len() < APART {
            return None;
        }
        let n = across.normalized()?;
        Some([t, n, t.cross(n)])
    }

    /// The angle (radians) of the turn from this station's frame to `next`'s.
    fn turn_to(&self, next: &SweepStation) -> Option<f64> {
        let (a, b) = (self.frame()?, next.frame()?);
        // The axes' squared moves add up to 8 sin² of half the turn.
        let moved: f64 = a.iter().zip(&b).map(|(p, q)| (*p - *q).len2()).sum();
        Some(2.0 * (moved / 8.0).sqrt().min(1.0).det_asin())
    }
}

/// What one of the faces says about a point: how far it is, and its outward unit normal at the
/// point of it nearest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foot {
    /// The distance to the face.
    pub distance: f64,
    /// The face's unit normal there; `None` where it has none (an apex, a pole).
    pub normal: Option<Vec3>,
}

/// Why a sweep cannot keep its profile at an angle to the faces along a path. Each place is the
/// path's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NormalsRefused {
    /// The path has no length, or a segment of it no direction.
    Path,
    /// The path is off the faces: its point furthest from them, and how far that is.
    Off {
        /// The point.
        at: Vec3,
        /// Its distance from the faces.
        distance: f64,
    },
    /// The face has no normal there, or one that runs along the path.
    NoNormal {
        /// Where.
        at: Vec3,
    },
    /// The path runs along an edge where two of the faces meet at an angle: the normal of either
    /// would do.
    AlongEdge {
        /// A point of it.
        at: Vec3,
    },
    /// The normal jumps where the path has no corner.
    Jump {
        /// Where.
        at: Vec3,
        /// By how much, radians.
        angle: f64,
    },
    /// The path crosses a sharp edge at a slant: turned round the path's corner there, the section
    /// is not at its angle to the next face.
    Slant {
        /// The corner.
        at: Vec3,
        /// How far it is off, radians.
        angle: f64,
    },
}

/// [`stations_on_faces`] stopped: refused, or the caller's own failure asking the faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StationsError<E> {
    /// The path or the faces do not allow it.
    Refused(NormalsRefused),
    /// The caller's function failed.
    Faces(E),
}

/// The length-measured path.
struct Along<'a> {
    path: &'a [PathSpan],
    /// Where each segment starts by length, and at the end the whole length.
    marks: Vec<f64>,
}

impl<'a> Along<'a> {
    fn new(path: &'a [PathSpan]) -> Option<Self> {
        let mut marks = vec![0.0];
        let mut total = 0.0;
        for s in path {
            total += s.length()?;
            marks.push(total);
        }
        (total > 1e-9 && total.is_finite()).then_some(Along { path, marks })
    }

    fn mark(&self, i: usize) -> f64 {
        self.marks.get(i).copied().unwrap_or(0.0)
    }

    fn total(&self) -> f64 {
        self.marks.last().copied().unwrap_or(0.0)
    }

    /// The point and the direction of travel `s` along the path, on a segment of `run`.
    fn at(&self, run: &Range<usize>, s: f64) -> Option<(Vec3, Vec3)> {
        let mut k = run.start;
        while k + 1 < run.end && self.mark(k + 1) < s {
            k += 1;
        }
        let (from, to) = (self.mark(k), self.mark(k + 1));
        let f = if to > from {
            (s - from) / (to - from)
        } else {
            0.0
        };
        self.path.get(k)?.along(f)
    }
}

/// A point of a run with the normals the faces give there.
struct Asked {
    along: f64,
    at: Vec3,
    tangent: Vec3,
    /// The normals of the faces the path can lie on there.
    normals: Vec<Vec3>,
}

impl Asked {
    /// Whether the faces agree on the normal.
    fn settled(&self) -> bool {
        let Some(first) = self.normals.first() else {
            return false;
        };
        self.normals.iter().all(|n| !apart(*first, *n))
    }
}

/// Whether two unit directions are [`APART`].
fn apart(a: Vec3, b: Vec3) -> bool {
    a.cross(b).len() > APART || a.dot(b) < 0.0
}

/// The normals the path can turn with at a point it passes along `tangent`: of the faces that
/// meet there, those the path lies on, which is not the far face of an edge it only crosses.
/// `Err` is the distance of the nearest face, infinite for none.
fn normals_at(tangent: Vec3, feet: &[Foot], reach: f64) -> Result<Vec<Vec3>, f64> {
    let near = feet
        .iter()
        .map(|f| f.distance)
        .fold(f64::INFINITY, f64::min);
    if !(near <= reach) {
        return Err(near);
    }
    let mut here: Vec<(f64, f64, Vec3)> = feet
        .iter()
        .filter(|f| f.distance <= near + MEET)
        .filter_map(|f| f.normal.map(|n| (n.dot(tangent).abs(), f.distance, n)))
        .collect();
    here.sort_by(|a, b| a.1.total_cmp(&b.1));
    let lean = here.iter().map(|h| h.0).fold(f64::INFINITY, f64::min);
    Ok(here
        .into_iter()
        .filter(|h| h.0 <= lean + APART)
        .map(|h| h.2)
        .collect())
}

/// Asks the faces at each of `places` along `run`, in order.
fn asked<E>(
    along: &Along<'_>,
    run: &Range<usize>,
    places: &[f64],
    reach: f64,
    faces: &mut impl FnMut(&[Vec3]) -> Result<Vec<Vec<Foot>>, E>,
) -> Result<Vec<Asked>, StationsError<E>> {
    let refused = StationsError::Refused;
    let on_path: Vec<(Vec3, Vec3)> = places
        .iter()
        .map(|s| along.at(run, *s))
        .collect::<Option<_>>()
        .ok_or(refused(NormalsRefused::Path))?;
    let points: Vec<Vec3> = on_path.iter().map(|(p, _)| *p).collect();
    let feet = faces(&points).map_err(StationsError::Faces)?;
    let mut out = Vec::with_capacity(points.len());
    let mut worst: Option<(Vec3, f64)> = None;
    for (i, ((at, tangent), s)) in on_path.iter().zip(places).enumerate() {
        match normals_at(*tangent, feet.get(i).map_or(&[][..], Vec::as_slice), reach) {
            Ok(normals) if normals.is_empty() => {
                return Err(refused(NormalsRefused::NoNormal { at: *at }));
            }
            Ok(normals) => out.push(Asked {
                along: *s,
                at: *at,
                tangent: *tangent,
                normals,
            }),
            Err(d) if worst.is_none_or(|(_, w)| d > w) => worst = Some((*at, d)),
            Err(_) => {}
        }
    }
    match worst {
        Some((at, distance)) => Err(refused(NormalsRefused::Off { at, distance })),
        None => Ok(out),
    }
}

/// Each asked point with one normal: where the faces that meet there disagree (the path touches
/// an edge), the one nearest the normal of the closest point where they agree.
fn settled(asked: &[Asked]) -> Result<Vec<SweepStation>, NormalsRefused> {
    let sure: Vec<Option<Vec3>> = asked
        .iter()
        .map(|a| a.normals.first().copied().filter(|_| a.settled()))
        .collect();
    let near = |i: usize| {
        (0..asked.len()).find_map(|d| {
            let before = i
                .checked_sub(d)
                .and_then(|j| sure.get(j))
                .copied()
                .flatten();
            before.or_else(|| sure.get(i + d).copied().flatten())
        })
    };
    asked
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let like = near(i).ok_or(NormalsRefused::AlongEdge { at: a.at })?;
            let normal = a
                .normals
                .iter()
                .copied()
                .max_by(|p, q| p.dot(like).total_cmp(&q.dot(like)))
                .ok_or(NormalsRefused::NoNormal { at: a.at })?;
            let station = SweepStation {
                along: a.along,
                at: a.at,
                tangent: a.tangent,
                normal,
            };
            station
                .frame()
                .map(|_| station)
                .ok_or(NormalsRefused::NoNormal { at: a.at })
        })
        .collect()
}

/// Which of the steps between `stations` to halve: those over which the section turns by more
/// than `most` (`twist` radians a millimetre on top of the frames' own turn), and those more than
/// [`STEP_RATIO`] times as long as a step beside them.
fn too_long(stations: &[SweepStation], twist: f64, most: f64) -> Vec<bool> {
    let steps: Vec<(f64, f64)> = stations
        .windows(2)
        .map(|w| match w {
            [a, b] => {
                let long = b.along - a.along;
                (long, a.turn_to(b).unwrap_or(0.0) + twist * long)
            }
            _ => (0.0, 0.0),
        })
        .collect();
    let mut long: Vec<bool> = steps.iter().map(|s| s.1 > most).collect();
    // A halved step may leave the one beside it too long in turn.
    loop {
        let size = |i: usize| {
            let s = steps.get(i)?.0;
            Some(if *long.get(i)? { s / 2.0 } else { s })
        };
        let more: Vec<usize> = (0..steps.len())
            .filter(|&i| long.get(i) == Some(&false))
            .filter(|&i| {
                let beside = [i.checked_sub(1), Some(i + 1)].into_iter().flatten();
                let least = beside.filter_map(size).fold(f64::INFINITY, f64::min);
                size(i).is_some_and(|s| s > least * STEP_RATIO * (1.0 + 1e-9))
            })
            .collect();
        if more.is_empty() {
            return long;
        }
        for i in more {
            if let Some(l) = long.get_mut(i) {
                *l = true;
            }
        }
    }
}

/// The stations of one run of the path.
fn run_stations<E>(
    along: &Along<'_>,
    run: &Range<usize>,
    twist: f64,
    reach: f64,
    faces: &mut impl FnMut(&[Vec3]) -> Result<Vec<Vec<Foot>>, E>,
) -> Result<Vec<SweepStation>, StationsError<E>> {
    let refused = StationsError::Refused;
    let (from, to) = (along.mark(run.start), along.mark(run.end));
    let place = |i: usize| from + (to - from) * i as f64 / MIN_STEPS as f64;
    let places: Vec<f64> = (0..=MIN_STEPS).map(place).collect();
    let mut points = asked(along, run, &places, reach, faces)?;
    // Shorter than this, a step the section still turns over is where the normal jumps.
    let least = (along.total() * 1e-7).max(1e-7);
    loop {
        let stations = settled(&points).map_err(refused)?;
        let turned: f64 = stations
            .windows(2)
            .filter_map(|w| w.first()?.turn_to(w.last()?))
            .sum::<f64>()
            + twist * (to - from);
        let mut most = STEP.max(turned / (MAX_STEPS as f64 / 2.0));
        let mut long = too_long(&stations, twist, most);
        while stations.len() + long.iter().filter(|l| **l).count() > MAX_STEPS + 1 {
            most *= 1.5;
            long = too_long(&stations, twist, most);
        }
        if !long.contains(&true) {
            return Ok(stations);
        }
        let mut halves = Vec::new();
        for (w, _) in stations.windows(2).zip(&long).filter(|(_, l)| **l) {
            let [a, b] = w else { continue };
            if b.along - a.along < least {
                let angle = a.turn_to(b).unwrap_or(0.0);
                return Err(refused(NormalsRefused::Jump { at: a.at, angle }));
            }
            halves.push(0.5 * (a.along + b.along));
        }
        points.extend(asked(along, run, &halves, reach, faces)?);
        points.sort_by(|a, b| a.along.total_cmp(&b.along));
    }
}

/// The stations of a sweep that keeps its profile at a fixed angle to the faces `path` lies on,
/// one list for each of `runs` (the stretches of the path between its corners). `faces` gives, for
/// each point it is asked about, how far each face near it is and the face's normal there; a face
/// left out counts as further than `reach`. `twist` is what the section is turned about the path
/// over its whole length on top (radians), which brings the stations closer together.
///
/// A station stands at each end of a run and wherever the section has turned by a degree (more
/// only where that would take over 2048 of them).
///
/// # Errors
/// A path further than `reach` from the faces anywhere it was checked (every 0.1 mm of a path up
/// to 200 mm long), and the others of [`NormalsRefused`]; the first failure of `faces`.
pub fn stations_on_faces<E>(
    path: &[PathSpan],
    runs: &[Range<usize>],
    twist: f64,
    reach: f64,
    mut faces: impl FnMut(&[Vec3]) -> Result<Vec<Vec<Foot>>, E>,
) -> Result<Vec<Vec<SweepStation>>, StationsError<E>> {
    let refused = StationsError::Refused;
    let along = Along::new(path).ok_or(refused(NormalsRefused::Path))?;
    let total = along.total();
    if !(twist.is_finite() && reach.is_finite()) || runs.is_empty() {
        return Err(refused(NormalsRefused::Path));
    }
    // The whole path first, so that one off the faces is refused with its furthest point.
    let [fewest, most] = CHECKS;
    let checks = ((total / CHECK_STEP).ceil() as usize).clamp(fewest, most);
    let whole = 0..path.len();
    let places: Vec<f64> = (0..=checks)
        .map(|i| total * i as f64 / checks as f64)
        .collect();
    asked(&along, &whole, &places, reach, &mut faces)?;
    let mut out = Vec::with_capacity(runs.len());
    for run in runs {
        if run.start >= run.end || run.end > path.len() {
            return Err(refused(NormalsRefused::Path));
        }
        let twist = (twist / total).abs();
        out.push(run_stations(&along, run, twist, reach, &mut faces)?);
    }
    let first = out.first().and_then(|r| r.first());
    let last = out.last().and_then(|r| r.last());
    let closing = last
        .zip(first)
        .filter(|(a, b)| a.at.dist(b.at) <= 1e-6 && apart(a.tangent, b.tangent));
    let corners = out
        .windows(2)
        .filter_map(|w| w.first()?.last().zip(w.last()?.first()));
    for (before, after) in corners.chain(closing) {
        let angle = corner_offset(before, after).ok_or(refused(NormalsRefused::Path))?;
        if angle.abs() > APART {
            return Err(refused(NormalsRefused::Slant {
                at: before.at,
                angle,
            }));
        }
    }
    Ok(out)
}

/// At a corner of the path between the last station of one run and the first of the next, how far
/// the section turned through the corner is about the next run's direction (radians, right-handed)
/// from the next station's frame: none where the path crosses an edge squarely or turns on one
/// smooth face.
#[must_use]
pub fn corner_offset(before: &SweepStation, after: &SweepStation) -> Option<f64> {
    let ([t1, n1, _], [t2, n2, b2]) = (before.frame()?, after.frame()?);
    let carried = match t1.cross(t2).normalized() {
        Some(axis) => {
            let turn = t1.cross(t2).len().det_atan2(t1.dot(t2));
            rotate_about(n1, Vec3::new(0.0, 0.0, 0.0), axis, turn)
        }
        None => n1,
    };
    Some(carried.dot(b2).det_atan2(carried.dot(n2)))
}

/// The one normal every station has, where the path lies on flat faces of one direction.
#[must_use]
pub fn one_normal(runs: &[Vec<SweepStation>]) -> Option<Vec3> {
    let first = runs.first()?.first()?.normal;
    runs.iter()
        .flatten()
        .all(|s| s.normal.dist(first) <= 1e-9)
        .then_some(first)
}

/// The station of `run` nearest the share `f` (0 to 1) of its length.
#[must_use]
pub fn station_at_share(run: &[SweepStation], f: f64) -> Option<usize> {
    let (from, to) = (run.first()?.along, run.last()?.along);
    let s = from + (to - from) * f;
    (0..run.len()).min_by(|a, b| {
        let off = |i: &usize| run.get(*i).map_or(f64::INFINITY, |x| (x.along - s).abs());
        off(a).total_cmp(&off(b))
    })
}

/// The station `along` the path, between those of the run it is on: the cubic through the four
/// nearest.
fn station_between(runs: &[Vec<SweepStation>], along: f64) -> Option<SweepStation> {
    let run = runs
        .iter()
        .find(|r| r.last().is_some_and(|l| along <= l.along))
        .or_else(|| runs.last())?;
    let next = run.partition_point(|s| s.along < along);
    let from = next.saturating_sub(2).min(run.len().saturating_sub(4));
    let near: Vec<&SweepStation> = run.iter().skip(from).take(4).collect();
    let mut out = [Vec3::new(0.0, 0.0, 0.0); 3];
    for (i, a) in near.iter().enumerate() {
        let others = near.iter().enumerate().filter(|(j, _)| *j != i);
        let w: f64 = others
            .map(|(_, b)| (along - b.along) / (a.along - b.along))
            .product();
        for (sum, v) in out.iter_mut().zip([a.at, a.tangent, a.normal]) {
            *sum = *sum + v * w;
        }
    }
    let [at, tangent, normal] = out;
    Some(SweepStation {
        along,
        at,
        tangent: tangent.normalized()?,
        normal: normal.normalized()?,
    })
}

/// `plane`, standing `along` the path, carried back to where the path starts the way the sweep
/// over the faces carries it forward: from the frame there to the first station's.
#[must_use]
pub fn plane_at_start(plane: &Plane, along: f64, runs: &[Vec<SweepStation>]) -> Option<Plane> {
    let first = runs.first()?.first()?;
    let here = station_between(runs, along)?;
    let ([t0, n0, b0], [t, n, b]) = (first.frame()?, here.frame()?);
    let back = |v: Vec3| t0 * t.dot(v) + n0 * n.dot(v) + b0 * b.dot(v);
    let carried = Plane {
        origin: first.at + back(plane.origin - here.at),
        x: back(plane.x),
        y: back(plane.y),
    };
    (carried.origin.is_finite() && carried.x.is_finite() && carried.y.is_finite())
        .then_some(carried)
}

#[cfg(test)]
#[path = "normal_frames_tests.rs"]
mod tests;

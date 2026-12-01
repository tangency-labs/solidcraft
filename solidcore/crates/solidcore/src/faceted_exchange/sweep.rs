//! Straight extrusions as the sweeps a kernel builds exact solids from.
//!
//! An element that is one straight extrusion ([`ProfileExtrusion::is_straight`]) is a prism: its
//! profile, on the frame its placement gives, swept along that frame's normal ([`prism`]). Its
//! openings are sweeps too, gathered by the slab of space each runs through ([`slabs`]), so that
//! the openings of one slab can be cut as one tool. A circle with analytic source provenance
//! is that circle again, so a round hole is one
//! cylinder, not a prism of many sides.

use super::geometry::{Placement, ProfileExtrusion};
use crate::math::det;
use crate::Vec3;

type V3 = [f64; 3];

fn add(a: V3, b: V3) -> V3 {
    (Vec3::from(a) + b.into()).to_array()
}
fn sub(a: V3, b: V3) -> V3 {
    (Vec3::from(a) - Vec3::from(b)).to_array()
}
fn scale(a: V3, k: f64) -> V3 {
    (Vec3::from(a) * k).to_array()
}
fn dot(a: V3, b: V3) -> f64 {
    Vec3::from(a).dot(b.into())
}
fn cross(a: V3, b: V3) -> V3 {
    Vec3::from(a).cross(b.into()).to_array()
}

/// Why an interchange sweep cannot become an exact prism in the requested design.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SweepRefusal {
    /// The direction is not perpendicular to the profile.
    #[error("it is not extruded straight")]
    Oblique,
    /// The extrusion has no finite positive depth.
    #[error("it has no depth")]
    NoDepth,
    /// The host has no usable placement frame.
    #[error("its placement is not a frame")]
    InvalidFrame,
    /// A corner is outside the caller's coordinate limit.
    #[error("it lies further from the origin than a design holds")]
    OutsideDesign,
    /// The outer profile does not span an area.
    #[error("its profile has no area")]
    EmptyProfile,
    /// A declared ring has missing or non-finite coordinates.
    #[error("its profile contains an incomplete or non-finite ring")]
    InvalidProfile,
    /// An opening's direction is not perpendicular to its profile.
    #[error("an opening is not extruded straight")]
    ObliqueOpening,
    /// An opening has no usable placement frame.
    #[error("an opening's placement is not a frame")]
    InvalidOpeningFrame,
}

/// How far (mm) the end of an opening may lie inside the extent of its host, along the way it is
/// swept, and still be where that extent ends. A file's last digits put it there: a recess that
/// starts 5 nm inside the face it opens from would leave a skin as thin over itself, or a cavity
/// no wider than the recess under it, and no interchange reader copes with either.
const FLUSH: f64 = 1e-3;

/// Points of a profile nearer than this (mm) are one point: files repeat a point with its last
/// digits changed, and a side that short is none a kernel sweeps.
const SAME_POINT: f64 = 1e-4;

/// The plane a placement puts a profile on: its origin, and its X and Y, unit and square. The
/// profile's point (u, v) lies at `origin + u·x + v·y`; the normal is `x × y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Point on the profile plane.
    pub origin: [f64; 3],
    /// Unit direction of increasing profile X.
    pub x: [f64; 3],
    /// Unit direction of increasing profile Y.
    pub y: [f64; 3],
}

impl Frame {
    /// The frame of a placement: its origin, and its X and Y made unit and square. `None` when
    /// its axes span no plane or its origin is not a point.
    fn of(placement: &Placement) -> Option<Frame> {
        let unit = |v: V3| {
            let len = dot(v, v).sqrt();
            (len.is_finite() && len > 1e-9).then(|| scale(v, 1.0 / len))
        };
        let z = unit(placement.z_axis)?;
        let across = placement.x_axis;
        let x = unit(sub(across, scale(z, dot(across, z))))?;
        let origin = placement.origin;
        origin.iter().all(|c| c.is_finite()).then(|| Frame {
            origin,
            x,
            y: cross(z, x),
        })
    }

    fn normal(&self) -> V3 {
        cross(self.x, self.y)
    }

    /// Where the point (u, v) of a profile on it lies.
    fn at(&self, p: &[f64; 2]) -> V3 {
        add(add(self.origin, scale(self.x, p[0])), scale(self.y, p[1]))
    }
}

/// A closed ring of a profile.
#[derive(Clone, Debug, PartialEq)]
pub enum Ring {
    /// A whole circle, turning counter-clockwise or clockwise.
    Circle {
        /// Centre in the profile plane.
        centre: [f64; 2],
        /// Radius in millimetres.
        radius: f64,
        /// Positive orientation around the plane normal.
        counter_clockwise: bool,
    },
    /// A polygon: its corners in the order it runs round them, none repeating the one before.
    Polygon(Vec<[f64; 2]>),
}

/// A region of a profile: its outline, turning counter-clockwise, less its holes, which turn
/// clockwise.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// Counter-clockwise boundary.
    pub outer: Ring,
    /// Clockwise void boundaries.
    pub holes: Vec<Ring>,
}

/// Regions on a frame swept straight along its normal, from `start` to `end`: how far along it
/// from the frame's origin (mm).
#[derive(Clone, Debug, PartialEq)]
pub struct Sweep {
    /// Profile plane.
    pub frame: Frame,
    /// Lower signed sweep distance.
    pub start: f64,
    /// Upper signed sweep distance.
    pub end: f64,
    /// Profiles swept together.
    pub regions: Vec<Region>,
}

impl Sweep {
    /// An end of the sweep that lies less than [`FLUSH`] inside where `host` ends along it goes
    /// out past that end: the opening is meant to reach that face, and nothing of the host lies
    /// beyond it for the tool to take.
    fn reach_out(&mut self, host: &ProfileExtrusion<'_>) {
        let Some((low, high)) = extent(host, self.frame.origin, self.frame.normal()) else {
            return;
        };
        if self.start > low && self.start - low <= FLUSH {
            self.start = low - FLUSH;
        }
        if self.end < high && high - self.end <= FLUSH {
            self.end = high + FLUSH;
        }
    }
}

/// A straight extrusion as a prism: its profile, on the frame its placement gives, swept along
/// that frame's normal (or against it, for one extruded downwards). `limit` is how far from the
/// origin (mm) a solid may reach; the error says why the extrusion is no prism.
pub fn prism(
    extrusion: &ProfileExtrusion<'_>,
    limit: f64,
    circle_samples: usize,
) -> Result<Sweep, SweepRefusal> {
    let against = extrusion.is_straight().ok_or(SweepRefusal::Oblique)?;
    let depth = extrusion.depth_mm;
    if !(depth.is_finite() && depth > 1e-6) {
        return Err(SweepRefusal::NoDepth);
    }
    let frame = Frame::of(extrusion.placement).ok_or(SweepRefusal::InvalidFrame)?;
    let (start, end) = if against { (-depth, 0.0) } else { (0.0, depth) };
    let normal = frame.normal();
    let reach = |p: &[f64; 2], along: f64| {
        add(frame.at(p), scale(normal, along))
            .iter()
            .all(|c| c.is_finite() && c.abs() <= limit)
    };
    if !extrusion
        .profile
        .iter()
        .all(|p| reach(p, start) && reach(p, end))
    {
        return Err(SweepRefusal::OutsideDesign);
    }
    let analytic = |at| extrusion.analytic_rings.get(at).copied().unwrap_or(false);
    let outer = ring(extrusion.profile, true, analytic(0), circle_samples)?
        .ok_or(SweepRefusal::EmptyProfile)?;
    let holes: Vec<_> = extrusion
        .holes
        .iter()
        .enumerate()
        .map(|(at, hole)| ring(hole, false, analytic(at + 1), circle_samples))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect();
    let fits = |ring: &Ring| match ring {
        Ring::Polygon(points) => points.iter().all(|p| reach(p, start) && reach(p, end)),
        Ring::Circle { centre, radius, .. } => {
            let centre = frame.at(centre);
            [start, end].into_iter().all(|along| {
                let centre = add(centre, scale(normal, along));
                centre
                    .into_iter()
                    .zip(frame.x)
                    .zip(frame.y)
                    .all(|((c, x), y)| {
                        let extent = radius * det::hypot(x, y);
                        c.is_finite() && extent.is_finite() && c.abs() + extent <= limit
                    })
            })
        }
    };
    if !std::iter::once(&outer).chain(&holes).all(fits) {
        return Err(SweepRefusal::OutsideDesign);
    }
    Ok(Sweep {
        frame,
        start,
        end,
        regions: vec![Region { outer, holes }],
    })
}

/// The openings of `host` by the slab of space each is swept through (between the same two
/// planes), in the order they come: a sweep for each slab, its regions the openings' profiles
/// on the frame of the first of them. An opening of no depth or no area is left out. Each
/// sweep's ends reach out past `host`'s faces they lie a hair inside ([`FLUSH`]).
pub fn slabs<'a>(
    host: &ProfileExtrusion<'_>,
    openings: impl IntoIterator<Item = ProfileExtrusion<'a>>,
    circle_samples: usize,
) -> Result<Vec<Sweep>, SweepRefusal> {
    let mut slabs: Vec<Sweep> = Vec::new();
    for opening in openings {
        let against = opening.is_straight().ok_or(SweepRefusal::ObliqueOpening)?;
        let depth = opening.depth_mm;
        if !(depth.is_finite() && depth > 1e-6) {
            continue;
        }
        let frame = Frame::of(opening.placement).ok_or(SweepRefusal::InvalidOpeningFrame)?;
        let (start, end) = if against { (-depth, 0.0) } else { (0.0, depth) };
        let normal = frame.normal();
        // The slab it runs through, as one already found tells it: along that one's normal.
        let same = slabs.iter().position(|slab| {
            let across = slab.frame.normal();
            let turn = dot(normal, across);
            let level = dot(sub(frame.origin, slab.frame.origin), across);
            let (from, to) = if turn > 1.0 - 1e-9 {
                (level + start, level + end)
            } else if turn < -(1.0 - 1e-9) {
                (level - end, level - start)
            } else {
                return false;
            };
            (from - slab.start).abs() < 1e-6 && (to - slab.end).abs() < 1e-6
        });
        // Its profile on the slab's frame.
        let onto = same
            .and_then(|at| slabs.get(at))
            .map_or(frame, |slab| slab.frame);
        let place = |ring: &[[f64; 2]]| -> Vec<[f64; 2]> {
            ring.iter()
                .map(|p| {
                    let from = sub(frame.at(p), onto.origin);
                    [dot(from, onto.x), dot(from, onto.y)]
                })
                .collect()
        };
        let analytic = |at| opening.analytic_rings.get(at).copied().unwrap_or(false);
        let Some(outer) = ring(&place(opening.profile), true, analytic(0), circle_samples)? else {
            continue;
        };
        let holes = opening
            .holes
            .iter()
            .enumerate()
            .map(|(at, hole)| ring(&place(hole), false, analytic(at + 1), circle_samples))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .flatten()
            .collect();
        let region = Region { outer, holes };
        if let Some(at) = same {
            slabs
                .get_mut(at)
                .ok_or(SweepRefusal::InvalidOpeningFrame)?
                .regions
                .push(region);
        } else {
            slabs.push(Sweep {
                frame,
                start,
                end,
                regions: vec![region],
            });
        }
    }
    for slab in &mut slabs {
        slab.reach_out(host);
    }
    Ok(slabs)
}

/// The least and the most that a straight extrusion's solid reaches along the unit vector
/// `across`, measured from the point `from`: the levels of its corners.
fn extent(extrusion: &ProfileExtrusion<'_>, from: V3, across: V3) -> Option<(f64, f64)> {
    let frame = Frame::of(extrusion.placement)?;
    let depth = extrusion.depth_mm;
    let (start, end) = if extrusion.is_straight()? {
        (-depth, 0.0)
    } else {
        (0.0, depth)
    };
    let normal = frame.normal();
    let mut levels = extrusion.profile.iter().flat_map(|p| {
        let corner = sub(frame.at(p), from);
        [start, end].map(|along| dot(add(corner, scale(normal, along)), across))
    });
    let first = levels.next()?;
    Some(levels.fold((first, first), |(low, high), level| {
        (low.min(level), high.max(level))
    }))
}

/// A closed polygon as a ring that turns counter-clockwise (or clockwise, for a hole), without
/// points that repeat the one before; `Ok(None)` for one that encloses no area.
/// Incomplete or non-finite rings are refused. Only analytic source provenance permits a circle.
fn ring(
    points: &[[f64; 2]],
    counter_clockwise: bool,
    analytic: bool,
    circle_samples: usize,
) -> Result<Option<Ring>, SweepRefusal> {
    if points.len() < 3 || !points.iter().flatten().all(|x| x.is_finite()) {
        return Err(SweepRefusal::InvalidProfile);
    }
    let mut kept: Vec<[f64; 2]> = Vec::new();
    for p in points {
        if kept
            .last()
            .is_none_or(|last| det::hypot(last[0] - p[0], last[1] - p[1]) > SAME_POINT)
        {
            kept.push(*p);
        }
    }
    // The last point joins the first: one that repeats it adds nothing.
    while kept.len() > 1
        && kept
            .first()
            .zip(kept.last())
            .is_some_and(|(a, b)| det::hypot(a[0] - b[0], a[1] - b[1]) <= SAME_POINT)
    {
        kept.pop();
    }
    if kept.len() < 3 {
        return Ok(None);
    }
    if let Some((centre, radius)) = analytic.then(|| circle_of(&kept, circle_samples)).flatten() {
        return Ok(Some(Ring::Circle {
            centre,
            radius,
            counter_clockwise,
        }));
    }
    let area = super::geometry::signed_area(&kept);
    if !area.is_finite() {
        return Err(SweepRefusal::InvalidProfile);
    }
    if area.abs() <= 5e-10 {
        return Ok(None);
    }
    if (area > 0.0) != counter_clockwise {
        kept.reverse();
    }
    Ok(Some(Ring::Polygon(kept)))
}

/// The circle a ring's points lie on, when they are that circle as the reader samples one
/// (the specified number of points, all as far from their middle and evenly spaced round it): its
/// centre and radius. This only validates a known analytic source; it does not infer provenance.
fn circle_of(points: &[[f64; 2]], circle_samples: usize) -> Option<([f64; 2], f64)> {
    let count = points.len();
    if count < 3 || count != circle_samples {
        return None;
    }
    let middle = points
        .iter()
        .fold([0.0, 0.0], |sum, p| [sum[0] + p[0], sum[1] + p[1]])
        .map(|c| c / count as f64);
    let radius = points
        .iter()
        .map(|p| det::hypot(p[0] - middle[0], p[1] - middle[1]))
        .sum::<f64>()
        / count as f64;
    if !(radius.is_finite() && radius > 1e-6) {
        return None;
    }
    let near = radius * 1e-6;
    let step = 2.0 * radius * det::sin(std::f64::consts::PI / count as f64);
    let round = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .all(|(p, next)| {
            (det::hypot(p[0] - middle[0], p[1] - middle[1]) - radius).abs() <= near
                && (det::hypot(next[0] - p[0], next[1] - p[1]) - step).abs() <= near
        });
    round.then_some((middle, radius))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_holes_are_not_silently_filled() {
        let placement = Placement::default();
        let host = ProfileExtrusion {
            profile: &[[0., 0.], [10., 0.], [10., 10.], [0., 10.]],
            holes: &[],
            analytic_rings: &[],
            depth_mm: 1.,
            direction: [0., 0., 1.],
            placement: &placement,
        };
        for hole in [
            vec![[1., 1.], [2., 1.], [2., f64::NAN]],
            vec![[1., 1.], [2., 1.]],
        ] {
            let holes = [hole];
            let opening = ProfileExtrusion {
                holes: &holes,
                ..host
            };
            assert!(prism(&opening, 100., 36).is_err());
            assert!(slabs(&host, [opening], 36).is_err());
        }
    }

    #[test]
    fn analytic_circle_extrema_must_fit_the_design() {
        let placement = Placement::default();
        let extrusion = ProfileExtrusion {
            profile: &[[3., 4.], [-4., 3.], [-3., -4.], [4., -3.]],
            holes: &[],
            analytic_rings: &[true],
            depth_mm: 1.,
            direction: [0., 0., 1.],
            placement: &placement,
        };
        assert_eq!(prism(&extrusion, 4.5, 4), Err(SweepRefusal::OutsideDesign));
        assert!(prism(&extrusion, 5., 4).is_ok());
    }

    #[test]
    fn zero_area_openings_do_not_leave_empty_slabs() {
        let placement = Placement::default();
        let host = ProfileExtrusion {
            profile: &[[0., 0.], [10., 0.], [10., 10.], [0., 10.]],
            holes: &[],
            analytic_rings: &[],
            depth_mm: 1.,
            direction: [0., 0., 1.],
            placement: &placement,
        };
        let opening = ProfileExtrusion {
            profile: &[[1., 1.], [2., 1.], [3., 1.]],
            ..host
        };
        assert!(slabs(&host, [opening], 36).unwrap().is_empty());
    }

    #[test]
    fn a_matching_polygon_needs_analytic_provenance_to_become_a_circle() {
        let points: Vec<_> = (0..12)
            .map(|k| {
                let a = std::f64::consts::TAU * f64::from(k) / 12.;
                [14. + 2. * det::cos(a), 20. + 2. * det::sin(a)]
            })
            .collect();
        let placement = Placement::default();
        let literal = ProfileExtrusion {
            profile: &points,
            holes: &[],
            analytic_rings: &[],
            depth_mm: 6.,
            direction: [0., 0., -1.],
            placement: &placement,
        };
        let sweep = prism(&literal, 100., 12).unwrap();
        assert_eq!((sweep.start, sweep.end), (-6., 0.));
        assert!(matches!(sweep.regions[0].outer, Ring::Polygon(_)));
        let analytic = ProfileExtrusion {
            analytic_rings: &[true],
            ..literal
        };
        let circle = &prism(&analytic, 100., 12).unwrap().regions[0].outer;
        assert!(matches!(circle, Ring::Circle { radius, .. } if (*radius - 2.).abs() < 1e-12));
        let oblique = ProfileExtrusion {
            direction: [1., 0., 1.],
            ..analytic
        };
        assert_eq!(prism(&oblique, 100., 12), Err(SweepRefusal::Oblique));
    }

    #[test]
    fn opposed_openings_on_the_same_slab_keep_their_placed_regions() {
        let placement = Placement::default();
        let ring = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        let host = ProfileExtrusion {
            profile: &ring,
            holes: &[],
            analytic_rings: &[],
            depth_mm: 10.,
            direction: [0., 0., 1.],
            placement: &placement,
        };
        let reverse = Placement {
            origin: [5., 0., 10.],
            z_axis: [0., 0., -1.],
            ..placement.clone()
        };
        let openings = slabs(
            &host,
            [
                host,
                ProfileExtrusion {
                    placement: &reverse,
                    ..host
                },
            ],
            36,
        )
        .unwrap();
        assert_eq!(openings.len(), 1);
        assert_eq!(openings[0].regions.len(), 2);
        assert_eq!((openings[0].start, openings[0].end), (0., 10.));
        assert!(
            matches!(&openings[0].regions[1].outer, Ring::Polygon(p) if p.contains(&[6., -1.]))
        );
    }
}

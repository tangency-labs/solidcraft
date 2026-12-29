//! (not in the fork, tangency-labs/solidcraft#41690) What stands on a blended face and leans,
//! carried on along its own lean.
//!
//! A blend carried past its edge's ends keeps the material under what stands in its band, so a
//! pin's sides run on down to the blend's face ([`super::BandFace`]). Square to the face, that
//! material goes on with the sides of an upright pin; under one that leans it made a post of its
//! own with a kink at the foot, which is not the pin and is of another volume. Where every side
//! of what stands there runs one way (flat sides and round ones of one direction: a pin, a rib, a
//! slot's outline, extruded), [`leaning_columns`] gives what carries it on exactly: its section
//! square to that way.

use super::{faces_in_plane, BandFace};
use crate::blend::fill_past_rim::exact_implicit_of;
use crate::eval::Frame;
use crate::geom::tol::{brep_approx_tol_3d, leans_within, SmallTopoType};
use crate::math::{det, Point2, Vec2};
use crate::prism::profile::{axes, cross2, height, to_local, to_world, Loop2, Region2, Seg2};
use crate::prism::sheet::planar_face_regions;
use crate::surface::implicit::Implicit;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, FaceId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

/// The least cosine between the plane's normal and the way of what stands on it: one that lies
/// flatter runs along the plane rather than on into the part.
const FLATTEST: f64 = 1e-2;

/// What carries a leaning boss on through the plane it stands on.
#[derive(Debug, Clone)]
pub struct LeaningColumn {
    /// Its footprint, in the coordinates of the frame it was asked for.
    pub foot: Region2,
    /// The plane square to its sides: its normal runs along them.
    pub frame: Frame,
    /// Its section in that plane.
    pub region: Region2,
    /// Along the frame's normal, from past the depth asked for on one side of the footprint to
    /// past it on the other.
    pub levels: [f64; 2],
}

impl LeaningColumn {
    /// Whether `part`, a footprint in the same frame that a layer along the edge may have cut, is
    /// of the column's own: the column's holds a point inside it. (The middle of its corners can
    /// lie outside it, in the notch of a U or a ring's hole.)
    #[must_use]
    pub fn stands_on(&self, part: &Region2) -> bool {
        point_inside(part).is_some_and(|p| holds(&self.foot, p))
    }
}

/// How many heights [`point_inside`] looks across a region at.
const HEIGHTS: u32 = 15;

/// Whether `region` holds `p`: inside its outer loop and in none of its holes.
fn holds(region: &Region2, p: Point2) -> bool {
    region.outer.holds(p) == Some(true) && region.holes.iter().all(|h| h.holds(p) == Some(false))
}

/// A point inside `region`: the middle of the widest of its stretches at some heights that it
/// holds. The stretches are read off its corners and the middles of its segments, and whether it
/// holds the point off the curves themselves.
fn point_inside(region: &Region2) -> Option<Point2> {
    let mut sides: Vec<(Point2, Point2)> = Vec::new();
    for ring in std::iter::once(&region.outer).chain(&region.holes) {
        for s in &ring.segs {
            let middle = s.point_at(0.5);
            sides.push((s.start(), middle));
            sides.push((middle, s.end()));
        }
    }
    let (low, high) = sides
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), (a, b)| {
            (l.min(a.y).min(b.y), h.max(a.y).max(b.y))
        });
    let mut stretches: Vec<(f64, Point2)> = Vec::new();
    for i in 1..=HEIGHTS {
        let y = low + (high - low) * f64::from(i) / f64::from(HEIGHTS + 1);
        let mut at: Vec<f64> = sides
            .iter()
            .filter(|(a, b)| (a.y > y) != (b.y > y))
            .map(|(a, b)| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y))
            .collect();
        at.sort_by(f64::total_cmp);
        let mut at = at.into_iter();
        while let (Some(from), Some(to)) = (at.next(), at.next()) {
            stretches.push((to - from, Point2::new((from + to) * 0.5, y)));
        }
    }
    stretches.sort_by(|a, b| b.0.total_cmp(&a.0));
    stretches
        .into_iter()
        .map(|(_, p)| p)
        .find(|&p| holds(region, p))
}

impl BandFace {
    /// Whether one of `corners` lies in the face's plane within `tolerance`.
    #[must_use]
    pub fn touched_by(&self, corners: &[Point3], tolerance: f64) -> bool {
        corners
            .iter()
            .any(|&c| height(&self.frame, c).abs() <= tolerance)
    }
}

/// A side of what stands on the plane.
#[derive(Debug, Clone, Copy)]
enum Side {
    /// Flat, with this normal.
    Flat(Vec3),
    /// Round: a cylinder about the axis through the point along the unit direction.
    Round(Point3, Vec3, f64),
}

/// The sides of the face `f` of the `there` in one plane; `None` where one is neither flat nor a
/// cylinder.
fn sides(k: &Kernel, b: &Brep, f: FaceId, there: &[FaceId]) -> Result<Option<Vec<Side>>> {
    let mut out = Vec::new();
    for e in face_edges(b, f)? {
        for wall in edge::faces(b, e, None)? {
            if there.contains(&wall) {
                continue;
            }
            out.push(match exact_implicit_of(k, b, wall)? {
                Some(Implicit::Plane { normal, .. }) => Side::Flat(normal),
                Some(Implicit::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle: 0.0,
                }) => Side::Round(origin, axis, radius),
                _ => return Ok(None),
            });
        }
    }
    Ok(Some(out))
}

/// The one way all `sides` run, on the side of `up`; `None` where two differ by more than
/// `within` over `depth`, or nothing tells it.
fn way(sides: &[Side], up: Vec3, depth: f64, within: f64) -> Option<Vec3> {
    let round = sides.iter().find_map(|s| match s {
        Side::Round(_, axis, _) => Some(*axis),
        Side::Flat(_) => None,
    });
    // (of the flat sides, the two nearest square to each other tell it best)
    let flats = || {
        sides.iter().filter_map(|s| match s {
            Side::Flat(n) => Some(*n),
            Side::Round(..) => None,
        })
    };
    let across = round.or_else(|| {
        flats()
            .flat_map(|a| flats().map(move |b| a.cross(b)))
            .max_by(|a, b| a.length().total_cmp(&b.length()))
    })?;
    let (sine, d) = across.length_and_unit()?;
    if sine <= FLATTEST {
        return None;
    }
    let d = if d.dot(up) < 0.0 { -d } else { d };
    let rise = d.dot(up);
    if rise <= FLATTEST {
        return None;
    }
    sides
        .iter()
        .all(|s| {
            let off = match s {
                Side::Flat(n) => n.dot(d).abs(),
                Side::Round(_, axis, _) => axis.cross(d).length(),
            };
            leans_within(off, depth / rise, within)
        })
        .then_some(d)
}

/// The conic arc from `a` to `b` with its middle at `mid` as an arc of one of the `circles`
/// (centre and radius) it lies on within `within`, with which one that is.
fn on_circle(
    [a, mid, b]: [Point2; 3],
    circles: &[(Point2, f64)],
    within: f64,
) -> Option<(usize, Seg2)> {
    let (i, &(center, radius)) = circles.iter().enumerate().find(|(_, (c, r))| {
        [a, mid, b]
            .iter()
            .all(|p| ((*p - *c).length() - r).abs() <= within)
    })?;
    let turn = |from: Vec2, to: Vec2| det::atan2(cross2(from, to), from.dot(to));
    let (u, m, v) = (a - center, mid - center, b - center);
    let arc = Seg2::Arc {
        center,
        radius,
        start: det::atan2(u.y, u.x),
        sweep: turn(u, m) + turn(m, v),
    };
    Some((i, arc))
}

/// `segs`, each with the circle it is an arc of, with arcs of one circle that follow each other
/// made one: a pin's whole outline is one circle, as its side is one cylinder.
fn arcs_joined(segs: Vec<(Option<usize>, Seg2)>) -> Loop2 {
    let mut out: Vec<(Option<usize>, Seg2)> = Vec::new();
    let longer = |last: &mut Seg2, next: &Seg2| {
        if let (Seg2::Arc { sweep, .. }, Seg2::Arc { sweep: more, .. }) = (last, next) {
            *sweep += more;
        }
    };
    for (on, seg) in segs {
        match out.last_mut() {
            Some((had, last)) if on.is_some() && *had == on => longer(last, &seg),
            _ => out.push((on, seg)),
        }
    }
    // (the outline may start partway along one)
    let round_the_start = match out.as_slice() {
        [(Some(a), _), .., (Some(z), _)] => a == z,
        _ => false,
    };
    if round_the_start {
        if let (Some((_, mut last)), Some((_, first))) = (out.pop(), out.first_mut()) {
            longer(&mut last, first);
            *first = last;
        }
    }
    if let [(Some(_), Seg2::Arc { sweep, .. })] = out.as_mut_slice() {
        *sweep = crate::math::TWO_PI * sweep.signum();
    }
    Loop2 {
        segs: out.into_iter().map(|(_, s)| s).collect(),
    }
}

/// Whether something that stands on `frame`'s plane in `b` leans: one of its flat or round sides
/// is off square to the plane by more than the body's tolerance over `depth`.
///
/// # Errors
/// The kernel's errors from the topology walk.
pub fn stands_leaning(
    k: &Kernel,
    b: &mut Brep,
    frame: &Frame,
    depth: f64,
    tolerance: f64,
) -> Result<bool> {
    let (_, _, _, up) = axes(frame);
    let within = brep_approx_tol_3d(k, b, SmallTopoType::NormalSize);
    let there = faces_in_plane(k, b, frame, tolerance)?;
    for &f in &there {
        let Some(sides) = sides(k, b, f, &there)? else {
            continue;
        };
        let upright = sides.iter().all(|s| {
            let off = match s {
                Side::Flat(n) => n.dot(up).abs(),
                Side::Round(_, axis, _) => axis.cross(up).length(),
            };
            leans_within(off, depth, within)
        });
        if !upright {
            return Ok(true);
        }
    }
    Ok(false)
}

/// What carries each boss of `b` that leans on `frame`'s plane on through it, `depth` and more
/// past the plane on both sides. One whose sides do not all run one way (a tapered boss), or are
/// neither flat nor cylinders, is left out, and so is an upright one.
///
/// # Errors
/// The kernel's errors from the topology walk and the read of the footprints.
pub fn leaning_columns(
    k: &Kernel,
    b: &mut Brep,
    frame: &Frame,
    depth: f64,
    tolerance: f64,
) -> Result<Vec<LeaningColumn>> {
    let (_, _, _, up) = axes(frame);
    let within = brep_approx_tol_3d(k, b, SmallTopoType::NormalSize);
    let there = faces_in_plane(k, b, frame, tolerance)?;
    let mut out = Vec::new();
    for &f in &there {
        let Some(sides) = sides(k, b, f, &there)? else {
            continue;
        };
        let Some(d) = way(&sides, up, depth, within) else {
            continue;
        };
        if leans_within(d.cross(up).length(), depth, within) {
            continue;
        }
        let feet = planar_face_regions(k, b, frame, tolerance, |g, _| Ok(g == f))?.regions;
        for foot in feet {
            if let Some(column) = column(frame, foot, d, &sides, depth, within) {
                out.push(column);
            }
        }
    }
    Ok(out)
}

/// The column of the footprint `foot` whose `sides` run along `d`.
fn column(
    frame: &Frame,
    foot: Region2,
    d: Vec3,
    sides: &[Side],
    depth: f64,
    within: f64,
) -> Option<LeaningColumn> {
    let (_, _, _, up) = axes(frame);
    let (_, x) = up.cross(d).length_and_unit()?;
    let y = d.cross(x);
    let o = to_world(frame, foot.outer.segs.first()?.start(), 0.0);
    let square = Frame {
        origin: [o.x, o.y, o.z],
        x_axis: [x.x, x.y, x.z],
        y_axis: [y.x, y.y, y.z],
    };
    let circles: Vec<(Point2, f64)> = sides
        .iter()
        .filter_map(|s| match s {
            Side::Round(at, _, r) => Some((to_local(&square, *at), *r)),
            Side::Flat(_) => None,
        })
        .collect();
    let along = |p: Point2| to_local(&square, to_world(frame, p, 0.0));
    let turned = |l: &Loop2| -> Option<Loop2> {
        let mut segs = Vec::new();
        for s in &l.segs {
            segs.push(match s {
                Seg2::Line { a, b } => (
                    None,
                    Seg2::Line {
                        a: along(*a),
                        b: along(*b),
                    },
                ),
                Seg2::Conic { a, b, .. } => {
                    let (on, arc) =
                        on_circle([*a, s.point_at(0.5), *b].map(along), &circles, within)?;
                    (Some(on), arc)
                }
                _ => return None,
            });
        }
        Some(arcs_joined(segs))
    };
    let region = Region2 {
        outer: turned(&foot.outer)?,
        holes: foot.holes.iter().map(turned).collect::<Option<_>>()?,
    };
    let mut levels = [0.0_f64; 2];
    for s in foot.loops().flat_map(|l| &l.segs) {
        for p in [s.start(), s.point_at(0.5)] {
            let h = height(&square, to_world(frame, p, 0.0));
            levels = [levels[0].min(h), levels[1].max(h)];
        }
    }
    // (the middles and ends of a curved outline's pieces may fall short of its farthest point)
    let past = 2.0 * depth / d.dot(up) + (levels[1] - levels[0]);
    Some(LeaningColumn {
        foot,
        frame: square,
        region,
        levels: [levels[0] - past, levels[1] + past],
    })
}

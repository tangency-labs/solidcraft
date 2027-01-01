//! What can be taken off a part one piece at a time, read back from its faces: rounds and bevels
//! ([`blends`]), holes ([`holes`]), pockets, steps and openings ([`cuts`]), and what stands on a
//! face ([`bosses`]).
//!
//! Each piece is the set of faces that would be gone with it, and what a feature needs to put it
//! back: the edges to round, a hole's axis and sizes, a cut's outline and its two levels. Whether
//! the faces beside it close the gap is for the kernel to say. With every piece off, what is left is
//! the blank, for [`crate::prism`] or [`crate::turned`] to read.

use std::f64::consts::PI;

use cad_values::{Plane, Vec2, Vec3};

use crate::det::DetMath;
use crate::prism::{Curve, Profile, Step, along, in_order, lowest, sides};
use crate::shell::{Shell, meet, radial, slack, widest_gap};
use crate::turned::{Axis, Shape, Tolerance, reach};
use crate::vec_geom::Vec3Geom;

/// How a blend sits on its edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlendSize {
    /// A round of this radius.
    Radius(f64),
    /// A bevel, by how far it is set back on the first face beside it and on the other.
    Setbacks([f64; 2]),
}

/// Rounds or bevels of one size, made together.
#[derive(Clone, Debug, PartialEq)]
pub struct Blend {
    /// Their size.
    pub size: BlendSize,
    /// Whether they take material off, as at an outer edge.
    pub convex: bool,
    /// A point on each edge they stand for, where the faces beside them would meet.
    pub edges: Vec<Vec3>,
    /// For a bevel, itself and the two faces beside its first edge, the first the one the first
    /// setback is on; for a round, itself.
    pub sample: [usize; 3],
    /// Its faces, by index.
    pub faces: Vec<usize>,
    /// How many corners it runs round or fills.
    corners: usize,
}

/// One face or patch of a blend, before the ones of a size are put together.
struct Piece {
    size: BlendSize,
    convex: bool,
    edge: Option<Vec3>,
    /// The way a straight one runs.
    way: Option<Vec3>,
    sample: [usize; 3],
    faces: Vec<usize>,
}

/// The rounds and bevels to take off first: those that run round others' corners before those, the
/// smaller before the larger.
#[must_use]
pub fn blends(shell: &Shell, tol: &Tolerance) -> Vec<Blend> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut seen = vec![false; shell.faces.len()];
    for f in 0..shell.faces.len() {
        if seen.get(f).copied().unwrap_or(true) {
            continue;
        }
        let patch = shell.patch(f, tol);
        for &g in &patch {
            if let Some(s) = seen.get_mut(g) {
                *s = true;
            }
        }
        let piece = match shell.shape(f) {
            Shape::Cylinder { .. } => cylinder_round(shell, &patch, tol),
            Shape::Torus { .. } => ring_round(shell, &patch, tol),
            Shape::Plane { .. } if patch.len() == 1 => flat_bevel(shell, f, tol),
            Shape::Cone { .. } => cone_bevel(shell, &patch, tol),
            _ => None,
        };
        pieces.extend(piece);
    }
    // A ball between rounds of its radius.
    let balls: Vec<Piece> = (0..shell.faces.len())
        .filter_map(|f| {
            let Shape::Sphere {
                radius, outward, ..
            } = shell.shape(f)
            else {
                return None;
            };
            let same = |p: &&Piece| {
                p.convex == outward
                    && matches!(p.size, BlendSize::Radius(r) if (r - radius).abs() <= tol.length)
            };
            let beside = shell.beside(&[f]);
            let on = |p: &&Piece| p.faces.iter().any(|g| beside.contains(g));
            (pieces.iter().filter(same).filter(on).count() >= 2).then(|| Piece {
                size: BlendSize::Radius(radius),
                convex: outward,
                edge: None,
                way: None,
                sample: [f; 3],
                faces: vec![f],
            })
        })
        .collect();
    pieces.extend(balls);
    together(shell, &pieces, tol)
}

/// Pieces of one size that touch, or run the same way, as one blend each.
fn together(shell: &Shell, pieces: &[Piece], tol: &Tolerance) -> Vec<Blend> {
    let mut of: Vec<usize> = (0..pieces.len()).collect();
    let same_size = |a: &Piece, b: &Piece| match (a.size, b.size) {
        (BlendSize::Radius(r), BlendSize::Radius(s)) => (r - s).abs() <= tol.length,
        (BlendSize::Setbacks([a1, a2]), BlendSize::Setbacks([b1, b2])) => {
            let equal = (a1 - a2).abs() <= tol.length && (b1 - b2).abs() <= tol.length;
            // Of unequal ones only those measured on one face can share a feature.
            let one = shell
                .shape(a.sample[1])
                .same_as(&shell.shape(b.sample[1]), tol);
            (a1 - b1).abs() <= tol.length && (a2 - b2).abs() <= tol.length && (equal || one)
        }
        _ => false,
    };
    for i in 0..pieces.len() {
        for j in 0..i {
            let (Some(a), Some(b)) = (pieces.get(i), pieces.get(j)) else {
                continue;
            };
            if a.convex != b.convex || !same_size(a, b) {
                continue;
            }
            let beside = shell.beside(&a.faces);
            let touch = b.faces.iter().any(|f| beside.contains(f));
            let parallel =
                matches!((a.way, b.way), (Some(u), Some(v)) if u.cross(v).len() <= slack(tol));
            if touch || parallel {
                let (from, to) = (of.get(i).copied(), of.get(j).copied());
                if let (Some(from), Some(to)) = (from, to) {
                    of.iter_mut().filter(|o| **o == from).for_each(|o| *o = to);
                }
            }
        }
    }
    let mut out: Vec<Blend> = Vec::new();
    let mut groups = of.clone();
    groups.sort_unstable();
    groups.dedup();
    for group in groups {
        let own: Vec<&Piece> = pieces
            .iter()
            .zip(&of)
            .filter(|(_, o)| **o == group)
            .map(|(p, _)| p)
            .collect();
        let Some(first) = own.iter().find(|p| p.edge.is_some()) else {
            continue;
        };
        let mut faces: Vec<usize> = own.iter().flat_map(|p| p.faces.iter().copied()).collect();
        faces.sort_unstable();
        out.push(Blend {
            size: first.size,
            convex: first.convex,
            edges: own.iter().filter_map(|p| p.edge).collect(),
            sample: first.sample,
            faces,
            corners: own.iter().filter(|p| p.way.is_none()).count(),
        });
    }
    let size = |b: &Blend| match b.size {
        BlendSize::Radius(r) => r,
        BlendSize::Setbacks([a, b]) => a.max(b),
    };
    out.sort_by(|a, b| {
        (b.corners > 0)
            .cmp(&(a.corners > 0))
            .then(size(a).total_cmp(&size(b)))
            .then(a.faces.cmp(&b.faces))
    });
    out
}

/// Whether two outward directions at an edge go on into each other.
fn smooth(a: Option<Vec3>, b: Option<Vec3>, tol: &Tolerance) -> bool {
    // At an edge known within a length, a round of a few millimetres leans by up to its root.
    let most = (150.0 * tol.angle).max(0.02);
    matches!((a, b), (Some(a), Some(b)) if a.dot(b) > 0.0 && a.cross(b).len() <= most)
}

/// The two flat faces, not parallel, that a round or bevel lies between, each with a point on it.
type Flat = (usize, Vec3, Vec3);

/// Where the edge between two flat faces ran, in the middle of what `rim` covers of it.
fn sharp(a: Flat, b: Flat, rim: &[Vec3]) -> Option<(Vec3, Vec3)> {
    let way = a.1.cross(b.1).normalized()?;
    let [lo, hi] = reach(rim.iter().map(|p| p.dot(way)))?;
    let at = meet([(a.1, a.2), (b.1, b.2), (way, way * (0.5 * (lo + hi)))])?;
    Some((at, way))
}

/// A cylinder that goes on into a flat face on each side.
fn cylinder_round(shell: &Shell, patch: &[usize], tol: &Tolerance) -> Option<Piece> {
    let f = *patch.first()?;
    let own = shell.shape(f);
    let Shape::Cylinder {
        axis,
        radius,
        outward,
        ..
    } = own
    else {
        return None;
    };
    let mut on: Vec<Flat> = Vec::new();
    for (step, n) in shell.border(patch) {
        let Shape::Plane { point, normal } = shell.shape(n) else {
            continue;
        };
        let (Some(a), Some(b)) = (step.points.first(), step.points.last()) else {
            continue;
        };
        let straight = (*b - *a)
            .normalized()
            .is_some_and(|u| u.cross(axis).len() <= slack(tol));
        let known = on
            .iter()
            .any(|(g, ..)| shell.shape(*g).same_as(&shell.shape(n), tol));
        if straight && !known && smooth(own.normal_at(*a), Some(normal), tol) {
            on.push((n, normal, point));
        }
    }
    let [a, b] = on.as_slice() else { return None };
    let (edge, way) = sharp(*a, *b, &shell.rim(patch))?;
    Some(Piece {
        size: BlendSize::Radius(radius),
        convex: outward,
        edge: Some(edge),
        way: Some(way),
        sample: [f; 3],
        faces: patch.to_vec(),
    })
}

/// The middle, about an axis, of the part of a round that `rim` covers: a point `radius` from the
/// axis at the height of `level`.
fn on_circle(rim: &[Vec3], origin: Vec3, axis: Vec3, radius: f64, level: Vec3) -> Option<Vec3> {
    let (from, wide) = widest_gap(rim, origin, axis);
    let x = axis.any_perp();
    let y = axis.cross(x);
    let covered = 2.0 * PI - wide;
    let at = if wide < PI / 3.0 {
        from
    } else {
        from + wide + 0.5 * covered
    };
    let out = x * at.det_cos() + y * at.det_sin();
    let centre = origin + axis * (level - origin).dot(axis);
    (radius > 0.0).then(|| centre + out * radius)
}

/// The flat face square to `axis` and the round one about it beside `patch`.
fn flat_and_round(
    shell: &Shell,
    patch: &[usize],
    origin: Vec3,
    axis: Vec3,
    tol: &Tolerance,
) -> Option<[(usize, Shape); 2]> {
    let (mut flat, mut round) = (None, None);
    for n in shell.beside(patch) {
        match shell.shape(n) {
            s @ Shape::Plane { normal, .. } if normal.cross(axis).len() <= slack(tol) => {
                flat = Some((n, s));
            }
            s @ Shape::Cylinder {
                origin: o, axis: d, ..
            } if d.cross(axis).len() <= slack(tol)
                && (o - origin).cross(axis).len() <= tol.length =>
            {
                round = Some((n, s));
            }
            s @ Shape::Cone {
                apex: o, axis: d, ..
            } if round.is_none()
                && d.cross(axis).len() <= slack(tol)
                && (o - origin).cross(axis).len() <= tol.length =>
            {
                round = Some((n, s));
            }
            _ => {}
        }
    }
    Some([flat?, round?])
}

/// Part of a torus between a flat face and a cylinder or cone about its axis.
fn ring_round(shell: &Shell, patch: &[usize], tol: &Tolerance) -> Option<Piece> {
    let f = *patch.first()?;
    let Shape::Torus {
        centre,
        axis,
        major,
        minor,
        outward,
    } = shell.shape(f)
    else {
        return None;
    };
    let [(_, flat), (_, round)] = flat_and_round(shell, patch, centre, axis, tol)?;
    let Shape::Plane { point, .. } = flat else {
        return None;
    };
    // The middle of its tube is as far from both.
    let tube = centre + axis.any_perp() * major;
    let touches = [flat, round]
        .iter()
        .all(|s| s.off(tube).is_some_and(|o| (o - minor).abs() <= tol.length));
    let radius = round.radius_at(axis, point.dot(axis), tol)?;
    if !touches {
        return None;
    }
    let edge = on_circle(&shell.rim(patch), centre, axis, radius, point)?;
    Some(Piece {
        size: BlendSize::Radius(minor),
        convex: outward,
        edge: Some(edge),
        way: None,
        sample: [f; 3],
        faces: patch.to_vec(),
    })
}

/// A flat strip between two flat faces square to each other, no wider on either than what is left
/// of it.
fn flat_bevel(shell: &Shell, f: usize, tol: &Tolerance) -> Option<Piece> {
    let Shape::Plane { normal, .. } = shell.shape(f) else {
        return None;
    };
    let mut beside: Vec<(Flat, Vec3)> = Vec::new();
    for step in shell.steps(f) {
        let (Some(a), Some(b), Some(n)) = (step.points.first(), step.points.last(), step.beside)
        else {
            continue;
        };
        if let Shape::Plane {
            point,
            normal: other,
        } = shell.shape(n)
            && other.dot(normal) > slack(tol)
            && shell.rises(f, step, tol) == Some(false)
            && let Some(way) = (*b - *a).normalized()
        {
            beside.push(((n, other, point), way));
        }
    }
    let pairs = beside
        .iter()
        .enumerate()
        .flat_map(|(i, a)| beside.iter().skip(i + 1).map(move |b| (a, b)));
    let mut found: Option<Piece> = None;
    for ((a, u), (b, v)) in pairs {
        let square = a.1.dot(b.1).abs() <= slack(tol);
        if !square || u.cross(*v).len() > slack(tol) {
            continue;
        }
        let Some((edge, way)) = sharp(*a, *b, &shell.rim(&[f])) else {
            continue;
        };
        let (Some(on_a), Some(on_b)) = (
            shell.setback(f, a.0, b.0, tol),
            shell.setback(f, b.0, a.0, tol),
        ) else {
            continue;
        };
        // What is left of each beside the strip, across the edge.
        let left = |on: &Flat, set: f64| {
            let across = way.cross(on.1);
            let far = shell
                .rim(&[on.0])
                .into_iter()
                .map(|p| (p - edge).dot(across).abs());
            far.fold(0.0, f64::max) - set
        };
        let small = left(a, on_a) >= on_a - tol.length && left(b, on_b) >= on_b - tol.length;
        if !small {
            continue;
        }
        // The one that faces up most goes first, as Chamfer takes them.
        let (first, second, set) = if b.1.z > a.1.z + 1e-9 {
            (b, a, [on_b, on_a])
        } else {
            (a, b, [on_a, on_b])
        };
        let piece = Piece {
            size: BlendSize::Setbacks(set),
            convex: true,
            edge: Some(edge),
            way: Some(way),
            sample: [f, first.0, second.0],
            faces: vec![f],
        };
        let least = |p: &Piece| match p.size {
            BlendSize::Setbacks([a, b]) => a + b,
            BlendSize::Radius(r) => r,
        };
        if found.as_ref().is_none_or(|p| least(&piece) < least(p)) {
            found = Some(piece);
        }
    }
    found
}

/// A cone between a flat face and a cylinder about its axis: a bevel round a shaft's end, or round
/// a corner. The whole ring at a hole's mouth is the hole's.
fn cone_bevel(shell: &Shell, patch: &[usize], tol: &Tolerance) -> Option<Piece> {
    let f = *patch.first()?;
    let Shape::Cone {
        apex,
        axis,
        outward,
        ..
    } = shell.shape(f)
    else {
        return None;
    };
    if !outward && goes_round(shell, patch, apex, axis) {
        return None;
    }
    let [(flat, on), (round, about)] = flat_and_round(shell, patch, apex, axis, tol)?;
    let (Shape::Plane { point, normal }, Shape::Cylinder { radius, .. }) = (on, about) else {
        return None;
    };
    // It takes the corner between the two off: the flat face ends short of the round one.
    let rim = shell.rim(patch);
    let level = |p: &Vec3| ((*p - point).dot(normal)).abs() <= tol.length;
    let ends = reach(
        rim.iter()
            .filter(|p| level(p))
            .map(|p| (*p - apex).cross(axis).len()),
    )?;
    let shorter = if outward {
        ends[1] < radius
    } else {
        ends[0] > radius
    };
    if !shorter {
        return None;
    }
    let sets = [
        shell.setback(f, flat, round, tol)?,
        shell.setback(f, round, flat, tol)?,
    ];
    let up = shell
        .shape(round)
        .normal_at(*rim.first()?)
        .is_some_and(|n| n.z > normal.z + 1e-9);
    let edge = on_circle(&rim, apex, axis, radius, point)?;
    let (sample, sets) = if up {
        ([f, round, flat], [sets[1], sets[0]])
    } else {
        ([f, flat, round], sets)
    };
    Some(Piece {
        size: BlendSize::Setbacks(sets),
        convex: true,
        edge: Some(edge),
        way: None,
        sample,
        faces: patch.to_vec(),
    })
}

/// Whether the patch goes all the way round its axis, but for where another hole crosses it.
fn goes_round(shell: &Shell, patch: &[usize], origin: Vec3, axis: Vec3) -> bool {
    widest_gap(&shell.rim(patch), origin, axis).1 <= PI / 4.0
}

/// The wider part at a hole's mouth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seat {
    /// A counterbore.
    Bore {
        /// Its diameter.
        diameter: f64,
        /// Its depth.
        depth: f64,
        /// A face of its wall, and its floor.
        faces: [usize; 2],
    },
    /// A countersink.
    Sink {
        /// Its diameter at the mouth.
        diameter: f64,
        /// The angle between its sides, radians.
        angle: f64,
        /// Its face.
        face: usize,
    },
}

/// A hole, simple or stepped.
#[derive(Clone, Debug, PartialEq)]
pub struct Hole {
    /// From the middle of its mouth into the part.
    pub axis: Axis,
    /// The bore's diameter.
    pub diameter: f64,
    /// From the mouth to the end of the full diameter.
    pub depth: f64,
    /// Whether it comes out at the other end.
    pub through: bool,
    /// Whether past its end the part goes on, as behind a gap.
    pub beyond: bool,
    /// The angle between the sides of its pointed end, radians.
    pub tip: Option<f64>,
    /// What it is widened to at the mouth.
    pub seat: Option<Seat>,
    /// What it is widened to at the other end.
    pub far: Option<Seat>,
    /// A face of its bore.
    pub bore: usize,
    /// The flat face it starts on.
    pub mouth: Option<usize>,
    /// Its flat bottom.
    pub floor: Option<usize>,
    /// Its faces, by index.
    pub faces: Vec<usize>,
}

impl Hole {
    /// How wide it is where it starts.
    #[must_use]
    pub fn opening(&self) -> f64 {
        match self.seat {
            Some(Seat::Bore { diameter, .. } | Seat::Sink { diameter, .. }) => diameter,
            None => self.diameter,
        }
    }
}

/// A stretch of a hole along its axis: from where to where, and how wide at each.
#[derive(Clone, Debug)]
struct Stretch {
    at: [f64; 2],
    radius: [f64; 2],
    faces: Vec<usize>,
}

/// The holes: whole inner cylinders with what is on their axis, the narrowest first.
#[must_use]
pub fn holes(shell: &Shell, tol: &Tolerance) -> Vec<Hole> {
    let mut out: Vec<Hole> = Vec::new();
    for f in 0..shell.faces.len() {
        let Shape::Cylinder {
            origin,
            axis,
            outward: false,
            ..
        } = shell.shape(f)
        else {
            continue;
        };
        if out.iter().any(|h| h.faces.contains(&f)) {
            continue;
        }
        if let Some(axis) = Axis::new(origin, axis)
            && let Some(hole) = hole(shell, f, &axis, tol)
        {
            out.push(hole);
        }
    }
    // Through two walls and a gap: one hole.
    let mut one: Vec<Hole> = Vec::new();
    for h in out {
        let joined = one
            .iter()
            .enumerate()
            .find_map(|(k, g)| Some((k, over_a_gap(g, &h, tol)?)));
        match joined.and_then(|(k, whole)| Some((one.get_mut(k)?, whole))) {
            Some((g, whole)) => *g = whole,
            None => one.push(h),
        }
    }
    one.retain(|h| {
        let wide = h.through || h.seat.is_some() || h.tip.is_some();
        wide || h.depth >= 0.5 * h.diameter
    });
    for h in &mut one {
        h.beyond = h.through && past(shell, h, tol);
    }
    one.sort_by(|a, b| {
        a.diameter
            .total_cmp(&b.diameter)
            .then(a.faces.cmp(&b.faces))
    });
    one
}

/// The one hole that two through walls on one axis are: started at the mouth that all of both is
/// ahead of, the seat's if one has one. `None` where there is no such mouth.
fn over_a_gap(g: &Hole, h: &Hole, tol: &Tolerance) -> Option<Hole> {
    let d = g.axis.direction;
    let alike = g.through
        && h.through
        && g.far.is_none()
        && h.far.is_none()
        && (g.diameter - h.diameter).abs() <= tol.length
        && d.cross(h.axis.direction).len() <= tol.angle
        && (g.axis.origin - h.axis.origin).cross(d).len() <= tol.length;
    let from = |first: &Hole, next: &Hole| {
        let along = |p: Vec3| (p - first.axis.origin).dot(first.axis.direction);
        let end = next.axis.origin + next.axis.direction * next.depth;
        let [near, far] = reach([along(next.axis.origin), along(end)].into_iter())?;
        (next.seat.is_none() && near >= -tol.length).then(|| {
            let mut faces = [first.faces.as_slice(), &next.faces].concat();
            faces.sort_unstable();
            Hole {
                depth: first.depth.max(far),
                beyond: false,
                faces,
                ..first.clone()
            }
        })
    };
    alike.then(|| from(g, h).or_else(|| from(h, g))).flatten()
}

/// Whether a flat face lies across the axis past the hole's end.
fn past(shell: &Shell, h: &Hole, tol: &Tolerance) -> bool {
    let end = h.axis.origin + h.axis.direction * h.depth;
    crossed(shell, &[end], h.axis.direction, &h.faces, tol)
}

/// Whether going on from one of `points` along `d` meets a flat face that is none of `own`.
fn crossed(shell: &Shell, points: &[Vec3], d: Vec3, own: &[usize], tol: &Tolerance) -> bool {
    (0..shell.faces.len())
        .filter(|f| !own.contains(f))
        .any(|f| {
            let Shape::Plane { point, normal } = shell.shape(f) else {
                return false;
            };
            let toward = normal.dot(d);
            toward.abs() > slack(tol)
                && points.iter().any(|p| {
                    let t = (point - *p).dot(normal) / toward;
                    t > 10.0 * tol.length && shell.holds(f, *p + d * t, 0.0)
                })
        })
}

/// The hole that face `f` is the bore of.
fn hole(shell: &Shell, f: usize, about: &Axis, tol: &Tolerance) -> Option<Hole> {
    let (origin, d) = (about.origin, about.direction);
    let coaxial = |g: usize| match shell.shape(g) {
        Shape::Cylinder {
            origin: o,
            axis,
            outward: false,
            ..
        }
        | Shape::Cone {
            apex: o,
            axis,
            outward: false,
            ..
        } => axis.cross(d).len() <= slack(tol) && (o - origin).cross(d).len() <= tol.length,
        _ => false,
    };
    // Faces that go on from each other on the axis. A flat one belongs only with all its edges on
    // the hole: with another it is a face the hole starts on.
    let mut own = vec![f];
    let mut next = 0;
    while let Some(&g) = own.get(next) {
        next += 1;
        for n in shell.beside(&[g]) {
            let floor = || match shell.shape(n) {
                Shape::Plane { normal, .. } => {
                    normal.cross(d).len() <= slack(tol)
                        && shell.steps(n).all(|s| s.beside.is_some_and(coaxial))
                }
                _ => false,
            };
            if !own.contains(&n) && (coaxial(n) || floor()) {
                own.push(n);
            }
        }
    }
    own.sort_unstable();
    let (mut stretches, mut floors): (Vec<Stretch>, Vec<(f64, usize)>) = (Vec::new(), Vec::new());
    let mut left = own.clone();
    while let Some(&g) = left.first() {
        let patch = shell.patch(g, tol);
        left.retain(|x| !patch.contains(x));
        if let Shape::Plane { point, .. } = shell.shape(g) {
            floors.push(((point - origin).dot(d), g));
            continue;
        }
        if !goes_round(shell, &patch, origin, d) {
            return None;
        }
        let rim = shell.rim(&patch);
        let [mut lo, mut hi] = reach(rim.iter().map(|p| (*p - origin).dot(d)))?;
        let radius = match shell.shape(g) {
            Shape::Cylinder { radius, .. } => [radius; 2],
            Shape::Cone {
                apex,
                axis,
                half_angle,
                ..
            } => {
                let tip = (apex - origin).dot(d);
                // Closed at the apex: it has one edge only.
                if hi - lo <= tol.length {
                    (lo, hi) = (lo.min(tip), hi.max(tip));
                }
                let wide = |at: f64| {
                    ((at - tip) * axis.dot(d).signum()).max(0.0) * half_angle.det_sin()
                        / half_angle.det_cos()
                };
                [wide(lo), wide(hi)]
            }
            _ => return None,
        };
        stretches.push(Stretch {
            at: [lo, hi],
            radius,
            faces: patch,
        });
    }
    stretches.sort_by(|a, b| a.at[0].total_cmp(&b.at[0]));
    // Which end it starts at: the open one, or of two the wider, or the one that faces up.
    let closed = |at: f64, r: f64| {
        r <= tol.length
            || floors.iter().any(|(z, g)| {
                (z - at).abs() <= tol.length && shell.loops.get(*g).is_some_and(|l| l.len() == 1)
            })
    };
    let (first, last) = (stretches.first()?, stretches.last()?);
    let shut = [
        closed(first.at[0], first.radius[0]),
        closed(last.at[1], last.radius[1]),
    ];
    let up = [d.z, d.y, d.x]
        .into_iter()
        .find(|c| c.abs() > slack(tol))
        .unwrap_or(1.0);
    let from_last = match shut {
        [true, true] => return None,
        [true, false] => true,
        [false, true] => false,
        [false, false] => {
            let wider = last.radius[1] - first.radius[0];
            if wider.abs() > tol.length {
                wider > 0.0
            } else {
                up > 0.0
            }
        }
    };
    let into = if from_last { d * -1.0 } else { d };
    let start = if from_last { last.at[1] } else { first.at[0] };
    let run: Vec<Stretch> = if from_last {
        let turned = |s: &Stretch| Stretch {
            at: [start - s.at[1], start - s.at[0]],
            radius: [s.radius[1], s.radius[0]],
            faces: s.faces.clone(),
        };
        stretches.iter().rev().map(turned).collect()
    } else {
        let moved = |s: &Stretch| Stretch {
            at: s.at.map(|a| a - start),
            ..s.clone()
        };
        stretches.iter().map(moved).collect()
    };
    let floor_at = |at: f64| {
        let along = if from_last { start - at } else { start + at };
        floors
            .iter()
            .find(|(z, _)| (z - along).abs() <= tol.length)
            .map(|(_, g)| *g)
    };
    let parts = read(&run, &floor_at, tol)?;
    let bottom = run.last().map_or(0.0, |s| s.at[1]);
    let through = !(shut[0] || shut[1]);
    let mouth = {
        let patch = &run.first()?.faces;
        let at = origin + d * start;
        shell.beside(patch).into_iter().find(|&n| {
            matches!(shell.shape(n), Shape::Plane { point, normal }
                if normal.cross(d).len() <= slack(tol) && (point - at).dot(d).abs() <= tol.length)
        })
    };
    let floor = floor_at(bottom).filter(|_| !through);
    // A stretch that is not a bore, seat or tip leaves its floor behind.
    let known: usize = [parts.seat, parts.far]
        .iter()
        .flatten()
        .filter(|s| matches!(s, Seat::Bore { .. }))
        .count()
        + usize::from(floor.is_some());
    if floors.len() != known {
        return None;
    }
    Some(Hole {
        axis: Axis::new(origin + d * start, into)?,
        diameter: 2.0 * parts.radius,
        depth: if through { bottom } else { parts.depth },
        through,
        beyond: false,
        tip: parts.tip,
        seat: parts.seat,
        far: parts.far,
        bore: parts.bore,
        mouth,
        floor,
        faces: own,
    })
}

/// What a hole's stretches are.
struct Parts {
    radius: f64,
    depth: f64,
    bore: usize,
    tip: Option<f64>,
    seat: Option<Seat>,
    far: Option<Seat>,
}

/// The stretches from the mouth on: a counterbore or countersink, the bore, and a point or another
/// seat. `None` for any other run.
fn read(run: &[Stretch], floor: &dyn Fn(f64) -> Option<usize>, tol: &Tolerance) -> Option<Parts> {
    let near = |a: f64, b: f64| (a - b).abs() <= tol.length;
    let straight = |s: &Stretch| near(s.radius[0], s.radius[1]);
    let angle = |s: &Stretch| {
        2.0 * ((s.radius[1] - s.radius[0]).abs() / (s.at[1] - s.at[0]).max(1e-12)).det_atan()
    };
    let seat = |s: &Stretch, bore: f64, wide: usize, level: f64| {
        let face = *s.faces.first()?;
        let other = s.radius.get(1 - wide).copied()?;
        let diameter = 2.0 * s.radius.get(wide).copied()?;
        if straight(s) {
            let floor = floor(level)?;
            Some(Seat::Bore {
                diameter,
                depth: s.at[1] - s.at[0],
                faces: [face, floor],
            })
        } else {
            (near(other, bore) && diameter > 2.0 * bore).then(|| Seat::Sink {
                diameter,
                angle: angle(s),
                face,
            })
        }
    };
    let bore = run
        .iter()
        .enumerate()
        .filter(|(_, s)| straight(s))
        .min_by(|(_, a), (_, b)| a.radius[0].total_cmp(&b.radius[0]))
        .map(|(i, _)| i)?;
    let main = run.get(bore)?;
    let radius = main.radius[0];
    let before = match run.get(..bore)? {
        [] => None,
        [s] => Some(seat(s, radius, 0, s.at[1])?),
        _ => return None,
    };
    let (tip, far) = match run.get(bore + 1..)? {
        [] => (None, None),
        [s] if near(s.radius[0], radius) && s.radius[1] <= tol.length => (Some(angle(s)), None),
        [s] => (None, Some(seat(s, radius, 1, s.at[0])?)),
        _ => return None,
    };
    Some(Parts {
        radius,
        depth: main.at[1],
        bore: *main.faces.first()?,
        tip,
        seat: before,
        far,
    })
}

/// A pocket, step or opening: an outline cut straight in from one side.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    /// The way out of the part, square to its outline.
    pub normal: Vec3,
    /// The same faces cut from another side, for a step or a notch.
    pub or: Vec<Cut>,
    /// Its flat bottom; `None` for an opening, which comes out at the other end.
    pub floor: Option<usize>,
    /// The face it starts on, and for an opening the one it ends on.
    pub mouth: Option<usize>,
    /// The face an opening ends on.
    pub far: Option<usize>,
    /// Its bottom or other end, and where it starts, along the normal.
    pub at: [f64; 2],
    /// Its outline's edges, then those of what it leaves standing.
    pub rims: Vec<Vec<Step>>,
    /// The faces beside the sides it has no wall on.
    pub open: Vec<usize>,
    /// Whether something deeper starts at its bottom.
    pub nested: bool,
    /// Whether past its end the part goes on.
    pub beyond: bool,
    /// Its faces, by index.
    pub faces: Vec<usize>,
}

/// Each of `faces` by its new number; `None` where one has none.
fn all(faces: &[usize], new: &dyn Fn(usize) -> Option<usize>) -> Option<Vec<usize>> {
    faces.iter().map(|&f| new(f)).collect()
}

/// Those of `faces` there are by their new numbers; `None` where one has none.
fn ends<const N: usize>(
    faces: [Option<usize>; N],
    new: &dyn Fn(usize) -> Option<usize>,
) -> Option<[Option<usize>; N]> {
    let made = faces.map(|f| f.and_then(new));
    let same = made.iter().flatten().count() == faces.iter().flatten().count();
    same.then_some(made)
}

impl Blend {
    /// It with its faces numbered by `new`.
    #[must_use]
    pub fn renumbered(self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Blend> {
        let [bevel, on, other] = self.sample;
        Some(Blend {
            sample: [new(bevel)?, new(on)?, new(other)?],
            faces: all(&self.faces, new)?,
            ..self
        })
    }
}

impl Hole {
    /// It with its faces numbered by `new`.
    #[must_use]
    pub fn renumbered(self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Hole> {
        let seat = |s: Option<Seat>| {
            s.map_or(Some(None), |s| {
                Some(Some(match s {
                    Seat::Bore {
                        diameter,
                        depth,
                        faces: [wall, floor],
                    } => Seat::Bore {
                        diameter,
                        depth,
                        faces: [new(wall)?, new(floor)?],
                    },
                    Seat::Sink {
                        diameter,
                        angle,
                        face,
                    } => Seat::Sink {
                        diameter,
                        angle,
                        face: new(face)?,
                    },
                }))
            })
        };
        let [mouth, floor] = ends([self.mouth, self.floor], new)?;
        Some(Hole {
            seat: seat(self.seat)?,
            far: seat(self.far)?,
            bore: new(self.bore)?,
            mouth,
            floor,
            faces: all(&self.faces, new)?,
            ..self
        })
    }

    /// Whether `o` is the same hole at another place on the same face.
    #[must_use]
    pub fn alike(&self, o: &Hole, tol: &Tolerance) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= tol.length;
        let turn = |a: f64, b: f64| (a - b).abs() <= 100.0 * tol.angle;
        let seat = |a: &Option<Seat>, b: &Option<Seat>| match (a, b) {
            (None, None) => true,
            (
                Some(Seat::Bore {
                    diameter, depth, ..
                }),
                Some(Seat::Bore {
                    diameter: d,
                    depth: z,
                    ..
                }),
            ) => near(*diameter, *d) && near(*depth, *z),
            (
                Some(Seat::Sink {
                    diameter, angle, ..
                }),
                Some(Seat::Sink {
                    diameter: d,
                    angle: a,
                    ..
                }),
            ) => near(*diameter, *d) && turn(*angle, *a),
            _ => false,
        };
        let tip = match (self.tip, o.tip) {
            (None, None) => true,
            (Some(a), Some(b)) => turn(a, b),
            _ => false,
        };
        self.mouth.is_some()
            && self.mouth == o.mouth
            && near(self.diameter, o.diameter)
            && near(self.depth, o.depth)
            && self.through == o.through
            && self.beyond == o.beyond
            && tip
            && seat(&self.seat, &o.seat)
            && seat(&self.far, &o.far)
    }
}

impl Cut {
    /// It with its faces numbered by `new`.
    #[must_use]
    pub fn renumbered(self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Cut> {
        let step = |s: Step| {
            Some(Step {
                beside: Some(new(s.beside?)?),
                points: s.points,
            })
        };
        let rim = |l: Vec<Step>| l.into_iter().map(step).collect::<Option<Vec<_>>>();
        let [floor, mouth, far] = ends([self.floor, self.mouth, self.far], new)?;
        Some(Cut {
            or: (self.or.into_iter())
                .filter_map(|c| c.renumbered(new))
                .collect(),
            floor,
            mouth,
            far,
            rims: self.rims.into_iter().map(rim).collect::<Option<_>>()?,
            open: all(&self.open, new)?,
            faces: all(&self.faces, new)?,
            ..self
        })
    }

    /// Its outline in the plane `frame`, square to its normal.
    #[must_use]
    pub fn profile(&self, shell: &Shell, frame: &Plane, tol: &Tolerance) -> Option<Profile> {
        let end = |f: Option<usize>| f.or(self.floor).unwrap_or_default();
        let ends = [end(self.mouth), end(self.floor.or(self.far))];
        outline(shell, &self.rims, self.at, ends, frame, tol)
    }

    /// Whether it has a wall on some side of the outline: without, it is the room round what
    /// stands on its floor.
    #[must_use]
    pub fn walled(&self) -> bool {
        let outer = self.rims.first().into_iter().flatten();
        outer
            .filter_map(|s| s.beside)
            .any(|f| !self.open.contains(&f))
    }
}

/// `rims` as an outline in the plane `frame`, between the two levels `at`.
fn outline(
    shell: &Shell,
    rims: &[Vec<Step>],
    at: [f64; 2],
    ends: [usize; 2],
    frame: &Plane,
    tol: &Tolerance,
) -> Option<Profile> {
    let flat = |p: Vec3| {
        let v = p - frame.origin;
        Vec2::new(v.dot(frame.x), v.dot(frame.y))
    };
    let read = |l: &Vec<Step>| sides(&shell.faces, l, &flat, tol);
    let loops: Option<Vec<_>> = rims.iter().map(read).collect();
    Some(Profile {
        frame: *frame,
        reach: [0.0, at[1] - at[0]],
        loops: in_order(loops?)?,
        ends,
        unresolved: Vec::new(),
    })
}

/// What stands on a flat face, with a wall straight up all round and a flat top.
#[derive(Clone, Debug, PartialEq)]
pub struct Boss {
    /// The way out of the part, square to its outline.
    pub normal: Vec3,
    /// The face it stands on.
    pub foot: usize,
    /// Its top.
    pub top: usize,
    /// Its foot and its top, along the normal.
    pub at: [f64; 2],
    /// Its outline's edges, on its foot.
    pub rim: Vec<Step>,
    /// Its faces, by index.
    pub faces: Vec<usize>,
}

impl Boss {
    /// It with its faces numbered by `new`.
    #[must_use]
    pub fn renumbered(self, new: &dyn Fn(usize) -> Option<usize>) -> Option<Boss> {
        let step = |s: Step| {
            Some(Step {
                beside: Some(new(s.beside?)?),
                points: s.points,
            })
        };
        Some(Boss {
            foot: new(self.foot)?,
            top: new(self.top)?,
            rim: self.rim.into_iter().map(step).collect::<Option<_>>()?,
            faces: all(&self.faces, new)?,
            ..self
        })
    }

    /// Its outline in the plane `frame`, square to its normal.
    #[must_use]
    pub fn profile(&self, shell: &Shell, frame: &Plane, tol: &Tolerance) -> Option<Profile> {
        let rims = std::slice::from_ref(&self.rim);
        outline(shell, rims, self.at, [self.foot, self.top], frame, tol)
    }
}

/// What stands on the part's flat faces, the highest first. One with anything on its top or cut
/// into it is not named until that is off.
#[must_use]
pub fn bosses(shell: &Shell, tol: &Tolerance) -> Vec<Boss> {
    let one = |f: usize, normal: Vec3, level: f64, l: &Vec<Step>| -> Option<Boss> {
        let mut faces = Vec::new();
        for s in l {
            let n = s.beside?;
            if !shell.rises(f, s, tol)? || !along(shell.faces.get(n)?, normal, tol) {
                return None;
            }
            faces.extend(shell.patch(n, tol));
        }
        faces.sort_unstable();
        faces.dedup();
        let beside = shell.beside(&faces);
        let top = match beside.as_slice() {
            [a, b] if *a == f => *b,
            [a, b] if *b == f => *a,
            _ => return None,
        };
        let Shape::Plane {
            point: q,
            normal: m,
        } = shell.shape(top)
        else {
            return None;
        };
        let at = [level, q.dot(normal)];
        let flat = m.cross(normal).len() <= slack(tol) && m.dot(normal) > 0.0;
        if !flat || at[1] <= at[0] + tol.length || shell.loops.get(top)?.len() != 1 {
            return None;
        }
        faces.push(top);
        faces.sort_unstable();
        Some(Boss {
            normal,
            foot: f,
            top,
            at,
            rim: l.clone(),
            faces,
        })
    };
    let mut out: Vec<Boss> = Vec::new();
    for f in 0..shell.faces.len() {
        let Shape::Plane { point, normal } = shell.shape(f) else {
            continue;
        };
        let round = outer(shell, f);
        let loops = shell.loops.get(f).into_iter().flatten().enumerate();
        let inner = loops.filter(|(i, _)| Some(*i) != round).map(|(_, l)| l);
        out.extend(inner.filter_map(|l| one(f, normal, point.dot(normal), l)));
    }
    let high = |b: &Boss| b.at[1] - b.at[0];
    out.sort_by(|a, b| high(b).total_cmp(&high(a)).then(a.faces.cmp(&b.faces)));
    out
}

/// The pockets, steps and openings: those with a wall all round first, the innermost and deepest
/// before the others.
#[must_use]
pub fn cuts(shell: &Shell, tol: &Tolerance) -> Vec<Cut> {
    let mut out: Vec<Cut> = Vec::new();
    for f in 0..shell.faces.len() {
        let found = openings(shell, f, tol)
            .into_iter()
            .chain(pocket(shell, f, tol));
        for cut in found {
            let Some(known) = out.iter_mut().find(|c| c.faces == cut.faces) else {
                out.push(cut);
                continue;
            };
            // The same faces, seen from another side: the wider floor says which is meant first.
            let area = |c: &Cut| {
                let floor = c.floor.and_then(|f| shell.faces.get(f));
                let rank = c.normal.z + 1e-3 * c.normal.y + 1e-6 * c.normal.x;
                (floor.map_or(0.0, |f| f.area), rank)
            };
            let (new, old) = (area(&cut), area(known));
            if new.0 > old.0 + 1e-6 || ((new.0 - old.0).abs() <= 1e-6 && new.1 > old.1) {
                let mut or = std::mem::take(&mut known.or);
                or.push(known.clone());
                *known = Cut { or, ..cut };
            } else {
                known.or.push(cut);
            }
        }
    }
    let deep = |c: &Cut| c.at[1] - c.at[0];
    out.sort_by(|a, b| {
        (a.nested, a.open.len())
            .cmp(&(b.nested, b.open.len()))
            .then(deep(b).total_cmp(&deep(a)))
            .then(a.faces.cmp(&b.faces))
    });
    out
}

/// Which of a face's loops goes round the others.
fn outer(shell: &Shell, f: usize) -> Option<usize> {
    let size = |l: &Vec<Step>| {
        let points = || l.iter().flat_map(|s| s.points.iter());
        let of = |c: fn(&Vec3) -> f64| reach(points().map(c)).map_or(0.0, |[a, b]| b - a);
        of(|p| p.x) + of(|p| p.y) + of(|p| p.z)
    };
    let loops = shell.loops.get(f)?;
    let widest = loops.iter().enumerate();
    widest
        .max_by(|(_, a), (_, b)| size(a).total_cmp(&size(b)))
        .map(|(i, _)| i)
}

/// The cut that face `f` is the floor of.
fn pocket(shell: &Shell, f: usize, tol: &Tolerance) -> Option<Cut> {
    let Shape::Plane { point, normal } = shell.shape(f) else {
        return None;
    };
    let level = point.dot(normal);
    let round = outer(shell, f)?;
    let (mut walls, mut rims, mut open) = (Vec::new(), Vec::new(), Vec::new());
    let mut nested = false;
    for (i, l) in shell.loops.get(f)?.iter().enumerate() {
        let rises: Option<Vec<bool>> = l.iter().map(|s| shell.rises(f, s, tol)).collect();
        let rises = rises?;
        if i != round && rises.iter().all(|r| !r) {
            nested = true;
            continue;
        }
        if i != round && !rises.iter().all(|r| *r) {
            return None;
        }
        for (s, up) in l.iter().zip(&rises) {
            let n = s.beside?;
            // Every side of the outline is a line or an arc: what is beside it runs straight in.
            if !along(shell.faces.get(n)?, normal, tol) {
                return None;
            }
            if *up {
                walls.push(n);
            } else {
                open.push(n);
            }
        }
        if i == round {
            rims.insert(0, l.clone());
        } else {
            rims.push(l.clone());
        }
    }
    walls.sort_unstable();
    walls.dedup();
    let whole: Vec<usize> = walls.iter().flat_map(|&w| shell.patch(w, tol)).collect();
    walls.extend(whole);
    walls.sort_unstable();
    walls.dedup();
    let [low, entry] = shell.reach(&walls, normal)?;
    if low < level - tol.length || entry <= level + tol.length {
        return None;
    }
    // Nothing at its mouth may look back at the floor: that is the far wall of a wider pocket.
    let mut faces = walls;
    faces.push(f);
    faces.sort_unstable();
    let mut mouth = None;
    for n in shell.beside(&faces) {
        let Shape::Plane {
            normal: m,
            point: q,
        } = shell.shape(n)
        else {
            continue;
        };
        if m.dot(normal) < -slack(tol) && q.dot(normal) > level + tol.length {
            return None;
        }
        let square = m.cross(normal).len() <= slack(tol) && m.dot(normal) > 0.0;
        if square && (q.dot(normal) - entry).abs() <= tol.length {
            mouth = Some(n);
        }
    }
    Some(Cut {
        normal,
        or: Vec::new(),
        floor: Some(f),
        mouth,
        far: None,
        at: [level, entry],
        rims,
        open,
        nested,
        beyond: false,
        faces,
    })
}

/// The openings that start in face `f` and come out at another.
fn openings(shell: &Shell, f: usize, tol: &Tolerance) -> Vec<Cut> {
    let Shape::Plane { point, normal } = shell.shape(f) else {
        return Vec::new();
    };
    let Some(round) = outer(shell, f) else {
        return Vec::new();
    };
    let one = |(i, l): (usize, &Vec<Step>)| -> Option<Cut> {
        if i == round {
            return None;
        }
        let mut walls = Vec::new();
        for s in l {
            let n = s.beside?;
            if shell.rises(f, s, tol)? || !along(shell.faces.get(n)?, normal, tol) {
                return None;
            }
            walls.extend(shell.patch(n, tol));
        }
        walls.sort_unstable();
        walls.dedup();
        let beside = shell.beside(&walls);
        let far = match beside.as_slice() {
            [a, b] if *a == f => *b,
            [a, b] if *b == f => *a,
            _ => return None,
        };
        let Shape::Plane {
            point: q,
            normal: m,
        } = shell.shape(far)
        else {
            return None;
        };
        let opposite = m.cross(normal).len() <= slack(tol) && m.dot(normal) < 0.0;
        if !opposite {
            return None;
        }
        let corners: Vec<Vec3> = l.iter().filter_map(|s| s.points.first().copied()).collect();
        let down = normal * -1.0;
        let at = [q.dot(normal), point.dot(normal)];
        let ends: Vec<Vec3> = corners
            .iter()
            .map(|p| *p + down * (at[1] - at[0]))
            .collect();
        let mut own = walls.clone();
        own.push(far);
        Some(Cut {
            normal,
            or: Vec::new(),
            floor: None,
            mouth: Some(f),
            far: Some(far),
            at,
            rims: vec![l.clone()],
            open: Vec::new(),
            nested: false,
            beyond: crossed(shell, &ends, down, &own, tol),
            faces: walls,
        })
    };
    let loops = shell.loops.get(f).into_iter().flatten();
    loops.enumerate().filter_map(one).collect()
}

impl Profile {
    /// The lower left corner of the box about it.
    #[must_use]
    pub fn corner(&self) -> Vec2 {
        lowest(&self.loops).unwrap_or(Vec2::new(0.0, 0.0))
    }

    /// The left (0) or lower (1) side of that box.
    #[must_use]
    pub fn box_side(&self, axis: usize) -> [Vec2; 2] {
        let (from, [wide, high]) = (self.corner(), self.size());
        let along = if axis == 0 {
            Vec2::new(0.0, high)
        } else {
            Vec2::new(wide, 0.0)
        };
        [from, from + along]
    }

    /// It with its outline moved by `by` in its plane.
    #[must_use]
    pub fn shifted(mut self, by: Vec2) -> Profile {
        for s in self.loops.iter_mut().flatten() {
            (s.a, s.b) = (s.a + by, s.b + by);
            if let Curve::Arc { centre, .. } | Curve::Circle { centre, .. } = &mut s.curve {
                *centre += by;
            }
        }
        self
    }
}

/// The direction from an axis to a point, for a caller that places one on a round.
#[must_use]
pub fn away(axis: &Axis, p: Vec3) -> Option<Vec3> {
    radial(p - axis.origin, axis.direction)
}

#[cfg(test)]
#[path = "peel_tests.rs"]
mod tests;

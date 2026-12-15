//! The line touching two walls from one side, and the walls cut back to it: the channel a flare
//! makes between two rounds, or between a round and a corner.
//!
//! Not upstream: SolidCraft's own (#18500, T50). Generic geometry for any client: two walls,
//! each one line or one circular arc in a plane's coordinates, and the side `up` the channel
//! opens to. [`bridge`] finds the line touching both walls from that side (all of both walls on
//! or below it), where it touches each (the *toes*), and where the walls meet or come nearest
//! (the *root*), and returns each wall from its toe down to its root, ready for
//! [`crate::prism::fill::fill`]. A face lower than that line by `below` gives the walls cut
//! where they cross the lowered line, the toes there. It reads and changes no body.
//!
//! | Rust          | What it is                                                     |
//! |---------------|----------------------------------------------------------------|
//! | [`bridge`]    | The touching line and the walls from its toes to the root      |
//! | [`Bridge`]    | The walls, the toes, the line's normal and its depth to the root |
//!
//! # The geometry
//!
//! A line `n · p = h` (`n` a unit normal with `n · up > 0`) touches a wall from `up`'s side when
//! the wall reaches `h` along `n` and no further: a line wall by an end, an arc by its circle
//! where `n` points inside the arc's angles, else by an end. The line touching both walls is
//! found in closed form from each pair of what can touch: circle and circle
//! (`n · (c₁ - c₂) = r₂ - r₁`), point and circle (`n · (p - c) = r`), point and point (`n`
//! square to `q - p`). A candidate is kept when it touches both walls and neither reaches past
//! it; of those, the one whose `n` is nearest `up`.
//!
//! The root: for two arcs, the circles' nearest points along the line between their centres;
//! for a line and an arc, where the line crosses the arc (the crossing nearest the touching line),
//! else the line's point nearest the centre and the circle's point towards it.
//! Each must lie on its own wall. Walls nearer than `eps` meet there (a closed channel: both walls
//! end at one point); apart, each ends at its own nearest point (an open channel, its far side for
//! the fill to close).
//!
//! # Not covered
//!
//! Each wall is one line or one arc: a chain of several is the caller's to pick the piece of.
//! Two lines have no root of their own (refused as input: a channel between two lines is a
//! groove's). Circles that overlap are refused as input.

use crate::math::det;

use crate::error::{Bound, Failure, Fit, FitMeasure, Reason, Result, SolidError};
use crate::geom::certified::next_down;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec2, TWO_PI};
use crate::prism::profile::Seg2;

pub use crate::error::fill::FillFailure;

const OP: &str = "prism::bridge";

/// Two walls cut back to the line touching both from one side ([`bridge`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Bridge {
    /// The left wall from its toe down to the root.
    pub left: Vec<Seg2>,
    /// The right wall from its toe down to the root.
    pub right: Vec<Seg2>,
    /// The toes, left then right: where the line (lowered by `below`) meets each wall.
    pub toes: [Point2; 2],
    /// The touching line's unit normal, on `up`'s side.
    pub normal: Vec2,
    /// How far below the touching line the root lies (the deeper of the two walls' root ends).
    pub depth: f64,
}

/// What of a wall can touch a line: its circle, or a point (an end).
#[derive(Debug, Clone, Copy)]
enum Toucher {
    Circle(Point2, f64),
    Point(Point2),
}

/// `left` and `right` cut back to the line touching both from `up`'s side, the face `below` that
/// line (zero: on it). Each wall is one line or one arc. Two points within the kernel's zone
/// tolerance are one.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a wall that is not one line or one arc, both lines, circles
/// that overlap, an `up` of no length or not finite, a `below` that is negative or not finite;
/// [`FillFailure::NoTouchingLine`] where no line touches both walls from that side, or their
/// nearest points are not on the walls; [`FillFailure::FaceBelowRoot`] for a `below` that reaches
/// a wall's root, its fit the deepest that builds.
pub fn bridge(k: &Kernel, left: &Seg2, right: &Seg2, up: Vec2, below: f64) -> Result<Bridge> {
    let eps = k.tolerances.zone_tol_3d;
    if !(eps.is_finite() && eps > 0.0 && below.is_finite() && below >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "below must be finite and not negative",
        ));
    }
    if !(up.x.is_finite() && up.y.is_finite()) {
        return Err(SolidError::invalid_input(
            OP,
            "the up direction must be finite",
        ));
    }
    let up = up
        .unitize()
        .map_err(|_| SolidError::invalid_input(OP, "an up direction of no length"))?;
    for w in [left, right] {
        if !valid(w) {
            return Err(SolidError::invalid_input(
                OP,
                "each wall must be one finite line or arc",
            ));
        }
    }
    if matches!((left, right), (Seg2::Line { .. }, Seg2::Line { .. })) {
        return Err(SolidError::invalid_input(
            OP,
            "two lines have no root of their own",
        ));
    }
    if let (
        Seg2::Arc {
            center: c,
            radius: r,
            ..
        },
        Seg2::Arc {
            center: k,
            radius: q,
            ..
        },
    ) = (left, right)
    {
        if c.distance(*k) < r + q - eps {
            return Err(SolidError::invalid_input(OP, "the walls' circles overlap"));
        }
    }
    let no_line = || Failure::new(OP, Reason::Fill(FillFailure::NoTouchingLine)).into_error();
    let (n, h) = touching(left, right, up, eps).ok_or_else(no_line)?;
    let [root_l, root_r] = nearest(left, right, n, eps).ok_or_else(no_line)?;
    let depth = (h - n.dot(root_l)).max(h - n.dot(root_r));
    // the toes: where each wall touches the line, or crosses it lowered by `below`
    let level = h - below;
    let shallower = (h - n.dot(root_l)).min(h - n.dot(root_r));
    if below > 0.0 && shallower <= below + eps {
        // below `shallower` by `2 eps`, and by more than `eps` after rounding: one step under
        // `shallower`, less `eps`, one step down again lies below the exact difference, so the
        // check's own `fit + eps` rounds below `shallower` and a retry at the fit meets it
        let fit = (shallower - 2.0 * eps).min(next_down(next_down(shallower) - eps));
        let failure = Failure::new(OP, Reason::Fill(FillFailure::FaceBelowRoot { below }));
        let failure = if fit > 0.0 {
            failure.with_fit(Fit::closed(fit, FitMeasure::Distance, Bound::AtMost, None))
        } else {
            failure
        };
        return Err(failure.into_error());
    }
    // where each wall touches the line, or crosses the lowered line on the root's side
    let cut = |w: &Seg2, root: Point2| -> Result<(Point2, Vec<Seg2>)> {
        let toe = touch(w, n, level, eps)
            .into_iter()
            .min_by(|p, q| p.distance(root).total_cmp(&q.distance(root)))
            .ok_or_else(no_line)?;
        Ok((toe, piece(w, toe, root, eps).into_iter().collect()))
    };
    let (toe_l, left) = cut(left, root_l)?;
    let (toe_r, right) = cut(right, root_r)?;
    Ok(Bridge {
        left,
        right,
        toes: [toe_l, toe_r],
        normal: n,
        depth,
    })
}

/// A line or an arc with finite numbers, a line of some length, an arc of a positive radius
/// turning at most once.
fn valid(w: &Seg2) -> bool {
    let finite = |p: Point2| p.x.is_finite() && p.y.is_finite();
    match *w {
        Seg2::Line { a, b } => finite(a) && finite(b) && a.distance(b) > 0.0,
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            finite(center)
                && radius.is_finite()
                && radius > 0.0
                && start.is_finite()
                && sweep.is_finite()
                && sweep != 0.0
                && sweep.abs() <= TWO_PI + 1e-12
        }
        _ => false,
    }
}

/// The point of an arc at angle `t`.
fn at(center: Point2, radius: f64, t: f64) -> Point2 {
    let (s, c) = det::sin_cos(t);
    Point2::new(center.x + radius * c, center.y + radius * s)
}

/// How far along an arc (in `[0, |sweep|]`, from its start) the angle `t` lies, or `None` past
/// its ends by more than `slack` radians.
fn along(start: f64, sweep: f64, t: f64, slack: f64) -> Option<f64> {
    let mut u = (t - start) * sweep.signum();
    u = u.rem_euclid(TWO_PI);
    if u <= sweep.abs() + slack {
        return Some(u.min(sweep.abs()));
    }
    // just before the start
    (TWO_PI - u <= slack).then_some(0.0)
}

/// A wall's two ends.
fn ends(w: &Seg2) -> [Point2; 2] {
    match *w {
        Seg2::Line { a, b } => [a, b],
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => [at(center, radius, start), at(center, radius, start + sweep)],
        _ => [Point2::ZERO; 2],
    }
}

/// How far a wall reaches along `n`.
fn reach(w: &Seg2, n: Vec2) -> f64 {
    let [a, b] = ends(w);
    let by_ends = n.dot(a).max(n.dot(b));
    match *w {
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } if along(start, sweep, det::atan2(n.y, n.x), 0.0).is_some() => n.dot(center) + radius,
        _ => by_ends,
    }
}

/// What of a wall can touch a line: its circle (an arc), and its ends.
fn touchers(w: &Seg2) -> Vec<Toucher> {
    let [a, b] = ends(w);
    let mut t = vec![Toucher::Point(a), Toucher::Point(b)];
    if let Seg2::Arc { center, radius, .. } = *w {
        t.push(Toucher::Circle(center, radius));
    }
    t
}

/// The unit normals `n` with `n · d = k` (`|k| <= |d|`).
fn normals_with(d: Vec2, k: f64) -> Vec<Vec2> {
    let l = d.length();
    if l <= 0.0 || k.abs() > l {
        return Vec::new();
    }
    let base = det::atan2(d.y, d.x);
    let w = det::acos((k / l).clamp(-1.0, 1.0));
    [base + w, base - w]
        .into_iter()
        .map(|a| {
            let (s, c) = det::sin_cos(a);
            Vec2::new(c, s)
        })
        .collect()
}

/// The line touching both walls from `up`'s side: its unit normal and its level `h` (`n · p = h`).
fn touching(left: &Seg2, right: &Seg2, up: Vec2, eps: f64) -> Option<(Vec2, f64)> {
    let mut best: Option<(Vec2, f64)> = None;
    for a in touchers(left) {
        for b in touchers(right) {
            let candidates: Vec<(Vec2, f64)> = match (a, b) {
                (Toucher::Circle(c, r), Toucher::Circle(k, q)) => normals_with(c - k, q - r)
                    .into_iter()
                    .map(|n| (n, n.dot(c) + r))
                    .collect(),
                (Toucher::Point(p), Toucher::Circle(c, r))
                | (Toucher::Circle(c, r), Toucher::Point(p)) => normals_with(p - c, r)
                    .into_iter()
                    .map(|n| (n, n.dot(p)))
                    .collect(),
                (Toucher::Point(p), Toucher::Point(q)) => {
                    let d = q - p;
                    let l = d.length();
                    if l <= eps {
                        Vec::new()
                    } else {
                        let n = Vec2::new(-d.y / l, d.x / l);
                        vec![(n, n.dot(p)), (-n, -n.dot(p))]
                    }
                }
            };
            for (n, h) in candidates {
                let facing = n.dot(up);
                let faces_up = facing > 0.0;
                if !faces_up {
                    continue;
                }
                let (rl, rr) = (reach(left, n), reach(right, n));
                if (rl - h).abs() > eps || (rr - h).abs() > eps {
                    continue;
                }
                if best.is_none_or(|(m, _)| facing > m.dot(up)) {
                    best = Some((n, h));
                }
            }
        }
    }
    best
}

/// The point of the arc nearest `p` (its circle's, towards `p`), if it lies on the arc.
fn on_arc_towards(
    center: Point2,
    radius: f64,
    start: f64,
    sweep: f64,
    p: Point2,
    eps: f64,
) -> Option<Point2> {
    let d = p - center;
    if d.length() <= 0.0 {
        return None;
    }
    let t = det::atan2(d.y, d.x);
    along(start, sweep, t, eps / radius)?;
    Some(at(center, radius, t))
}

/// Where the walls meet or come nearest: the left wall's point, then the right's (one point
/// where they are within `eps`). A line crossing an arc meets it at the crossing nearest the
/// touching line (highest along `n`), the first point going down where the walls close.
fn nearest(left: &Seg2, right: &Seg2, n: Vec2, eps: f64) -> Option<[Point2; 2]> {
    let [a, b] = match (*left, *right) {
        (
            Seg2::Arc {
                center: c,
                radius: r,
                start: s,
                sweep: w,
            },
            Seg2::Arc {
                center: k,
                radius: q,
                start: t,
                sweep: v,
            },
        ) => [
            on_arc_towards(c, r, s, w, k, eps)?,
            on_arc_towards(k, q, t, v, c, eps)?,
        ],
        (
            Seg2::Line { a, b },
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            },
        ) => {
            if let Some(x) = highest_crossing(a, b, center, radius, start, sweep, n, eps) {
                return Some([x, x]);
            }
            let p = nearest_on_line(a, b, center);
            [p, on_arc_towards(center, radius, start, sweep, p, eps)?]
        }
        (
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            },
            Seg2::Line { a, b },
        ) => {
            if let Some(x) = highest_crossing(a, b, center, radius, start, sweep, n, eps) {
                return Some([x, x]);
            }
            let p = nearest_on_line(a, b, center);
            [on_arc_towards(center, radius, start, sweep, p, eps)?, p]
        }
        _ => return None,
    };
    Some(if a.distance(b) <= eps { [a, a] } else { [a, b] })
}

/// Where the line from `a` to `b` crosses the arc (on both, within `eps`), the crossing
/// highest along `n`; `None` where they do not cross (apart, or touching: the nearest points
/// give those).
#[allow(clippy::too_many_arguments)]
fn highest_crossing(
    a: Point2,
    b: Point2,
    center: Point2,
    radius: f64,
    start: f64,
    sweep: f64,
    n: Vec2,
    eps: f64,
) -> Option<Point2> {
    // |a + d t - c|² = r²: (d · d) t² + 2 (d · f) t + (f · f - r²) = 0, f = a - c
    let d = b - a;
    let f = a - center;
    let (qa, qb, qc) = (
        d.length_squared(),
        d.dot(f),
        f.length_squared() - radius * radius,
    );
    let disc = qb * qb - qa * qc;
    if !(qa > 0.0 && disc > 0.0) {
        return None;
    }
    let root = disc.sqrt();
    let slack = eps / qa.sqrt();
    [(-qb - root) / qa, (-qb + root) / qa]
        .into_iter()
        .filter(|t| *t >= -slack && *t <= 1.0 + slack)
        .map(|t| a + d * t.clamp(0.0, 1.0))
        .filter(|&x| on_arc_towards(center, radius, start, sweep, x, eps).is_some())
        .max_by(|x, y| n.dot(*x).total_cmp(&n.dot(*y)))
}

/// The point of the line from `a` to `b` nearest `p`.
fn nearest_on_line(a: Point2, b: Point2, p: Point2) -> Point2 {
    let d = b - a;
    let t = ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0);
    a + d * t
}

/// Where a wall meets the line `n · p = level`: an arc where its circle crosses it within the
/// arc (or touches it), a line where it crosses it (or an end on it).
fn touch(w: &Seg2, n: Vec2, level: f64, eps: f64) -> Vec<Point2> {
    match *w {
        Seg2::Line { a, b } => {
            let (fa, fb) = (n.dot(a) - level, n.dot(b) - level);
            if fa.abs() <= eps {
                return vec![a];
            }
            if fb.abs() <= eps {
                return vec![b];
            }
            if fa * fb < 0.0 {
                vec![a + (b - a) * (fa / (fa - fb))]
            } else {
                Vec::new()
            }
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            // n · (c + r u(t)) = level: cos(t - φ) = (level - n · c) / r
            let k = (level - n.dot(center)) / radius;
            if k > 1.0 + eps / radius {
                return Vec::new();
            }
            let phi = det::atan2(n.y, n.x);
            let w = det::acos(k.clamp(-1.0, 1.0));
            [phi + w, phi - w]
                .into_iter()
                .filter(|&t| along(start, sweep, t, eps / radius).is_some())
                .map(|t| at(center, radius, t))
                .collect()
        }
        _ => Vec::new(),
    }
}

/// The piece of a wall from `from` to `to` (both on it), `None` where they are one point.
fn piece(w: &Seg2, from: Point2, to: Point2, eps: f64) -> Option<Seg2> {
    if from.distance(to) <= eps {
        return None;
    }
    match *w {
        Seg2::Line { .. } => Some(Seg2::Line { a: from, b: to }),
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let (f, t) = (from - center, to - center);
            let (tf, tt) = (det::atan2(f.y, f.x), det::atan2(t.y, t.x));
            let slack = eps / radius;
            let (uf, ut) = (
                along(start, sweep, tf, slack)?,
                along(start, sweep, tt, slack)?,
            );
            let turn = if sweep.abs() >= TWO_PI - slack {
                // a whole circle: the shorter way round
                let d = (tt - tf).rem_euclid(TWO_PI);
                if d <= TWO_PI - d {
                    d
                } else {
                    d - TWO_PI
                }
            } else {
                (ut - uf) * sweep.signum()
            };
            Some(Seg2::Arc {
                center,
                radius,
                start: tf,
                sweep: turn,
            })
        }
        _ => None,
    }
}

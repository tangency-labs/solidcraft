//! Ellipses drawn with their axes whose major end is moved while it is held, as one placed by a
//! parameter is: the centre stays where it was drawn (#44794).

use std::collections::BTreeMap;

use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::{ConstraintKind, CurveKind, Sketch, SolveReport};

/// A point this near (mm) to its place is there.
const SAME_PLACE: f64 = 1e-6;

/// Solves `sk` with `solve`, which gives the same answer for the same sketch.
///
/// The centre of an ellipse bisects its axis lines, so a solve that moves everything as little as
/// it can shares the move of a held major end out over the centre and the other ends: the centre
/// drifts and the ellipse gets another size than it was given. So the solve starts with the other
/// ends in their new places about the centre first. That is kept if it solves with the centre
/// still there; otherwise (something else is tied to the ellipse) the sketch is solved as it is.
pub(crate) fn solve_keeping_centres(sk: &mut Sketch, solve: impl Fn(&mut Sketch) -> SolveReport) -> SolveReport {
    if let Some((mut start, centres)) = with_ends_about_centres(sk) {
        let report = solve(&mut start);
        let stays = |&(c, at): &(usize, Vec2)| start.point(c).is_some_and(|p| p.dist(at) <= SAME_PLACE);
        if report.keeps_orientation() && centres.iter().all(stays) {
            *sk = start;
            return report;
        }
    }
    solve(sk)
}

/// `sk` with the free axis ends of each ellipse about its free centre, as its held major end and
/// its radius now ask, and those centres. `None` when no held major end has moved.
fn with_ends_about_centres(sk: &Sketch) -> Option<(Sketch, Vec<(usize, Vec2)>)> {
    let mut ellipses = sk.curves.iter().enumerate().filter_map(|(e, x)| match x.kind {
        CurveKind::Ellipse { c, m, r } if x.link.is_none() => Some((e, c, m, r)),
        _ => None,
    });
    let first = ellipses.next()?;
    let locked = sk.locked_points();
    let free = |p: usize| locked.get(p) == Some(&false);
    let mut start = sk.clone();
    let mut centres = Vec::new();
    for (e, c, m, r) in std::iter::once(first).chain(ellipses) {
        if !free(c) || free(m) {
            continue;
        }
        let radius = sk.constraints.iter().filter(|x| !x.driven).find_map(|x| match x.kind {
            ConstraintKind::Radius { c, value } if c == e => Some(value),
            _ => None,
        });
        let radius = radius.unwrap_or(r);
        let Some(ends) = ends_about_centre(sk, e, c, m, radius) else { continue };
        let far = |(&p, at): (&usize, &Vec2)| sk.point(p).is_some_and(|q| q.dist(*at) > SAME_PLACE);
        if !ends.keys().all(|p| free(*p)) || !ends.iter().any(far) {
            continue;
        }
        for (p, at) in ends {
            if let Some(point) = start.points.get_mut(p) {
                point.pos = at;
            }
        }
        if let Some(CurveKind::Ellipse { r, .. }) = start.curves.get_mut(e).map(|x| &mut x.kind) {
            *r = radius;
        }
        centres.push((c, sk.point(c)?));
    }
    (!centres.is_empty()).then_some((start, centres))
}

/// Where the ends of the axis lines of ellipse `e` (centre `c`, major end `m`, minor radius `r`)
/// are, but for `m` itself. `None` without a major axis line: nothing pulls at the centre then.
fn ends_about_centre(sk: &Sketch, e: usize, c: usize, m: usize, r: f64) -> Option<BTreeMap<usize, Vec2>> {
    let holds = |test: &dyn Fn(&ConstraintKind) -> bool| sk.constraints.iter().any(|x| !x.driven && test(&x.kind));
    let bisected = sk.constraints.iter().filter(|x| !x.driven).filter_map(|x| match x.kind {
        ConstraintKind::Midpoint { p, l } if p == c => match sk.curves.get(l)?.kind {
            CurveKind::Line { a, b } => Some((l, a, b)),
            _ => None,
        },
        _ => None,
    });
    let (majors, others): (Vec<_>, Vec<_>) = bisected.partition(|&(_, a, b)| a == m || b == m);
    let &[(major, a, b)] = majors.as_slice() else { return None };
    let (centre, end) = (sk.point(c)?, sk.point(m)?);
    let across = cad_geom::sketch::line_direction(centre, end)?.perp() * r;
    let mut ends = BTreeMap::from([(if a == m { b } else { a }, centre * 2.0 - end)]);
    for (minor, a, b) in others {
        let square = holds(&|k| matches!(*k, ConstraintKind::Perpendicular { a, b } if (a, b) == (minor, major) || (a, b) == (major, minor)));
        let on = holds(&|k| matches!(*k, ConstraintKind::PointOnCurve { p, c } if c == e && (p == a || p == b)));
        // Another line the centre bisects has nothing to do with the major axis.
        if !(square && on) {
            continue;
        }
        // Each end stays on its side of the major axis.
        let side = if cad_geom::sketch::along(sk.point(a)? - centre, across) < 0.0 { -1.0 } else { 1.0 };
        for (p, at) in [(a, centre + across * side), (b, centre - across * side)] {
            if ends.insert(p, at).is_some() {
                return None;
            }
        }
    }
    Some(ends)
}

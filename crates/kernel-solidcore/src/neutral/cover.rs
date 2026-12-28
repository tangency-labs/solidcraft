//! Whether what a round is made from is there for the whole of its net.
//!
//! Over the net's whole range along the spine, taken through the map, the spine and the law are
//! defined, and each support is defined where the section meets it. A closed curve or a surface
//! direction that is periodic is defined everywhere. Where that fails the definition is lost by
//! name; the net still builds the face. The spine's ends are not the edge's ends; the face's
//! trims say what is used.
//!
//! solidcore's own records do not all keep to that: the ends of a round that widens lean out past
//! its edge's, and there solidcore goes on along the last piece of the spine, of the law and of a
//! support straight that way. No other reader is to guess so. The writer makes those pieces
//! longer ([`Short::Lengthened`]): the same polynomial by its polar form, with no new knot and at
//! the same parameters. The reader refuses what falls short ([`Short::Refused`]).

use solidcore_record::brep::blend::{
    BlendDefinitionRecord, ExactRoundDefinition, NurbsCurveRecord, NurbsSurfaceRecord, ProceduralBlendRecord, RadiusRecord, RevolutionRecord,
    SupportKindRecord, SupportRecord,
};

use super::define::{SAME_END, Stated, run};
use super::prove::{longer, piece};
use super::{P3, cross, dot, sub, unit};

/// What is done about a definition that ends short of its net.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Short {
    /// It is refused.
    Refused,
    /// Its last pieces are made longer, where they can be.
    Lengthened,
}

/// How near the kernel solves each section to, mm, and of the distance from the origin where that
/// is over 1 mm: its `certify` solves a station whose spine is at `m` to `1e-9 max(1, |m|)`
/// (solidcore-kernel, blend/fillet_section/section.rs, `solve_tol`). A foot at a support's very
/// edge stands that far to either side of it, and no farther.
const SOLVED: f64 = 1e-9;
/// The share of the reader's room the writer leaves unlengthened, so that what it writes is still
/// inside that room after a motion or a change of unit has rounded it.
const WRITTEN: f64 = 0.1;
/// How near a closed curve's ends are, mm, and of their coordinates.
const CLOSED: f64 = 1e-9;
/// The least weight the record holds.
const LEAST_WEIGHT: f64 = 1e-12;

type H = [f64; 4];

fn homogeneous(points: &[P3], weights: Option<&[f64]>) -> Vec<H> {
    points.iter().enumerate().map(|(i, p)| [p[0], p[1], p[2], weights.and_then(|w| w.get(i)).copied().unwrap_or(1.0)]).collect()
}

/// `points` back as the record holds them: without weights where there were none.
fn plain(points: Vec<H>, rational: bool) -> (Vec<P3>, Option<Vec<f64>>) {
    let weights = rational.then(|| points.iter().map(|h| h[3]).collect());
    (points.into_iter().map(|h| [h[0], h[1], h[2]]).collect(), weights)
}

/// The parameters `[a, b]` the net runs over, by a line `offset + scale t` of its own.
fn along(net: &NurbsSurfaceRecord, second: bool, offset: f64, scale: f64) -> Stated<[f64; 2]> {
    let (knots, degree) = if second { (&net.v_knots, net.v_degree) } else { (&net.u_knots, net.u_degree) };
    run(knots, degree, offset, scale)
}

/// Whether what is there over `of` is there over `at` but for `near`.
fn reaches(of: [f64; 2], at: [f64; 2], near: f64) -> bool {
    at[0] >= of[0] - near && at[1] <= of[1] + near
}

/// Whether `c` ends where it starts.
fn is_closed(c: &NurbsCurveRecord) -> bool {
    let points = homogeneous(&c.points, c.weights.as_deref());
    points.first().zip(points.last()).is_some_and(|(a, b)| {
        (0..3).all(|i| {
            let (x, y) = (a[i] / a[3], b[i] / b[3]);
            (x - y).abs() <= CLOSED * (1.0 + x.abs())
        })
    })
}

/// `c`, a closed curve, carried on once round before its start or after its end, where `at` runs
/// past them. The pieces are its own, moved by its period.
fn carried_round(c: &NurbsCurveRecord, at: [f64; 2]) -> Option<NurbsCurveRecord> {
    let p = c.degree as usize;
    let of = run(&c.knots, c.degree, 0.0, 1.0).ok()?;
    let period = of[1] - of[0];
    let ends = |k: &[f64]| Some(k.get(..=p)?.iter().all(|x| *x == of[0]) && k.get(k.len().checked_sub(p + 1)?..)?.iter().all(|x| *x == of[1]));
    if !ends(&c.knots)? || period <= 0.0 || at[0] < of[0] - period || at[1] > of[1] + period {
        return None;
    }
    let own = homogeneous(&c.points, c.weights.as_deref());
    let (first, last) = (own.first()?[3], own.last()?[3]);
    let inner = c.knots.get(p + 1..c.knots.len() - p - 1)?;
    let (mut knots, mut points) = (c.knots.clone(), own.clone());
    if at[0] < of[0] {
        // The weights of a piece may all be scaled together: the copy ends at the weight the
        // curve starts at.
        let scale = first / last;
        let mut before: Vec<H> = own.iter().map(|h| h.map(|x| x * scale)).collect();
        before.pop();
        before.append(&mut points);
        points = before;
        let mut k = vec![of[0] - period; p + 1];
        k.extend(inner.iter().map(|x| x - period));
        k.extend(vec![of[0]; p]);
        k.extend(knots.get(p + 1..)?);
        knots = k;
    }
    if at[1] > of[1] {
        let scale = points.last()?[3] / first;
        points.extend(own.iter().skip(1).map(|h| h.map(|x| x * scale)));
        knots.pop();
        knots.extend(inner.iter().map(|x| x + period));
        knots.extend(vec![of[1] + period; p + 1]);
    }
    let (points, weights) = plain(points, c.weights.is_some());
    Some(NurbsCurveRecord { knots, points, weights, ..c.clone() })
}

/// The knots of `c`, carried round by its `period`, back on the `stations` that taking the period
/// off rounded them away from. A section is solved at each station by the piece that starts there
/// and the one that ends there, so a knot a rounding to one side of it gives it the wrong one.
fn onto_stations(c: &mut NurbsCurveRecord, stations: &[f64], period: f64) {
    for t in &mut c.knots {
        // Two roundings of numbers up to the period: the knot's own a turn on, and its difference.
        let near = 4.0 * f64::EPSILON * period.max(t.abs());
        if let Some(s) = stations.iter().find(|s| (**s - *t).abs() <= near) {
            *t = *s;
        }
    }
}

/// `c` over `at` too, its last pieces longer. `positive`: whether its first coordinate, a radius,
/// is to stay over 0 there.
fn lengthened(c: &NurbsCurveRecord, at: [f64; 2], positive: bool, what: &str) -> Stated<NurbsCurveRecord> {
    let of = run(&c.knots, c.degree, 0.0, 1.0)?;
    let to = [at[0].min(of[0]), at[1].max(of[1])];
    let points = homogeneous(&c.points, c.weights.as_deref());
    let p = c.degree as usize;
    let bad = || format!("{what} ends at {of:?}, its net runs over {at:?}, and it could not be carried on as far");
    let (knots, points) = longer(&c.knots, p, &points, to).ok_or_else(bad)?;
    if !points.iter().all(|h| h.iter().all(|x| x.is_finite()) && h[3] >= LEAST_WEIGHT) {
        return Err(format!("{what} would reach a weight of 0 where it is carried on to {at:?}"));
    }
    if positive {
        for q in [[to[0], of[0]], [of[1], to[1]]].into_iter().filter(|q| q[0] < q[1]) {
            // By the coefficients over the part added: between them the radius is over the least.
            if !piece(&knots, p, &points, q).ok_or_else(bad)?.iter().all(|h| h[0] / h[3] > 0.0) {
                return Err(format!("{what} would reach 0 where it is carried on to {at:?}"));
            }
        }
    }
    let (points, weights) = plain(points, c.weights.is_some());
    Ok(NurbsCurveRecord { knots, points, weights, ..c.clone() })
}

/// The box `foot` reaches on its support over `at` of the spine.
fn reached(foot: &NurbsCurveRecord, at: [f64; 2]) -> Stated<[[f64; 2]; 2]> {
    let bad = || "where its section meets a support could not be followed on it".to_owned();
    let points = homogeneous(&foot.points, foot.weights.as_deref());
    let of = run(&foot.knots, foot.degree, 0.0, 1.0)?;
    let (from, to) = (at[0].clamp(of[0], of[1]), at[1].clamp(of[0], of[1]));
    let mut cuts = vec![from];
    cuts.extend(foot.knots.iter().filter(|t| from < **t && **t < to));
    cuts.push(to);
    cuts.dedup();
    let mut range = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
    for q in cuts.windows(2) {
        for c in piece(&foot.knots, foot.degree as usize, &points, [q[0], q[1]]).ok_or_else(bad)? {
            for (r, x) in range.iter_mut().zip([c[0] / c[3], c[1] / c[3]]) {
                if !x.is_finite() {
                    return Err(bad());
                }
                *r = [r[0].min(x), r[1].max(x)];
            }
        }
    }
    if range.iter().flatten().all(|x| x.is_finite()) { Ok(range) } else { Err(bad()) }
}

/// The lines of control points of `net` along its first direction, or its second.
fn lines(net: &NurbsSurfaceRecord, second: bool) -> Vec<Vec<H>> {
    let points = homogeneous(&net.points, net.weights.as_deref());
    let across = (net.v_count as usize).max(1);
    if second {
        points.chunks(across).map(<[H]>::to_vec).collect()
    } else {
        (0..across).map(|j| points.iter().skip(j).step_by(across).copied().collect()).collect()
    }
}

/// `near` mm in the parameter of a net along a direction, by the fastest of its lines at their
/// ends: no line goes on by more than `near` over it. 0 where all stand still.
fn in_parameter(near: f64, knots: &[f64], degree: u32, lines: &[Vec<H>]) -> f64 {
    let p = degree as usize;
    let n = knots.len().saturating_sub(p + 1);
    let leg = |a: Option<&H>, b: Option<&H>, wide: Option<f64>| {
        let (Some(a), Some(b), Some(wide)) = (a, b, wide) else { return 0.0 };
        let d: P3 = std::array::from_fn(|i| b[i] / b[3] - a[i] / a[3]);
        // The speed at an end: the first leg over its knots, by the weights there.
        f64::from(degree) * dot(d, d).sqrt() * (b[3] / a[3]) / wide
    };
    let wide = |i: usize, j: usize| Some(knots.get(j)? - knots.get(i)?).filter(|w| *w > 0.0);
    let fastest = lines.iter().fold(0.0_f64, |m, l| {
        let first = leg(l.first(), l.get(1), wide(1, p + 1));
        let last = leg(l.last(), l.len().checked_sub(2).and_then(|i| l.get(i)), n.checked_sub(1).and_then(|i| wide(i, n)));
        m.max(first).max(last)
    });
    if fastest > 0.0 && fastest.is_finite() { near / fastest } else { 0.0 }
}

/// Whether every point of `lines` is on the side of the apex of the cone `r` that its body is on.
fn short_of_the_apex(r: &RevolutionRecord, lines: &[Vec<H>]) -> bool {
    use cad_geom::det::DetMath;
    let Some(axis) = unit(cross(r.x_axis, r.y_axis)) else { return false };
    let slope = r.semi_angle_deg.to_radians().det_tan();
    let radius = |h: &H| r.radius + dot(sub([h[0] / h[3], h[1] / h[3], h[2] / h[3]], r.origin), axis) * slope;
    let (least, most) = lines.iter().flatten().map(radius).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
    // One side of the apex, and off it by more than the rounding of the distances.
    least > SOLVED * most.abs() || most < -SOLVED * least.abs()
}

/// Sees that the support is there where the section meets it, `on`. `near`: mm.
fn support(s: &mut SupportRecord, on: [[f64; 2]; 2], near: f64, short: Short) -> Stated<bool> {
    let (net, straight, turned) = match s {
        SupportRecord::Nurbs { kind, form, revolution, .. } => {
            let straight = matches!(kind, SupportKindRecord::Plane | SupportKindRecord::Cylinder | SupportKindRecord::Cone);
            (form, straight, (*kind == SupportKindRecord::Cone).then_some(revolution.as_ref()))
        }
        SupportRecord::Blend(b) => (&mut b.net, false, None),
    };
    let mut changed = false;
    for (second, r) in on.into_iter().enumerate().map(|(i, r)| (i == 1, r)) {
        let (knots, degree) = if second { (&net.v_knots, net.v_degree) } else { (&net.u_knots, net.u_degree) };
        let of = run(knots, degree, 0.0, 1.0)?;
        if reaches(of, r, 0.0) {
            continue;
        }
        let own = lines(net, second);
        // What can be made longer is, before a rounding on the way can cost it.
        let long = short == Short::Lengthened && straight && degree == 1;
        let near = if long { WRITTEN * near } else { near };
        if reaches(of, r, in_parameter(near, knots, degree, &own)) {
            continue;
        }
        let meets = |a: &H, b: &H| (0..3).all(|i| (a[i] / a[3] - b[i] / b[3]).abs() <= CLOSED * (1.0 + (a[i] / a[3]).abs()));
        if own.iter().all(|l| l.first().zip(l.last()).is_some_and(|(a, b)| meets(a, b))) {
            continue;
        }
        let past = || format!("its section meets a support over {r:?}, past the {of:?} the support is there for");
        if !long {
            return Err(past());
        }
        let to = [r[0].min(of[0]), r[1].max(of[1])];
        let long: Option<Vec<_>> = own.iter().map(|l| longer(knots, 1, l, to)).collect();
        let long = long.filter(|l| !l.is_empty()).ok_or_else(past)?;
        let knots = long.first().map(|(k, _)| k.clone()).ok_or_else(past)?;
        let long: Vec<Vec<H>> = long.into_iter().map(|(_, l)| l).collect();
        if !long.iter().flatten().all(|h| h.iter().all(|x| x.is_finite()) && h[3] >= LEAST_WEIGHT) {
            return Err(format!("{}: it would reach a weight of 0", past()));
        }
        if turned.is_some_and(|r| r.is_none_or(|r| !short_of_the_apex(r, &long))) {
            return Err(format!("{}: the cone would reach its apex", past()));
        }
        // Back in the order the record has them: along the second direction first.
        let ordered: Vec<H> = if second {
            long.into_iter().flatten().collect()
        } else {
            (0..net.u_count as usize).flat_map(|i| long.iter().filter_map(move |l| l.get(i).copied())).collect()
        };
        if ordered.len() != net.points.len() {
            return Err(past());
        }
        (net.points, net.weights) = plain(ordered, net.weights.is_some());
        if second {
            net.v_knots = knots
        } else {
            net.u_knots = knots
        }
        changed = true;
    }
    Ok(changed)
}

/// Sees that `c`, of the spine's parameter, is there over `at`.
fn curve(c: &mut NurbsCurveRecord, at: [f64; 2], room: f64, short: Short, radius: bool, what: &str) -> Stated<bool> {
    let of = run(&c.knots, c.degree, 0.0, 1.0)?;
    if reaches(of, at, room * SAME_END * (of[1] - of[0])) {
        return Ok(false);
    }
    if short == Short::Refused {
        return Err(format!("its net runs over {at:?} of its spine, and {what} is stated over {of:?}"));
    }
    *c = lengthened(c, at, radius, what)?;
    Ok(true)
}

/// Sees that the round `d` is stated over the whole of `net`, and so each round it is made from.
/// Whether anything of it was changed for that: under [`Short::Refused`], only a closed spine
/// carried round.
pub(super) fn round(d: &mut BlendDefinitionRecord, net: &NurbsSurfaceRecord, short: Short) -> Stated<bool> {
    // The definition's first parameter is the spine's.
    let at = along(net, d.map.swapped, d.map.a[0], d.map.b[0])?;
    let room = if short == Short::Refused { 1.0 } else { WRITTEN };
    let of = run(&d.leader.knots, d.leader.degree, 0.0, 1.0)?;
    let mut changed = false;
    // A closed spine is there everywhere, and a law that closes with it.
    let round_it = !reaches(of, at, SAME_END * (of[1] - of[0])) && is_closed(&d.leader);
    let law_too = round_it
        && match &d.radius {
            RadiusRecord::Law(law) => {
                let own = run(&law.knots, law.degree, 0.0, 1.0)?;
                let near = SAME_END * (of[1] - of[0]);
                is_closed(law) && (own[0] - of[0]).abs() <= near && (own[1] - of[1]).abs() <= near
            }
            _ => false,
        };
    if round_it && short == Short::Refused {
        // solidcore's go on along their last pieces, so it is handed the pieces they come to.
        d.leader = carried_round(&d.leader, at).ok_or_else(|| format!("its net runs over {at:?} of its spine, more than once round its {of:?}"))?;
        onto_stations(&mut d.leader, &d.seeds[0].knots, of[1] - of[0]);
        if let RadiusRecord::Law(law) = &mut d.radius
            && law_too
        {
            *law = carried_round(law, at).ok_or_else(|| "its radius could not be carried round its spine".to_owned())?;
            onto_stations(law, &d.seeds[0].knots, of[1] - of[0]);
        }
        changed = true;
    }
    if !round_it {
        changed |= curve(&mut d.leader, at, room, short, false, "the spine")?;
    }
    if let RadiusRecord::Law(law) = &mut d.radius
        && !law_too
    {
        changed |= curve(law, at, room, short, true, "its radius")?;
    }
    let size = d.leader.points.iter().enumerate().fold(1.0_f64, |m, (i, p)| {
        let w = d.leader.weights.as_ref().and_then(|w| w.get(i)).copied().unwrap_or(1.0);
        m.max(dot(*p, *p).sqrt() / w)
    });
    for (foot, s) in d.seeds.iter().zip(&mut d.supports) {
        // A foot is where a reader starts to solve, and is not carried on.
        let of = run(&foot.knots, foot.degree, 0.0, 1.0)?;
        if !reaches(of, at, SAME_END * (of[1] - of[0])) {
            return Err(format!("its net runs over {at:?} of its spine, and where its section meets a support is stated over {of:?}"));
        }
        changed |= support(s, reached(foot, at)?, SOLVED * size, short)?;
        if let SupportRecord::Blend(b) = s {
            changed |= inner(b, short)?;
        }
    }
    Ok(changed)
}

/// Sees that the spine of a round of an exact class is stated over the whole of `net`, and each
/// round it is made from over its own. The class says nothing of where its section meets its
/// supports, so nothing is asked of that.
pub(super) fn exact_round(d: &mut ExactRoundDefinition, net: &NurbsSurfaceRecord, short: Short) -> Stated<bool> {
    let at = along(net, d.leader_map.along_v, d.leader_map.a, d.leader_map.b)?;
    let room = if short == Short::Refused { 1.0 } else { WRITTEN };
    let mut changed = match &mut d.leader {
        Some(leader) if !is_closed(leader) => curve(leader, at, room, short, false, "the spine")?,
        _ => false,
    };
    for s in &mut d.supports {
        if let SupportRecord::Blend(b) = s {
            changed |= inner(b, short)?;
        }
    }
    Ok(changed)
}

/// [`round`], of a round another is made from.
pub(super) fn inner(b: &mut ProceduralBlendRecord, short: Short) -> Stated<bool> {
    round(&mut b.definition, &b.net, short).map_err(|why| format!("the round it is made from is lost: {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `x(t) = 1 + t` over [0, 1] as a law, its values multiplied by `weights` where given.
    fn line(values: [f64; 2], weights: Option<[f64; 2]>) -> NurbsCurveRecord {
        let w = weights.unwrap_or([1.0; 2]);
        NurbsCurveRecord {
            dim: 3,
            points_3d: true,
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[values[0] * w[0], 0.0, 0.0], [values[1] * w[1], 0.0, 0.0]],
            weights: weights.map(|w| w.to_vec()),
        }
    }

    #[test]
    fn a_curve_is_carried_on_as_the_same_polynomial() {
        // t³ − t over [0, 1] and [1, 3], its polar form at the knots, carried on to [−1/2, 4].
        let polar = |a: f64, b: f64, c: f64| a * b * c - (a + b + c) / 3.0;
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 3.0, 3.0, 3.0];
        let points: Vec<H> = (1..=5).map(|i| [polar(knots[i], knots[i + 1], knots[i + 2]), 0.0, 0.0, 1.0]).collect();
        let (long, moved) = longer(&knots, 3, &points, [-0.5, 4.0]).unwrap();
        assert_eq!(long, [-0.5, -0.5, -0.5, -0.5, 1.0, 4.0, 4.0, 4.0, 4.0], "no new knot");
        for (i, h) in (1..=5).zip(&moved) {
            let want = polar(long[i], long[i + 1], long[i + 2]);
            assert!((h[0] - want).abs() <= 1e-13 * (1.0 + want.abs()) && h[3] == 1.0, "{i}: {h:?} for {want}");
        }
    }

    #[test]
    fn a_closed_curve_is_carried_round_onto_its_stations() {
        // A square of side 1 from its corner at t = 0.1, 0.4 on each side: 1.6 round. Turned back
        // once, its corners are at -1.1, -0.7 and -0.3, where 0.5 - 1.6 and its like do not round to.
        let corners = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]];
        let square = NurbsCurveRecord {
            dim: 3,
            points_3d: true,
            degree: 1,
            knots: vec![0.1, 0.1, 0.5, 0.9, 1.3, 1.7, 1.7],
            points: corners.to_vec(),
            weights: None,
        };
        let stations = [-1.1, -0.7, -0.3, 0.1, 0.5];
        let mut round = carried_round(&square, [-1.1, 0.5]).unwrap();
        assert!(round.knots.iter().filter(|t| **t < 0.0).any(|t| !stations.contains(t) && *t > -1.4), "nothing rounds: {:?}", round.knots);
        onto_stations(&mut round, &stations, 1.6);
        assert_eq!(round.knots[2..=6], [-1.1, -0.7, -0.3, 0.1, 0.5]);
        assert_eq!(round.points, [&corners[..4], &corners[..]].concat());
        assert!(carried_round(&square, [-1.6, 0.5]).is_none(), "more than once round");
    }

    #[test]
    fn a_radius_or_a_weight_that_would_reach_nothing_is_not_carried_on() {
        // A radius of t + 0.004 is 0 at −0.004.
        let law = line([0.004, 1.004], None);
        let short_of = lengthened(&law, [-0.0039, 1.0], true, "its radius").unwrap();
        assert!((short_of.points[0][0] - 0.0001).abs() <= 1e-15);
        assert!(lengthened(&law, [-0.0041, 1.0], true, "its radius").unwrap_err().contains("would reach 0"));
        // A weight of the same course, under a radius that stays 1.
        let law = line([1.0, 1.0], Some([0.004, 1.004]));
        assert!(lengthened(&law, [-0.0039, 1.0], true, "its radius").is_ok());
        assert!(lengthened(&law, [-0.0041, 1.0], true, "its radius").unwrap_err().contains("a weight of 0"));
    }

    #[test]
    fn a_plane_goes_on_and_a_free_support_does_not() {
        // 10 by 4 at a millimetre to the parameter, met from −0.0412 to 10.
        let net = NurbsSurfaceRecord {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            u_knots: vec![0.0, 0.0, 10.0, 10.0],
            v_knots: vec![0.0, 0.0, 4.0, 4.0],
            points: vec![[10.0, 0.0, 0.0], [10.0, 0.0, 4.0], [10.0, 10.0, 0.0], [10.0, 10.0, 4.0]],
            weights: None,
        };
        let of = |kind| SupportRecord::Nurbs { kind, form: net.clone(), revolution: None, plane: None };
        let on = [[-0.0412, 10.0], [2.0, 3.0]];
        let mut plane = of(SupportKindRecord::Plane);
        assert_eq!(support(&mut plane, on, 1e-9, Short::Lengthened), Ok(true));
        let SupportRecord::Nurbs { form, .. } = &plane else { panic!("a support on a net") };
        assert_eq!((&form.u_knots, &form.v_knots), (&vec![-0.0412, -0.0412, 10.0, 10.0], &net.v_knots));
        for (got, want) in form.points.iter().zip([[10.0, -0.0412, 0.0], [10.0, -0.0412, 4.0], [10.0, 10.0, 0.0], [10.0, 10.0, 4.0]]) {
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() <= 1e-14), "{got:?} for {want:?}");
        }
        assert_eq!(support(&mut plane, on, 1e-9, Short::Refused), Ok(false), "it covers now");
        for (kind, short) in [(SupportKindRecord::Free, Short::Lengthened), (SupportKindRecord::Plane, Short::Refused)] {
            assert!(support(&mut of(kind), on, 1e-9, short).unwrap_err().contains("the support is there for"), "{kind:?}");
        }
        // Either side of what a section is solved to, 1e-9 mm.
        assert_eq!(support(&mut of(SupportKindRecord::Free), [[-0.9e-9, 10.0], [2.0, 3.0]], 1e-9, Short::Refused), Ok(false));
        assert!(support(&mut of(SupportKindRecord::Free), [[-1.1e-9, 10.0], [2.0, 3.0]], 1e-9, Short::Refused).is_err());
    }

    #[test]
    fn a_cone_goes_on_short_of_its_apex() {
        // Radius 1 at z = 0 and 3 at z = 2, so its apex is at z = −1: two of its lines, across.
        let at = |z: f64| [[1.0 + z, 0.0, z], [0.0, 1.0 + z, z]];
        let net = NurbsSurfaceRecord {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 2.0, 2.0],
            points: vec![at(0.0)[0], at(2.0)[0], at(0.0)[1], at(2.0)[1]],
            weights: None,
        };
        let turned = RevolutionRecord { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0], radius: 1.0, semi_angle_deg: 45.0 };
        let cone = SupportRecord::Nurbs { kind: SupportKindRecord::Cone, form: net, revolution: Some(turned), plane: None };
        assert_eq!(support(&mut cone.clone(), [[0.0, 1.0], [-0.9, 2.0]], 1e-9, Short::Lengthened), Ok(true));
        assert!(support(&mut cone.clone(), [[0.0, 1.0], [-1.1, 2.0]], 1e-9, Short::Lengthened).unwrap_err().contains("apex"));
    }
}

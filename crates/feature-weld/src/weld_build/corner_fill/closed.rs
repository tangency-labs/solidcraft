//! A corner three bends meet at (#24180 W112, step 2): the walls of a box that is bent there too, with no
//! seam between them, so that a cutout goes through three sheets. As between two bends, each bend's
//! section carried on over the corner fills it, and the cutout's shape is not read.

use std::collections::BTreeSet;

use cad_geom::ball_corner::BallCorner;
use cad_geom::det::DetMath;
use solidcraft_kernel::profiles::{ProfileCurve, revolve_curves};
use solidcraft_kernel::{Body, BoolOp};

use super::relief::Layer;
use super::{
    ALIKE, Arm, Carried, Edges, P3, SAME, Side, Turned, all_arms, base_of, carried, cross, cut_through_base, dot, missing_of, sheet, vadd, vscale,
    within,
};

use super::bowed::{piece, rise_of, sheet_through};
use super::{ReliefFace, vsub, vunit};

const QUARTER: f64 = std::f64::consts::FRAC_PI_2;

/// Told where three bends alike have no ball between them: the kernel refused it ([`rounded`]).
pub(super) const NO_BALL: &str = "Three bends meet at this corner, and the round piece between them could not be made: the bends are \
     carried on until they meet, so the weld stands out farther in the middle of the corner than a round one would.";
/// Told where the corner of all three could not be made ([`filled`]), or one turns the other way ([`turned_away`]),
/// and two of the bends are carried on alone.
pub(super) const TWO_ONLY: &str = "Three bends meet at this corner, and a fill for all three could not be made: the weld fills it between two \
     of them, as if the third were not there. Check its shape at the third bend.";

/// Told where a wall of the two bends goes on into another bend at their cutout ([`goes_on`]).
pub(super) const MORE: &str = "More than two bends meet at this corner: the weld fills it between two of them, as if the others were not \
     there. Check its shape at the others.";

/// Told where more than three bends meet and all are carried on ([`all_round`]).
pub(super) const TO_A_POINT: &str = "More than three bends meet at this corner: the weld carries each on until they meet, so it comes to a \
     point in the middle.";

/// The most bends looked for round one cutout.
const MOST: usize = 8;

/// The bends that end at one cutout with `p` and `q` where more than three do, as four sheets folded round one hole have them: from
/// `q` on, each sharing a sheet with the one before, round to `p`. `None` where they do not go all the way round, all to one side.
pub(super) fn ring(body: &Body, edges: &Edges, [p, q]: [&Arm; 2]) -> Option<Vec<Arm>> {
    let [_, j] = base_of(p, q)?;
    let arms = all_arms(body, edges);
    // the next bend on the sheet `side` of `last`, and its other sheet
    let next = |last: &Arm, side: usize| {
        arms.iter().find_map(|g| {
            let [a, m] = base_of(last, g).filter(|two| two[0] == side)?;
            cut_through_base(edges, [last, g], [a, m])?;
            carried(body, edges, [last, g]).filter(|(_, turned, _)| *turned == Turned::In)?;
            Some((g.clone(), 1 - m))
        })
    };
    let mut others: Vec<Arm> = Vec::new();
    let mut side = 1 - j;
    while others.len() < MOST {
        let (g, on) = next(others.last().unwrap_or(q), side)?;
        if g.skins == p.skins && dot(g.w, p.w) > 0.0 {
            return (others.len() > 1).then_some(others);
        }
        others.push(g);
        side = on;
    }
    None
}

/// The other bends that meet the bends `pair` at their cutout: the [`third`], or the rest of a [`ring`].
pub(super) fn others(body: &Body, edges: &Edges, pair: [&Arm; 2]) -> Vec<Arm> {
    third(body, edges, pair).map(|g| vec![g]).or_else(|| ring(body, edges, pair)).unwrap_or_default()
}

/// The corner of the bends `arms`, a [`ring`] in its order, as if it were not cut, less what of it `body` has: each carried on up to
/// the outsides of all the others, in the `layer` of the sheets asked for.
pub(super) fn all_round(body: &Body, edges: &Edges, arms: &[&Arm], layer: Layer) -> Option<Body> {
    let on: Vec<Arm> = arms.iter().map(|arm| arm.thinned(layer)).collect();
    let (mut ones, mut twos) = (Vec::new(), Vec::new());
    for (arm, next) in arms.iter().zip(arms.iter().skip(1).chain(arms.first())) {
        let ([one, two], turned, _) = carried(body, edges, [*arm, *next])?;
        if turned != Turned::In {
            return None;
        }
        ones.push(one);
        twos.push(two);
    }
    // (each beside the one after it and beside the one before it)
    twos.rotate_right(1);
    let both = ones.into_iter().zip(&twos).zip(&on);
    let bends: Vec<Carried> = both.map(|((after, before), arm)| Carried { arm, ..as_both(after, before) }).collect();
    missing_of(&mitred(&bends)?, body, arms)
}

/// Whether a wall of the bend `p` or `q` goes on into another bend that ends at their corner too, as where four sheets
/// are folded round one hole.
pub(super) fn goes_on(body: &Body, edges: &Edges, [p, q]: [&Arm; 2]) -> bool {
    let arms = all_arms(body, edges);
    let into_another =
        |a: &Arm, base: usize| arms.iter().any(|g| base_of(a, g).is_some_and(|[i, _]| i != base) && carried(body, edges, [a, g]).is_some());
    base_of(p, q).is_some_and(|[i, j]| into_another(p, i) || into_another(q, j))
}

fn op(a: &Body, b: &Body, op: BoolOp) -> Option<Body> {
    solidcraft_kernel::boolean(a, b, op).ok().flatten()
}

/// The bend between the walls of the bends `p` and `q` that ends at the same cutout: it shares one wall
/// with each of them, and the cutout runs on through both walls to its end. `None` where a seam parts the
/// walls there, or the bend turns the other way ([`turned_away`]).
pub(super) fn third(body: &Body, edges: &Edges, pair: [&Arm; 2]) -> Option<Arm> {
    joining(body, edges, pair, std::convert::identity)
}

/// Whether the bend between the walls turns the other way from the bends `p` and `q`, as in a box whose rim is
/// flanged outwards: the walls' inside at it is their outside at those two.
pub(super) fn turned_away(body: &Body, edges: &Edges, pair: [&Arm; 2]) -> bool {
    joining(body, edges, pair, from_inside).is_some()
}

/// `arm` with its sheet's two skins changed over.
fn from_inside(arm: Arm) -> Arm {
    let [r, big] = arm.radii;
    let sides = arm.sides.map(|s| Side { out: vscale(s.out, -1.0), outer: s.inner, inner: s.outer });
    Arm { radii: [-big, -r], sides, ..arm }
}

/// The bend that joins the walls of `p` and `q` at their cutout, each bend there taken as `seen` gives it.
fn joining(body: &Body, edges: &Edges, [p, q]: [&Arm; 2], seen: fn(Arm) -> Arm) -> Option<Arm> {
    let [i, j] = base_of(p, q)?;
    let beside = |f: usize| -> BTreeSet<usize> {
        let has = |fs: &[u32]| fs.iter().any(|&g| g as usize == f);
        edges.iter().filter(|(fs, _)| has(fs)).flat_map(|(fs, _)| fs.iter().map(|&g| g as usize)).collect()
    };
    // its end is `p`'s, lies beside that, or goes through `p`'s wall
    let wall = &p.sides[1 - i];
    let (outer, inner) = (beside(*wall.outer.first()?), beside(*wall.inner.first()?));
    let own = p.faces.iter().flat_map(|&f| beside(f)).chain(p.faces.iter().copied());
    let ends: BTreeSet<usize> = outer.intersection(&inner).copied().chain(own).collect();
    let joins = |g: &Arm| {
        let (Some([a, m]), Some([b, n])) = (base_of(p, g), base_of(q, g)) else { return false };
        let cut_to = |arm: &Arm, sides: [usize; 2]| cut_through_base(edges, [arm, g], sides).is_some();
        a == 1 - i && b == 1 - j && m != n && cut_to(p, [a, m]) && cut_to(q, [b, n])
    };
    let there = all_arms(body, edges).into_iter().filter(|g| g.faces.iter().any(|f| ends.contains(f)));
    there.map(seen).find(joins)
}

/// The corner of the three bends `arms` as if it were not cut, less what of it `body` has, how far the
/// cutout goes past the bends into a sheet, and whether the kernel refused the ball that belongs between them
/// (`ball` makes it: [`rounded`]). Partial penetration carries on only that `layer` of the sheets. `None` where the
/// sheets do not all stand round it, or the kernel makes no such fill.
pub(super) fn filled(
    body: &Body,
    edges: &Edges,
    arms: [&Arm; 3],
    layer: Layer,
    ball: impl FnOnce(&[Carried; 3]) -> Option<Body>,
) -> Option<(Body, f64, bool)> {
    let [p, q, g] = arms;
    // shortcut: where one of the sheets turns away from the other two, only the two bends picked are
    // carried on, and told ([`TWO_ONLY`]); upgrade when such a corner is welded
    let pair = |a, b| carried(body, edges, [a, b]).filter(|(_, turned, _)| *turned == Turned::In);
    let ([pq, qp], _, in_base) = pair(p, q)?;
    let ([pg, gp], _, in_one) = pair(p, g)?;
    let ([qg, gq], _, in_other) = pair(q, g)?;
    let on = arms.map(|arm| arm.thinned(layer));
    let [a, b, c] = [as_both(pq, &pg), as_both(qp, &qg), as_both(gp, &gq)];
    let bends = [Carried { arm: &on[0], ..a }, Carried { arm: &on[1], ..b }, Carried { arm: &on[2], ..c }];
    let round = alike(&bends);
    let ball = if round { ball(&bends) } else { None };
    let no_ball = round && ball.is_none();
    let corner = ball.or_else(|| mitred(&bends))?;
    Some((missing_of(&corner, body, &arms)?, in_base.max(in_one).max(in_other), no_ball))
}

/// [`filled`] with the ball between the three bends under the `face` asked for: one crown or dip, that high or deep in
/// the ball's middle and run out to nothing at the bends (AlexanderMech, 24 Dec 2026).
/// shortcut: `None`, flush and told, where the bends are not [`alike`]: they come to a point, with no round piece the
/// face could lie on; upgrade when such a corner is welded with one.
pub(super) fn faced(body: &Body, edges: &Edges, arms: [&Arm; 3], layer: Layer, face: ReliefFace) -> Option<Body> {
    let mut laid = false;
    let (fill, _, _) = filled(body, edges, arms, layer, |bends| {
        let ball = with_ball(bends, Some(face));
        laid = ball.is_some();
        ball
    })?;
    (laid && fill.open_edge_count().ok()? == 0 && fill.lumps().ok()?.len() == 1).then_some(fill)
}

/// One bend as it is carried on beside each of the other two: what is its base beside the one is its wall
/// beside the other.
fn as_both<'a>(beside_one: Carried<'a>, beside_other: &Carried) -> Carried<'a> {
    let (one, other) = (&beside_one, beside_other);
    let (start, crossing) = (one.start.min(other.start), one.crossing.max(other.crossing));
    let (base, wall) = (one.base.max(other.wall), one.wall.max(other.base));
    Carried { start, crossing, base, wall, ..beside_one }
}

/// Whether the three are quarter bends alike, square to each other.
fn alike([p, q, g]: &[Carried; 3]) -> bool {
    let square = |a: &Carried, b: &Carried| {
        (a.arm.radii[1] - b.arm.radii[1]).abs() < SAME && (a.turn - QUARTER).abs() < ALIKE && dot(a.arm.w, b.arm.w).abs() < ALIKE
    };
    square(p, q) && square(q, g) && square(g, p)
}

/// The middle of the ball between the three bends `arms` on its outside, and the way out there. `None` where they are not
/// [`alike`]: they come to a point.
pub(super) fn ball_middle(body: &Body, edges: &Edges, [p, q, g]: [&Arm; 3]) -> Option<(P3, P3)> {
    let pair = |b| carried(body, edges, [p, b]).filter(|(_, turned, _)| *turned == Turned::In);
    let (([a, b], ..), ([_, c], ..)) = (pair(q)?, pair(g)?);
    let bends = [a, b, c];
    if !alike(&bends) {
        return None;
    }
    // (where the three axes meet, as [`with_ball`] has it)
    let centre = vadd(p.origin, vscale(p.w, bends[0].crossing - dot(p.origin, p.w)));
    let way = vunit(vadd(vadd(p.w, q.w), g.w))?;
    Some((vadd(centre, vscale(way, p.radii[1])), way))
}

/// Three bends that are [`alike`]: each carried on to where the other two start, and the eighth of a ball
/// between them, as a fillet round a box's corner has it. `None` where the kernel refuses it.
pub(super) fn rounded(bends: &[Carried; 3]) -> Option<Body> {
    with_ball(bends, None)
}

/// [`rounded`], its ball under a `face`. `None` too where that does not come out with the metal it should have.
fn with_ball(bends: &[Carried; 3], face: Option<ReliefFace>) -> Option<Body> {
    let [p, q, g] = bends;
    let ([r, big], [x, y, z]) = (p.arm.radii, [p.arm.w, q.arm.w, g.arm.w]);
    // where the three axes meet; the ball's section between `x` and `z`, turned about `z` to `y`
    let c = vadd(p.arm.origin, vscale(x, p.crossing - dot(p.arm.origin, x)));
    let on = |way: P3, far: f64| vadd(c, vscale(way, far));
    let out = cross(x, z);
    let arc = |axis: P3, reference: P3, radius: f64| ProfileCurve::Arc { center: c, axis, reference, radius, start: 0.0, end: QUARTER };
    let about = vscale(z, dot(cross(x, y), z).signum());
    let shell = |big: f64| {
        let mut section = vec![arc(out, x, big), ProfileCurve::Line { start: on(z, big), end: on(z, r) }];
        // (bends sharp inside: a whole ball)
        if r > SAME {
            section.push(arc(vscale(out, -1.0), z, r));
        }
        section.push(ProfileCurve::Line { start: on(x, r), end: on(x, big) });
        revolve_curves(&section, c, about, QUARTER, true, None).ok()
    };
    let ball = match face.map(rise_of) {
        None => shell(big)?,
        Some((rise, level)) => {
            let skin = BallCorner { center: c, axes: [x, y, z], radius: big, rise, level };
            let span: Vec<f64> = (0..=32).map(|k| BallCorner::REACH * (f64::from(k) / 16.0 - 1.0)).collect();
            let middle = vunit(vsub(skin.at(0.0, 0.0)?, c))?;
            let bowed = sheet_through(&span, &span, |i, j| skin.at(span[i], span[j]).unwrap_or(c))?;
            // (thicker than the face is high, and what lies under it, halfway through where a dip leaves it thinnest)
            let ball = piece(&shell(big + 1.5 * rise.abs())?, &bowed, on(middle, f64::midpoint(r, big + rise.min(0.0))))?;
            let flush = std::f64::consts::FRAC_PI_6 * (big.det_powi(3) - r.det_powi(3));
            if (ball.volume_at(1e-9)? - flush - skin.added()).abs() > 0.01 * flush {
                return None;
            }
            ball
        }
    };
    bends.iter().try_fold(ball, |all, bend| op(&all, &sheet(bend, bend.crossing)?, BoolOp::Union))
}

/// Any three bends or more, in the order they lie round the corner: each carried on through it, up to the outside of the others.
fn mitred(bends: &[Carried]) -> Option<Body> {
    let narrow = |a: &Carried, b: &Carried| {
        let along = dot(a.arm.w, b.arm.w);
        (1.0 - along * along).sqrt()
    };
    let size = |c: &Carried| 4.0 * c.arm.radii[1] + c.base + c.wall + (c.crossing - c.start).abs();
    let beside = bends.iter().zip(bends.iter().skip(1).chain(bends.first()));
    let far = 2.0 * bends.iter().map(size).sum::<f64>() / beside.map(|(a, b)| narrow(a, b)).fold(1.0, f64::min);
    let (first, rest) = bends.split_first()?;
    let on = |c: &Carried| sheet(c, c.crossing + far);
    let all = rest.iter().try_fold(on(first)?, |all, c| op(&all, &on(c)?, BoolOp::Union))?;
    bends.iter().try_fold(all, |corner, c| op(&corner, &within(c, c.arm.radii[1], far, false)?, BoolOp::Intersect))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::arms_on;
    use super::*;
    use crate::weld_build::tests::bent_three_ways;
    use crate::weld_motion_tests::block;

    /// The box of `a_corner_three_bends_meet_at_is_filled_as_if_not_cut_f112`, cut out 1 past its bends of 5 / 6: 76.57
    /// mm3 with the ball between them, 82.22 (integrated on a grid) with none made, and that is told.
    #[test]
    fn a_corner_whose_ball_is_refused_is_the_bends_carried_on_and_told_f112() {
        let tray = bent_three_ways(6.0, &block([-1.0; 3], [7.0; 3]));
        let edges = tray.edge_faces_and_points();
        let k = 6.0 - 5.5 * std::f64::consts::FRAC_1_SQRT_2;
        let arm = |at: P3| arms_on(&tray, &edges, tray.nearest_face(at.into()).unwrap().1).pop().unwrap();
        let [p, q, g] = [[7.0, k, k], [k, 7.0, k], [k, k, 7.0]].map(arm);
        let check = |made: Option<(Body, f64, bool)>, refused: bool, want: f64| {
            let (fill, _, told) = made.unwrap();
            let volume = fill.volume_at(1e-9).unwrap();
            assert!(told == refused && (volume - want).abs() < 0.002 * want, "{volume}, want {want}; told {told}");
        };
        check(filled(&tray, &edges, [&p, &q, &g], Layer::Whole, |_| None), true, 82.22);
        check(filled(&tray, &edges, [&p, &q, &g], Layer::Whole, rounded), false, 76.566);
    }
}

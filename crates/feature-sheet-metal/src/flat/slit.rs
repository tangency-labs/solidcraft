//! The slit a tear bend relief cuts in the flat: a cut of no width along the end of a bend's
//! zone, where the panel that runs on past the bend's end parts from the bend.
//!
//! Not upstream (SolidCraft's sheet metal, moved into the kernel so that the application computes
//! no geometry, docs/layers.md §1).
//!
//! It also cuts the slit that parts two flanges an Edge Flange makes together at an inside corner
//! of a panel, a hole's or one its outline turns in at (#11903), and finds an edge again once the
//! slit has shortened it.
//!
//! | Rust                   | SolidCraft (`crates/doc`)                         |
//! |------------------------|---------------------------------------------------|
//! | [`tear_slit`]          | `sheet_surface_convert::tear_slits`               |
//! | [`inside_corner_slit`] | `sheet_surface_features::slit_inside_corners`     |
//! | [`corner_spread`]      | `eval_more::sheet_eval`                           |
//! | [`stretch_through`]    | `sheet_surface_features::slit_edge`               |
//! | [`opening_corner_slit`] | `sheet_surface_convert::cut_opening_corners`     |
//! | [`opening_corner_apart`] | `sheet_surface_convert::cut_opening_corners`    |
//! | [`wall_to_corner`]     | `sheet_surface_convert::cut_opening_corners`      |
//! | [`slit_side_across`]   | `sheet_surface_convert::cut_opening_corners`      |
//! | [`wall_beyond_slit`]   | `sheet_surface_convert::cut_opening_corners`      |
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::{Anchor, Bend, Rigid2};
use cad_geom::bend_side::ahead_of_side;
use cad_geom::det::DetMath;
use cad_values::Vec2;
use cad_values::{Loop2, Seg2};
use solidcraft_kernel::affine::loop_holds;
use solidcraft_math::prelude::*;

/// A corner of a panel's outline this close (mm) to the line square to its anchor at the bend's
/// end lies on that line.
const ON_END: f64 = 1e-9;

/// A slit reaches out past its start by more than this (mm), or there is none.
const MIN_REACH: f64 = 1e-9;

/// Where the flat is cut at one end of a bend's zone that a tear bend relief parts: along the
/// zone's end, from `from` (where the tangent line of the panel that runs on past the end meets
/// it) toward `to` (where the other panel's tangent line meets it: the panel that ends there).
/// The cut starts `depth` back from `from`, inside the panel that runs on (as deep as a slot
/// relief would reach), and runs out to the farthest corner, along that way, of the ending
/// panel's outline `outline` on the line square to its anchor `ends` at `at` along it, the panel
/// laid in the flat by `place`. The cut has no width: the tear takes no metal.
///
/// `None` when `from` and `to` are one point (the zone's end has no way), or no corner of the
/// outline on that line reaches out past `from`.
#[must_use]
pub fn tear_slit(from: Vec2, to: Vec2, depth: f64, ends: &Anchor, at: f64, outline: &Loop2, place: &Rigid2) -> Option<[Vec2; 2]> {
    let n = (to - from).normalized()?;
    let corner = ends.origin + ends.dir * at;
    let reach = outline
        .segs
        .iter()
        .map(Seg2::start)
        .filter(|v| (*v - corner).dot(ends.dir).abs() <= ON_END)
        .map(|v| place.point(v).dot(n))
        .reduce(f64::max)?;
    let along = from.dot(n);
    (reach > along + MIN_REACH).then(|| [from - n * depth, from + n * (reach - along)])
}

/// Two edges whose ways from their shared corner cross by no more than this (the sine of the
/// angle between them) run on in one line, or back along each other: no corner.
const IN_LINE: f64 = 1e-6;

/// The least sine of half a corner's angle a slit is reckoned with: a corner sharper than about
/// 0.1° is slit as if it were that sharp.
const MIN_HALF_SINE: f64 = 1e-3;

/// How deep [`inside_corner_slit`] cuts into the panel at an inside corner where two flanges
/// bend `angle` with inside `radius` from a sheet `thickness` thick, their bends starting `offset`
/// farther out of the material than the edges (#27365): the bends' outside setback
/// (R + T) tan(θ/2) plus one thickness of relief, less the offset. Never negative: with the bends
/// wholly outside the panel the slit still parts the flat flanges by its gap-length end.
#[must_use]
pub fn inside_corner_depth(radius: f64, thickness: f64, angle: f64, offset: f64) -> f64 {
    ((radius + thickness) * (angle / 2.0).det_tan() + thickness - offset).max(0.0)
}

/// How much further out from an edge at an inside corner, toward the flange on the other edge, a
/// flange bent `angle` there reaches than the side it ends on, the slit's carried straight on
/// across the bend: what [`inside_corner_slit`] takes up as its `spread`, so that the two flanges'
/// metal stays the gap apart, folded and laid flat. Folded, the outside of the bend (radius
/// `radius` + `thickness`) reaches past that side early in its turn, though the wall it ends on
/// may not; laid flat, the bend and the wall do where the allowance is longer than the setbacks
/// either side of the sharp. The sharp lies outside the sheet where the bend turns
/// `toward_material` and on its inside where it turns away. Never negative.
#[must_use]
pub fn corner_spread(angle: f64, radius: f64, thickness: f64, k_factor: f64, toward_material: bool) -> f64 {
    let outside = radius + thickness;
    ahead_of_side(angle, if toward_material { outside } else { radius }, radius + k_factor * thickness, outside)
}

/// The slit that parts two flanges at an inside corner of a panel (#11903): where two straight
/// edges of a panel's region (`outer` less `holes`) meet at `corner`, running from it to `a` and to `b`, and the panel's
/// material does not fill the angle between them (a corner of a hole, or one the outline turns
/// in at). Laid flat beside their edges, flanges on both would run into each other there. The
/// slit runs from the corner into the panel along the corner's bisector, `gap` wide and as much
/// wider as takes up `spread` (how much further toward the other each flange reaches than the
/// slit's side carried on across its bend: see [`corner_spread`]) at the cosine of half the
/// corner's angle, so that the two are `gap` apart where they come closest, folded or laid flat.
/// It reaches `depth` square to either edge, and starts in the
/// corner's opening far enough out (half its width over the tangent of half the angle, and `gap`
/// more) that its end there stays clear of both edges: beside each edge's end lies only the slit's
/// side. Its four corners, in turn round it.
///
/// `None` where the edges make no corner (they run on in one line), the material fills the
/// angle (a corner of the outline, closed another way), whether it does cannot be decided, or a
/// width is not a finite positive length or the depth is not finite and nonnegative.
#[must_use]
pub fn inside_corner_slit(outer: &Loop2, holes: &[Loop2], corner: Vec2, a: Vec2, b: Vec2, gap: f64, spread: f64, depth: f64) -> Option<[Vec2; 4]> {
    if !(gap > 0.0 && gap.is_finite() && depth >= 0.0 && depth.is_finite() && spread.is_finite()) {
        return None;
    }
    let (u, w) = ((a - corner).normalized()?, (b - corner).normalized()?);
    if u.cross(w).abs() <= IN_LINE {
        return None;
    }
    let between = (u + w).normalized()?;
    // A point just inside the angle, a millionth of the shorter edge in from the corner.
    let probe = corner + between * ((a - corner).len().min((b - corner).len()) * 1e-6);
    let held = loop_holds(outer, probe)? && !holes.iter().map(|h| loop_holds(h, probe)).collect::<Option<Vec<bool>>>()?.contains(&true);
    if held {
        return None;
    }
    let into = between * -1.0;
    let (sin, cos) = ((u - w).len() / 2.0, (u + w).len() / 2.0);
    let sin = sin.max(MIN_HALF_SINE);
    let wide = gap + 2.0 * spread.max(0.0) * cos;
    // Zero inward bend depth still needs the gap-length cut: the unfolded flanges
    // meet at this corner even when their bends lie wholly outside the panel.
    let long = depth / sin + gap;
    let clear = wide / 2.0 * cos / sin + gap;
    let side = into.perp() * (wide / 2.0);
    Some([corner - into * clear - side, corner + into * long - side, corner + into * long + side, corner - into * clear + side])
}

/// Where two walls standing round a panel's opening meet at one of its corners (#11903), and the
/// slit that parts them there. The walls bend from the panel along the lines `a` and `b` on it,
/// each its anchor on the panel and its bend, running the bend's length from the anchor's origin;
/// the lines end at one point, within `near`: the corner. The slit is [`inside_corner_slit`]'s, the
/// sheet's `gap` wide and wider by as much as either wall reaches past its side toward the other
/// ([`Bend::spread`], the sheet `t` thick with K-factor `k`), reaching the deeper setback and `t`
/// into the panel past the corner. The corner, the slit,
/// and for each line whether the corner lies at its end (else at its origin). `None` where the
/// lines share no end, or the panel's material fills the corner.
#[must_use]
pub fn opening_corner_slit(
    outer: &Loop2,
    holes: &[Loop2],
    a: (&Anchor, &Bend),
    b: (&Anchor, &Bend),
    t: f64,
    k: f64,
    gap: f64,
    near: f64,
) -> Option<(Vec2, [Vec2; 4], bool, bool)> {
    // Each line's two ends, with its other end and whether it is the line's end.
    let ends = |(an, bend): (&Anchor, &Bend)| {
        let far = an.origin + an.dir * bend.length;
        [(an.origin, far, false), (far, an.origin, true)]
    };
    let (corner, far_a, end_a, far_b, end_b) = ends(a)
        .into_iter()
        .find_map(|(ca, fa, ea)| ends(b).into_iter().find(|(cb, ..)| ca.dist(*cb) <= near).map(|(_, fb, eb)| (ca, fa, ea, fb, eb)))?;
    let spread = a.1.spread(t, k).max(b.1.spread(t, k));
    let depth = a.1.setback(t).max(b.1.setback(t)) + t;
    let slit = inside_corner_slit(outer, holes, corner, far_a, far_b, gap, spread, depth)?;
    Some((corner, slit, end_a, end_b))
}

/// A corner of a panel's opening where two walls standing round it stand apart (#11903), as
/// [`opening_corner_apart`] finds it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApartCorner {
    /// The point where the walls' lines on the panel cross.
    pub corner: Vec2,
    /// The slit that parts the walls there, [`opening_corner_slit`]'s at the corner.
    pub slit: [Vec2; 4],
    /// For each line, whether the corner lies past its end (else before its origin).
    pub at_end: (bool, bool),
    /// How far short of the corner each line stops.
    pub short: (f64, f64),
    /// The square of the panel between the walls' ends, past both lines, that goes with the slit:
    /// its corners in turn, from the corner.
    pub square: [Vec2; 4],
}

/// Where two walls standing round a panel's opening stand apart at one of its corners (#11903).
/// The walls bend from the panel along the lines `a` and `b` on it, as for
/// [`opening_corner_slit`], and each stops short of the point where the lines cross by more than
/// `near` and no more than the sheet's thickness `t` (and `near`): each wall ends on the other's
/// inner face, and the panel's material fills the square between their ends, past both lines.
/// The walls' ends close the square: the panel's edges run from each line's end straight to the
/// square's far corner (an edge split at vertices of its loop being one edge, [`edge_through`]),
/// and past them lies the opening. Laid flat in the opening, the walls would
/// both take the opening's corner, as walls that meet there would: that point is the corner, the
/// square goes, and the slit is the one walls meeting there are parted by. `None` where the lines
/// are parallel, cross on either one, stop further short, the panel's material does not fill the
/// square, or the walls' ends don't close it (walls standing back from a corner of the panel's
/// outline, the panel's material running on past the square; or a corner at which the walls'
/// ends, square to their lines, meet past the square).
#[must_use]
pub fn opening_corner_apart(
    outer: &Loop2,
    holes: &[Loop2],
    a: (&Anchor, &Bend),
    b: (&Anchor, &Bend),
    t: f64,
    k: f64,
    gap: f64,
    near: f64,
) -> Option<ApartCorner> {
    let ((an_a, bend_a), (an_b, bend_b)) = (a, b);
    let den = an_a.dir.cross(an_b.dir);
    if den.abs() <= IN_LINE {
        return None;
    }
    let from = an_b.origin - an_a.origin;
    // How far along each line the other crosses it.
    let (s, u) = (from.cross(an_b.dir) / den, from.cross(an_a.dir) / den);
    let corner = an_a.origin + an_a.dir * s;
    // Each line's end next to the corner, its other end, whether the corner lies past its end, and
    // how far short of the corner it stops.
    let ends = |(an, bend): (&Anchor, &Bend), at: f64| {
        let far = an.origin + an.dir * bend.length;
        if at < 0.0 { (an.origin, far, false, -at) } else { (far, an.origin, true, at - bend.length) }
    };
    let (next_a, far_a, end_a, short_a) = ends(a, s);
    let (next_b, far_b, end_b, short_b) = ends(b, u);
    if ![short_a, short_b].iter().all(|short| *short > near && *short <= t + near) {
        return None;
    }
    let square = [corner, next_a, next_a + (next_b - corner), next_b];
    let middle = corner.lerp(square[2], 0.5);
    let held = loop_holds(outer, middle)? && !holes.iter().map(|h| loop_holds(h, middle)).collect::<Option<Vec<bool>>>()?.contains(&true);
    if !held {
        return None;
    }
    // Each wall's end, an edge of the panel from its line's end to the square's far corner.
    let closes =
        |end: Vec2| edge_through(outer, holes, end, square[2], near).is_some_and(|[from, to]| from.dist(end) <= near && to.dist(square[2]) <= near);
    if !(closes(next_a) && closes(next_b)) {
        return None;
    }
    // The slit, as the panel leaves the corner once the square has gone.
    let mut without = holes.to_vec();
    without.push(Loop2::polygon(&square).ccw());
    let spread = bend_a.spread(t, k).max(bend_b.spread(t, k));
    let depth = bend_a.setback(t).max(bend_b.setback(t)) + t;
    let slit = inside_corner_slit(outer, &without, corner, far_a, far_b, gap, spread, depth)?;
    Some(ApartCorner { corner, slit, at_end: (end_a, end_b), short: (short_a, short_b), square })
}

/// What a wall standing apart at an opening's corner (see [`opening_corner_apart`]) takes on to
/// run to the corner, as walls meeting there do: the strip on its anchor's material side (`side`,
/// 1 on the left) from the anchor's origin back `short` toward the corner, or from its end (at
/// `length` along it, `at_end`) on as far, reaching out from the anchor as far as the wall's
/// outline `outer` does and no further. Cut on the corner's diagonal ([`wall_beyond_slit`]), the
/// strip leaves the wall what its bend needs to run on to the slit's side, within the wall's
/// height. `None` for an outline that reaches nowhere past the anchor, or no strip.
#[must_use]
pub fn wall_to_corner(outer: &Loop2, origin: Vec2, dir: Vec2, side: f64, length: f64, short: f64, at_end: bool) -> Option<[Vec2; 4]> {
    let (from, to) = if at_end { (length, length + short) } else { (-short, 0.0) };
    let up = (dir.perp() * side).normalized()?;
    let reach = outer.segs.iter().flat_map(|s| super::layout::extremes(s, &[up])).map(|p| (p - origin).dot(up)).fold(f64::NEG_INFINITY, f64::max);
    let (p, q) = (origin + dir * from, origin + dir * to);
    (reach > 0.0 && reach.is_finite() && short > 0.0).then(|| [p, q, q + up * reach, p + up * reach])
}

/// Where the side of the slit `slit` (its corners as [`inside_corner_slit`] gives them) that
/// faces a wall crosses the line along which the wall bends from the slit panel, and how far along
/// that line the side runs for each mm out past it, as the wall lies unfolded about the bend's
/// sharp (#11903): a wall standing on that line, its end at the slit's corner, ends on that side
/// carried on across its bend. The line runs through `origin` along the unit `dir`, the slit
/// panel's material on its `side` (1 on the left), and the slit's corner lies at its end
/// (`at_end`, the wall's material behind it along the line) or at its origin (ahead). The length
/// along the line from `origin`, and the slant. `None` where the slit's sides run along the line
/// or meet it nowhere.
#[must_use]
pub fn slit_side_across(slit: &[Vec2; 4], origin: Vec2, dir: Vec2, side: f64, at_end: bool) -> Option<(f64, f64)> {
    let [p0, p1, p2, p3] = *slit;
    // Each long side, from the corner's opening into the panel, and where it crosses the line.
    let cross = |from: Vec2, to: Vec2| -> Option<(f64, Vec2)> {
        let v = (to - from).normalized()?;
        let den = dir.cross(v);
        if den.abs() <= IN_LINE {
            return None;
        }
        Some(((from - origin).cross(v) / den, v))
    };
    let (a, b) = (cross(p0, p1)?, cross(p3, p2)?);
    let (along, v) = if (a.0 < b.0) == at_end { a } else { b };
    // Past the line the side runs on out of the panel: away from its material.
    let (u, out) = (v * -1.0, dir.perp() * -side);
    let away = u.dot(out);
    if away <= IN_LINE {
        return None;
    }
    Some((along, u.dot(dir) / away))
}

/// What a wall standing at a slit's corner gives up (#11903): the side, toward the corner, of the
/// line through the point `along` its anchor (from `origin` along the unit `dir`) that runs into
/// the wall's material (on the anchor's `side`, 1 on the left) `slant` along for each unit out, as
/// [`slit_side_across`] gives them for the slit's side facing the wall. The corner lies at the
/// anchor's end (`at_end`) or at its origin. A quad reaching past the wall's outline `outer` every
/// way; `None` for an outline with no extent or a line with no way.
#[must_use]
pub fn wall_beyond_slit(outer: &Loop2, origin: Vec2, dir: Vec2, side: f64, along: f64, slant: f64, at_end: bool) -> Option<[Vec2; 4]> {
    let from = origin + dir * along;
    let m = dir * slant + dir.perp() * side;
    let toward = if at_end { 1.0 } else { -1.0 };
    let across = if side * toward < 0.0 { m.perp() } else { m.perp() * -1.0 };
    let b = super::layout::loop_box(outer);
    // Every point of the outline lies within this of `from`; `m` and `across` are at least 1 long.
    let reach = (b.max - b.min).len() + (from - b.min).len() + 1.0;
    (reach.is_finite() && m.len() >= 1.0)
        .then(|| [from - m * reach, from + m * reach, from + m * reach + across * reach, from - m * reach + across * reach])
}

/// The straight stretch of a panel's outline `outer` or its `holes` that the edge from `a` to `b` is part of
/// once a slit has shortened it (see [`inside_corner_slit`]): the line segment lying along the
/// edge's line through its middle, its ends returned as they run from `a`'s way to `b`'s. `None`
/// where no segment runs there.
#[must_use]
pub fn stretch_through(outer: &Loop2, holes: &[Loop2], a: Vec2, b: Vec2) -> Option<[Vec2; 2]> {
    let d = (b - a).normalized()?;
    let mid = a.lerp(b, 0.5);
    let near = (b - a).len() * 1e-9 + 1e-12;
    std::iter::once(outer).chain(holes).flat_map(|l| &l.segs).find_map(|s| {
        let Seg2::Line { a: x, b: y } = *s else { return None };
        let w = (y - x).normalized()?;
        let on = w.cross(d).abs() <= IN_LINE && d.cross(mid - x).abs() <= near && (mid - x).dot(w) > near && (y - mid).dot(w) > near;
        on.then(|| if w.dot(d) > 0.0 { [x, y] } else { [y, x] })
    })
}

/// The stretches of a straight edge `len` long that `taken` leaves free, each `(from, to)` along it:
/// the bends standing on the edge, each with whether its two ends were set back from the edge's.
/// A rest counts only beside an end that was, and only where it is longer than `least`, the width a
/// bend relief takes beside the bend: a shorter one has no material to bend. Any other rest (at a
/// corner another bend closes) is no edge of its own. In order along the edge.
#[must_use]
pub fn free_stretches(len: f64, taken: &[((f64, f64), (bool, bool))], least: f64) -> Vec<(f64, f64)> {
    let mut taken: Vec<_> = taken.iter().filter(|((lo, hi), _)| hi > lo && *hi > 0.0 && *lo < len).copied().collect();
    taken.sort_by(|a, b| a.0.0.total_cmp(&b.0.0));
    let mut free = Vec::new();
    // Where the bends so far end, and whether the one that ends there was set back.
    let (mut covered, mut set_back) = (0.0_f64, false);
    for ((lo, hi), (start, end)) in taken {
        if lo - covered > least && (start || set_back) {
            free.push((covered, lo));
        }
        if hi > covered {
            (covered, set_back) = (hi, end);
        }
    }
    if len - covered > least && set_back {
        free.push((covered, len));
    }
    free
}

/// The straight edge of a panel's outline `outer` or one of its `holes` that runs along the line
/// from `a` to `b`, over some of the way between them: the lines of one loop lying on that line,
/// within `near`, joined where one runs on from where another ends, so that a straight edge split
/// at vertices of its loop (an edge of the part split there) is one edge, wherever it is split.
/// Its ends as they run from `a`'s way to `b`'s. `None` where no line of a loop runs along the
/// way.
fn edge_through(outer: &Loop2, holes: &[Loop2], a: Vec2, b: Vec2, near: f64) -> Option<[Vec2; 2]> {
    let d = (b - a).normalized()?;
    let (along, length) = (|p: Vec2| (p - a).dot(d), (b - a).dot(d));
    std::iter::once(outer).chain(holes).find_map(|l| {
        // The loop's lines on the line, each from its end nearer `a`'s way.
        let lines: Vec<[Vec2; 2]> = l
            .segs
            .iter()
            .filter_map(|s| match *s {
                Seg2::Line { a: p, b: q } if d.cross(p - a).abs() <= near && d.cross(q - a).abs() <= near => {
                    Some(if along(p) <= along(q) { [p, q] } else { [q, p] })
                }
                _ => None,
            })
            .collect();
        // From the line that runs furthest along the way, however short: pieces of an edge split
        // anywhere, each shorter than `near`, are still found.
        let over = |[p, q]: &[Vec2; 2]| along(*q).min(length) - along(*p).max(0.0);
        let [mut from, mut to] = *lines.iter().filter(|l| over(l) > 0.0).max_by(|l, m| over(l).total_cmp(&over(m)))?;
        // Each step runs one end on, to another line's further end, so the lines run out.
        loop {
            if let Some([_, q]) = lines.iter().find(|[p, q]| p.dist(to) <= near && along(*q) > along(to)) {
                to = *q;
            } else if let Some([p, _]) = lines.iter().find(|[p, q]| q.dist(from) <= near && along(*p) < along(from)) {
                from = *p;
            } else {
                return Some([from, to]);
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
        Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]).ccw()
    }

    #[test]
    fn what_set_back_bends_leave_of_an_edge_is_free_where_it_is_longer_than_a_relief() {
        let (kept, closed) = ((true, true), (false, false));
        let free = |taken: &[((f64, f64), (bool, bool))]| free_stretches(200.0, taken, 2.0);
        assert_eq!(free(&[((0.0, 40.0), kept)]), [(40.0, 200.0)]);
        assert_eq!(free(&[((160.0, 200.0), kept)]), [(0.0, 160.0)]);
        // In either order, and between two.
        assert_eq!(free(&[((150.0, 200.0), kept), ((0.0, 40.0), kept)]), [(40.0, 150.0)]);
        assert_eq!(free(&[((80.0, 120.0), kept)]), [(0.0, 80.0), (120.0, 200.0)]);
        // A rest the relief takes, and one beside an end that was not set back, are no edges.
        assert!(free(&[((0.0, 198.5), kept)]).is_empty());
        assert!(free(&[((3.0, 197.0), closed)]).is_empty());
        assert!(free(&[]).is_empty());
    }

    /// A flange 30 long along its anchor (its chart's x) and 20 out from it (its chart's y),
    /// laid in the flat with its anchor's start at (0, 5), so the flange lies out toward +y from
    /// y = 5.
    fn flange() -> (Anchor, Loop2, Rigid2) {
        let ends = Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::new(1.0, 0.0) };
        let place = Rigid2::shifted(Vec2::new(0.0, 5.0));
        (ends, rect(0.0, 0.0, 30.0, 20.0), place)
    }

    #[test]
    fn a_tear_slit_runs_from_inside_the_panel_that_runs_on_to_the_ending_panels_far_edge() {
        let (ends, outline, place) = flange();
        // The zone's end at x = 30 (the anchor's length): from the base's tangent line at y = 0
        // up to the flange's tangent line at y = 5, 2 deep into the base.
        let s = tear_slit(Vec2::new(30.0, 0.0), Vec2::new(30.0, 5.0), 2.0, &ends, 30.0, &outline, &place).unwrap();
        // The flange's corners on x = 30 are (30, 0) and (30, 20), placed at y = 5 and y = 25.
        assert_eq!(s, [Vec2::new(30.0, -2.0), Vec2::new(30.0, 25.0)]);
        // At the anchor's start, the corners on x = 0.
        let s = tear_slit(Vec2::new(0.0, 0.0), Vec2::new(0.0, 5.0), 1.5, &ends, 0.0, &outline, &place).unwrap();
        assert_eq!(s, [Vec2::new(0.0, -1.5), Vec2::new(0.0, 25.0)]);
    }

    #[test]
    fn a_tear_slit_is_as_the_application_cut_it() {
        // Off the axes: the same sums, in the order the application made them.
        let (ends, outline, _) = flange();
        let place = Rigid2::along_unit(Vec2::new(0.6, 0.8), Vec2::new(1.25, -3.5));
        let (from, to, depth, at) = (Vec2::new(17.0, -9.0), Vec2::new(14.0, -5.0), 0.75, 30.0);
        let n = (to - from).normalized().unwrap();
        let reach = [Vec2::new(30.0, 0.0), Vec2::new(30.0, 20.0)].map(|v| place.point(v).dot(n)).into_iter().reduce(f64::max).unwrap();
        let along = from.dot(n);
        let want = [from - n * depth, from + n * (reach - along)];
        let got = tear_slit(from, to, depth, &ends, at, &outline, &place).unwrap();
        assert_eq!(got, want, "bit for bit");
    }

    #[test]
    fn no_tear_slit_without_a_way_or_a_reach() {
        let (ends, outline, place) = flange();
        let p = Vec2::new(30.0, 0.0);
        assert_eq!(tear_slit(p, p, 2.0, &ends, 30.0, &outline, &place), None, "from and to one point");
        // No corner on the line at 12 along the anchor.
        assert_eq!(tear_slit(p, Vec2::new(30.0, 5.0), 2.0, &ends, 12.0, &outline, &place), None, "no corner on the line");
        // The flange lies behind `from`: nothing reaches past it.
        assert_eq!(tear_slit(Vec2::new(30.0, 40.0), Vec2::new(30.0, 45.0), 2.0, &ends, 30.0, &outline, &place), None, "nothing past from");
        assert_eq!(tear_slit(Vec2::new(30.0, f64::NAN), Vec2::new(30.0, 5.0), 2.0, &ends, 30.0, &outline, &place), None, "not finite");
    }

    /// A 50 x 50 plate with a 10 x 10 hole at (0, 0) … (10, 10).
    fn holed() -> (Loop2, Vec<Loop2>) {
        (rect(-20.0, -20.0, 30.0, 30.0), vec![rect(0.0, 0.0, 10.0, 10.0)])
    }

    /// The slit's width (the distance between its long sides), how far it reaches each way along
    /// the corner's bisector from `corner` (`into` the plate and back out into the opening), and
    /// whether its middle line is the bisector.
    fn measure(s: [Vec2; 4], corner: Vec2, into: Vec2) -> (f64, f64, f64, bool) {
        let along = |p: Vec2| (p - corner).dot(into);
        let across = |p: Vec2| (p - corner).cross(into);
        let width = s.iter().map(|p| across(*p)).fold(f64::NEG_INFINITY, f64::max) - s.iter().map(|p| across(*p)).fold(f64::INFINITY, f64::min);
        let deepest = s.iter().map(|p| along(*p)).fold(f64::NEG_INFINITY, f64::max);
        let backest = -s.iter().map(|p| along(*p)).fold(f64::INFINITY, f64::min);
        let centred = (s.iter().map(|p| across(*p)).sum::<f64>()).abs() < 1e-9;
        (width, deepest, backest, centred)
    }

    #[test]
    fn an_inside_corner_is_slit_on_its_bisector_the_gap_and_the_spread_wide() {
        let (outer, holes) = holed();
        let corner = Vec2::ZERO;
        let into = Vec2::new(-1.0, -1.0).normalized().unwrap();
        let half = std::f64::consts::FRAC_1_SQRT_2;
        // The gap 1 wide, 3 deep square to either edge: 3 / sin 45° along the bisector, and the
        // gap further; it starts half its width over tan 45° and the gap out in the hole.
        let s = inside_corner_slit(&outer, &holes, corner, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), 1.0, 0.0, 3.0).unwrap();
        let (width, deep, back, centred) = measure(s, corner, into);
        assert!((width - 1.0).abs() < 1e-12 && (deep - (3.0 / half + 1.0)).abs() < 1e-12 && (back - 1.5).abs() < 1e-12 && centred, "{s:?}");
        // A spread of 2 at each flange widens it by 2 × 2 × cos 45°.
        let s = inside_corner_slit(&outer, &holes, corner, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), 1.0, 2.0, 3.0).unwrap();
        let (width, ..) = measure(s, corner, into);
        assert!((width - (1.0 + 4.0 * half)).abs() < 1e-12, "{width}");
        // The edges' order does not matter.
        let t = inside_corner_slit(&outer, &holes, corner, Vec2::new(0.0, 10.0), Vec2::new(10.0, 0.0), 1.0, 2.0, 3.0).unwrap();
        assert_eq!(measure(t, corner, into), measure(s, corner, into));
    }

    #[test]
    fn no_slit_where_the_material_fills_the_corner_or_the_edges_run_on() {
        let (outer, holes) = holed();
        // The plate's own corner: its material fills the angle.
        let c = Vec2::new(-20.0, -20.0);
        assert_eq!(inside_corner_slit(&outer, &holes, c, Vec2::new(30.0, -20.0), Vec2::new(-20.0, 30.0), 1.0, 0.0, 3.0), None);
        // Edges in one line.
        assert_eq!(inside_corner_slit(&outer, &holes, Vec2::new(5.0, 0.0), Vec2::new(10.0, 0.0), Vec2::ZERO, 1.0, 0.0, 3.0), None);
        // No width or depth.
        assert_eq!(inside_corner_slit(&outer, &holes, Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), 0.0, 0.0, 3.0), None);
        assert_eq!(inside_corner_slit(&outer, &holes, Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), 1.0, 0.0, f64::NAN), None);
    }

    #[test]
    fn two_walls_whose_lines_end_at_a_corner_of_the_hole_are_parted_by_its_slit() {
        use super::super::{Datum, Relief, Tail, ZoneEnds};
        let (outer, holes) = holed();
        let bend = |length: f64| Bend {
            angle: std::f64::consts::FRAC_PI_2,
            radius: 1.0,
            toward_material: false,
            datum: Datum::Sharp,
            length,
            ends: ZoneEnds { near: (0.0, length), far: (0.0, length) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        let (b10, (t, k, gap)) = (bend(10.0), (1.0, 0.44, 0.5));
        // The hole's corner at (0, 0): one wall's line along its bottom edge from it, the other's
        // along its left edge, run down to it, so the corner is at that line's end.
        let bottom = Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X };
        let left = Anchor { panel: 0, origin: Vec2::new(0.0, 10.0), dir: Vec2::new(0.0, -1.0) };
        let (corner, slit, end_a, end_b) = opening_corner_slit(&outer, &holes, (&bottom, &b10), (&left, &b10), t, k, gap, 1e-9).unwrap();
        assert!(corner.dist(Vec2::ZERO) < 1e-12 && !end_a && end_b, "{corner:?} {end_a} {end_b}");
        // The slit is as wide as the bends ask for: a bend away from the material, R 1 and T 1,
        // gets (2^⅔ − 1)^1.5 = 0.450 past its side folded, more than its BA − 2 = 0.261 laid flat.
        let spread = (2.0_f64.det_powf(2.0 / 3.0) - 1.0).det_powf(1.5);
        assert!((spread - 0.450_197).abs() < 1e-6 && (b10.spread(t, k) - spread).abs() < 1e-12, "{spread}, {}", b10.spread(t, k));
        let spread = b10.spread(t, k);
        let want =
            inside_corner_slit(&outer, &holes, Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), gap, spread, b10.setback(t) + t).unwrap();
        assert_eq!(slit, want);
        // Lines that end apart, or at a corner the plate's material fills, have none.
        let apart = Anchor { panel: 0, origin: Vec2::new(0.0, 12.0), dir: Vec2::new(0.0, -1.0) };
        assert_eq!(opening_corner_slit(&outer, &holes, (&bottom, &b10), (&apart, &b10), t, k, gap, 1e-9), None);
        let outside = (
            Anchor { panel: 0, origin: Vec2::new(-20.0, -20.0), dir: Vec2::X },
            Anchor { panel: 0, origin: Vec2::new(-20.0, -10.0), dir: Vec2::new(0.0, -1.0) },
        );
        assert_eq!(opening_corner_slit(&outer, &holes, (&outside.0, &b10), (&outside.1, &b10), t, k, gap, 1e-9), None);
    }

    #[test]
    fn two_walls_standing_apart_at_a_corner_of_the_hole_give_up_the_square_between_them_and_are_parted_by_its_slit() {
        use super::super::{Datum, Relief, Tail, ZoneEnds};
        let bend = |length: f64| Bend {
            angle: std::f64::consts::FRAC_PI_2,
            radius: 1.0,
            toward_material: false,
            datum: Datum::Sharp,
            length,
            ends: ZoneEnds { near: (0.0, length), far: (0.0, length) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        let (b9, (t, k, gap)) = (bend(9.0), (1.0, 0.44, 0.5));
        // The 50 x 50 plate with a 9 x 9 opening at (1, 1) … (10, 10), and the walls' feet beside
        // it, 1 thick: one along its bottom edge from x = 1, one along its left edge down to
        // y = 1. The plate's square (0, 0) … (1, 1) stays between their ends, and the hole runs
        // round it.
        let outer = rect(-20.0, -20.0, 30.0, 30.0);
        let hole = Loop2::polygon(&[
            Vec2::new(1.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
            Vec2::new(0.0, 1.0),
            Vec2::new(1.0, 1.0),
        ])
        .ccw();
        let holes = vec![hole];
        // The walls bend on their feet's far sides: y = 0 from (1, 0) toward +x, and x = 0 from
        // (0, 10) down to (0, 1). Each stops 1 (t) short of where the lines cross, (0, 0).
        let bottom = Anchor { panel: 0, origin: Vec2::new(1.0, 0.0), dir: Vec2::X };
        let left = Anchor { panel: 0, origin: Vec2::new(0.0, 10.0), dir: Vec2::new(0.0, -1.0) };
        assert_eq!(opening_corner_slit(&outer, &holes, (&bottom, &b9), (&left, &b9), t, k, gap, 1e-9), None, "their lines share no end");
        let found = opening_corner_apart(&outer, &holes, (&bottom, &b9), (&left, &b9), t, k, gap, 1e-9).unwrap();
        // The corner is where the lines cross: before the bottom line's origin, past the left's end.
        assert!(found.corner.dist(Vec2::ZERO) < 1e-12 && found.at_end == (false, true), "{found:?}");
        let square = [Vec2::ZERO, Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
        assert!(found.square.iter().zip(square).all(|(p, q)| p.dist(q) < 1e-12), "{:?}", found.square);
        // The slit is the one walls meeting at a corner of a plain hole there are parted by:
        // the hole's own corner once the square has gone.
        let (plain, plain_holes) = holed();
        let spread = b9.spread(t, k);
        let want =
            inside_corner_slit(&plain, &plain_holes, Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), gap, spread, b9.setback(t) + t).unwrap();
        assert!(found.slit.iter().zip(want).all(|(p, q)| p.dist(q) < 1e-12), "{:?} vs {want:?}", found.slit);
        // The lines the other way round find the same corner, its ends swapped.
        let back = opening_corner_apart(&outer, &holes, (&left, &b9), (&bottom, &b9), t, k, gap, 1e-9).unwrap();
        assert!(back.corner.dist(Vec2::ZERO) < 1e-12 && back.at_end == (true, false), "{back:?}");
        // The walls' ends' edges split at their middles, as edges of the part split there would
        // be, or elsewhere along them, or into halves shorter than `near` (0.6, the ends 1 long
        // and 1 short of the crossing, within (near, t + near]): the same corner. An end that
        // bends where it is split doesn't close the square.
        let split = |cut: [Vec2; 2], near: f64| {
            let hole = Loop2::polygon(&[
                Vec2::new(1.0, 0.0),
                Vec2::new(10.0, 0.0),
                Vec2::new(10.0, 10.0),
                Vec2::new(0.0, 10.0),
                Vec2::new(0.0, 1.0),
                cut[0],
                Vec2::new(1.0, 1.0),
                cut[1],
            ]);
            opening_corner_apart(&outer, &[hole.ccw()], (&bottom, &b9), (&left, &b9), t, k, gap, near)
        };
        assert_eq!(split([Vec2::new(0.5, 1.0), Vec2::new(1.0, 0.5)], 1e-9), Some(found), "split at their middles");
        assert_eq!(split([Vec2::new(0.25, 1.0), Vec2::new(1.0, 1.0 / 3.0)], 1e-9), Some(found), "split off their middles");
        assert_eq!(split([Vec2::new(0.5, 1.0), Vec2::new(1.0, 0.5)], 0.6), Some(found), "split into halves shorter than near");
        assert_eq!(split([Vec2::new(0.5, 1.1), Vec2::new(1.0, 0.5)], 1e-9), None, "bent where split");
        // Lines that stop further short than t, or meet the other on it, or run parallel, have none.
        assert_eq!(opening_corner_apart(&outer, &holes, (&bottom, &b9), (&left, &bend(8.0)), t, k, gap, 1e-9), None, "2 short");
        let across = Anchor { panel: 0, origin: Vec2::new(5.0, 10.0), dir: Vec2::new(0.0, -1.0) };
        assert_eq!(opening_corner_apart(&outer, &holes, (&bottom, &b9), (&across, &b9), t, k, gap, 1e-9), None, "on the bottom line");
        let top = Anchor { panel: 0, origin: Vec2::new(1.0, 10.0), dir: Vec2::X };
        assert_eq!(opening_corner_apart(&outer, &holes, (&bottom, &b9), (&top, &b9), t, k, gap, 1e-9), None, "parallel");
        // The same lines on a plain hole, each 1 short of its corner: no material between their
        // ends to give up.
        assert_eq!(opening_corner_apart(&plain, &plain_holes, (&bottom, &b9), (&left, &b9), t, k, gap, 1e-9), None, "the hole's corner");
        // Walls standing on the plate's outline, back from its corner: their feet along the
        // bottom edge from x = -18 and the left edge down to y = -18, 1 thick, bending on their
        // inner sides y = -19 and x = -19, each 1 short of where they cross. The square between
        // their ends is the plate's, but the plate runs on past it: no opening there.
        let notched = Loop2::polygon(&[
            Vec2::new(-20.0, -20.0),
            Vec2::new(-18.0, -20.0),
            Vec2::new(-18.0, -19.0),
            Vec2::new(30.0, -19.0),
            Vec2::new(30.0, 30.0),
            Vec2::new(-19.0, 30.0),
            Vec2::new(-19.0, -18.0),
            Vec2::new(-20.0, -18.0),
        ])
        .ccw();
        let b48 = bend(48.0);
        let along = Anchor { panel: 0, origin: Vec2::new(-18.0, -19.0), dir: Vec2::X };
        let down = Anchor { panel: 0, origin: Vec2::new(-19.0, 30.0), dir: Vec2::new(0.0, -1.0) };
        assert_eq!(opening_corner_apart(&notched, &[], (&along, &b48), (&down, &b48), t, k, gap, 1e-9), None, "the outline's corner");
        // Walls on the outline's straight edges beside its corner rounded 1: the round holds the
        // square's middle, but the walls' ends don't close it.
        let round = Loop2 {
            segs: vec![
                Seg2::Line { a: Vec2::new(-19.0, -20.0), b: Vec2::new(30.0, -20.0) },
                Seg2::Line { a: Vec2::new(30.0, -20.0), b: Vec2::new(30.0, 30.0) },
                Seg2::Line { a: Vec2::new(30.0, 30.0), b: Vec2::new(-20.0, 30.0) },
                Seg2::Line { a: Vec2::new(-20.0, 30.0), b: Vec2::new(-20.0, -19.0) },
                Seg2::Arc { center: Vec2::new(-19.0, -19.0), radius: 1.0, start: std::f64::consts::PI, sweep: std::f64::consts::FRAC_PI_2 },
            ],
        };
        let b49 = bend(49.0);
        let along = Anchor { panel: 0, origin: Vec2::new(-19.0, -20.0), dir: Vec2::X };
        let down = Anchor { panel: 0, origin: Vec2::new(-20.0, 30.0), dir: Vec2::new(0.0, -1.0) };
        assert_eq!(opening_corner_apart(&round, &[], (&along, &b49), (&down, &b49), t, k, gap, 1e-9), None, "the outline's rounded corner");
    }

    #[test]
    fn a_wall_standing_apart_runs_on_to_the_corner_on_its_material_side() {
        // A wall 30 long and 20 high on the anchor y = 0 from (0, 0) toward +x, its material
        // above (side 1), stopping 0.8 short of the corner.
        let wall = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 20.0), Vec2::new(0.0, 20.0)]);
        let tall = |q: [Vec2; 4]| {
            (q[2].y - 20.0).abs() < 1e-12 && (q[3].y - 20.0).abs() < 1e-12 && (q[2].x - q[1].x).abs() < 1e-12 && (q[3].x - q[0].x).abs() < 1e-12
        };
        // The corner before the anchor's origin: the strip from x = -0.8 to 0, as high as the wall.
        let q = wall_to_corner(&wall, Vec2::ZERO, Vec2::X, 1.0, 30.0, 0.8, false).unwrap();
        assert!(q[0].dist(Vec2::new(-0.8, 0.0)) < 1e-12 && q[1].dist(Vec2::ZERO) < 1e-12 && tall(q), "{q:?}");
        // Past its end: from x = 30 to 30.8.
        let q = wall_to_corner(&wall, Vec2::ZERO, Vec2::X, 1.0, 30.0, 0.8, true).unwrap();
        assert!(q[0].dist(Vec2::new(30.0, 0.0)) < 1e-12 && q[1].dist(Vec2::new(30.8, 0.0)) < 1e-12 && tall(q), "{q:?}");
        // The same anchor run the other way, the material on its right (side -1): still up.
        let q = wall_to_corner(&wall, Vec2::new(30.0, 0.0), Vec2::new(-1.0, 0.0), -1.0, 30.0, 0.8, true).unwrap();
        assert!(q[0].dist(Vec2::ZERO) < 1e-12 && q[1].dist(Vec2::new(-0.8, 0.0)) < 1e-12 && tall(q), "{q:?}");
        // A wall 2 high: the strip is 2 high, so the cut on the corner's diagonal leaves nothing of
        // it above the wall.
        let low = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 2.0), Vec2::new(0.0, 2.0)]);
        let q = wall_to_corner(&low, Vec2::ZERO, Vec2::X, 1.0, 30.0, 1.0, true).unwrap();
        assert!(
            q[0].dist(Vec2::new(30.0, 0.0)) < 1e-12 && q[2].dist(Vec2::new(31.0, 2.0)) < 1e-12 && q[3].dist(Vec2::new(30.0, 2.0)) < 1e-12,
            "{q:?}"
        );
        // No way short, or no wall on the material side: no strip.
        assert_eq!(wall_to_corner(&wall, Vec2::ZERO, Vec2::X, -1.0, 30.0, 0.8, false), None);
        assert_eq!(wall_to_corner(&wall, Vec2::ZERO, Vec2::X, 1.0, 30.0, 0.0, false), None);
        assert_eq!(wall_to_corner(&Loop2 { segs: Vec::new() }, Vec2::ZERO, Vec2::X, 1.0, 30.0, 0.8, false), None);
    }

    #[test]
    fn a_walls_end_runs_on_from_the_slits_side_facing_it() {
        let (outer, holes) = holed();
        // The hole's corner at (0, 0); the wall along its bottom edge bends on the line y = 0
        // from (0, 0) toward +x, the plate's material below it (on its right: side -1), and the
        // wall's along its left edge on x = 0 toward +y, the plate on its left (side 1).
        let s = inside_corner_slit(&outer, &holes, Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), 1.0, 0.0, 3.0).unwrap();
        let (along, slant) = slit_side_across(&s, Vec2::ZERO, Vec2::new(1.0, 0.0), -1.0, false).unwrap();
        // The side facing it crosses y = 0 at half the gap over sin 45°, and runs on out into the
        // hole at 45°, 1 along for each mm out.
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!((along - 0.5 / half).abs() < 1e-12 && (slant - 1.0).abs() < 1e-12, "{along} {slant}");
        let (along, slant) = slit_side_across(&s, Vec2::ZERO, Vec2::new(0.0, 1.0), 1.0, false).unwrap();
        assert!((along - 0.5 / half).abs() < 1e-12 && (slant - 1.0).abs() < 1e-12, "{along} {slant}");
        // The same line run the other way, its corner at its end (length 10): the side crosses
        // 0.5 / sin 45° before that end, and runs on back along the line.
        let (along, slant) = slit_side_across(&s, Vec2::new(10.0, 0.0), Vec2::new(-1.0, 0.0), 1.0, true).unwrap();
        assert!((along - (10.0 - 0.5 / half)).abs() < 1e-12 && (slant + 1.0).abs() < 1e-12, "{along} {slant}");
    }

    #[test]
    fn a_wall_gives_up_what_lies_toward_the_corner_past_the_slits_side() {
        // A wall 20 high on the anchor y = 0 from (0, 0) toward +x, 30 long, its material above
        // (side 1), its corner at the origin; the slit's side crosses the anchor 2 along and runs
        // on 1 along for each unit up (45°, away from the corner).
        let wall = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 20.0), Vec2::new(0.0, 20.0)]);
        let q = wall_beyond_slit(&wall, Vec2::ZERO, Vec2::X, 1.0, 2.0, 1.0, false).unwrap();
        // Two corners on the line y = x - 2, the other two on the corner's side of it (x - y < 2).
        let on = |p: Vec2| (p.x - p.y - 2.0).abs() < 1e-9;
        assert!(on(q[0]) && on(q[1]) && !on(q[2]) && q[2].x - q[2].y < 2.0 && q[3].x - q[3].y < 2.0, "{q:?}");
        // It reaches past the whole wall: each of the wall's corners on the corner's side of the
        // line lies inside it.
        let quad = Loop2::polygon(&q);
        assert!([Vec2::new(0.0, 0.0), Vec2::new(0.0, 20.0), Vec2::new(1.0, 0.5)].iter().all(|p| loop_holds(&quad, *p) == Some(true)), "{q:?}");
        // The same wall run the other way, its corner at the end: the side toward x = 0 still goes.
        let q = wall_beyond_slit(&wall, Vec2::new(30.0, 0.0), Vec2::new(-1.0, 0.0), -1.0, 28.0, -1.0, true).unwrap();
        assert!(on(q[0]) && on(q[1]) && q[2].x - q[2].y < 2.0 && q[3].x - q[3].y < 2.0, "{q:?}");
        assert_eq!(wall_beyond_slit(&Loop2 { segs: Vec::new() }, Vec2::ZERO, Vec2::X, 1.0, 2.0, 1.0, false), None);
    }

    #[test]
    fn an_edge_is_found_again_on_its_line_its_own_way() {
        let (outer, holes) = holed();
        // A stretch of the hole's bottom edge, (2, 0) … (8, 0): its whole segment, either way.
        assert_eq!(stretch_through(&outer, &holes, Vec2::new(2.0, 0.0), Vec2::new(8.0, 0.0)), Some([Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)]));
        assert_eq!(stretch_through(&outer, &holes, Vec2::new(8.0, 0.0), Vec2::new(2.0, 0.0)), Some([Vec2::new(10.0, 0.0), Vec2::new(0.0, 0.0)]));
        // The plate's top edge.
        assert_eq!(
            stretch_through(&outer, &holes, Vec2::new(30.0, 30.0), Vec2::new(-20.0, 30.0)),
            Some([Vec2::new(30.0, 30.0), Vec2::new(-20.0, 30.0)])
        );
        // No edge there.
        assert_eq!(stretch_through(&outer, &holes, Vec2::new(2.0, 1.0), Vec2::new(8.0, 1.0)), None);
    }
}

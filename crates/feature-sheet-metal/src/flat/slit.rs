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
//! | [`stretch_through`]    | `sheet_surface_features::slit_edge`               |
//!
//! Deviations: none (no upstream counterpart). No recursion.

use super::{Anchor, Rigid2};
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

/// The slit that parts two flanges at an inside corner of a panel (#11903): where two straight
/// edges of a panel's region (`outer` less `holes`) meet at `corner`, running from it to `a` and to `b`, and the panel's
/// material does not fill the angle between them (a corner of a hole, or one the outline turns
/// in at). Laid flat beside their edges, flanges on both would run into each other there. The
/// slit runs from the corner into the panel along the corner's bisector, `gap` wide and as much
/// wider as takes up `spread` (how much further out than the panel unfolded about its sharp each
/// flange lies flat, toward the other) at the cosine of half the corner's angle, so that laid flat
/// the two still lie `gap` apart. It reaches `depth` square to either edge, and starts in the
/// corner's opening far enough out (half its width over the tangent of half the angle, and `gap`
/// more) that its end there stays clear of both edges: beside each edge's end lies only the slit's
/// side. Its four corners, in turn round it.
///
/// `None` where the edges make no corner (they run on in one line), the material fills the
/// angle (a corner of the outline, closed another way), whether it does cannot be decided, or a
/// width or the depth is not a finite positive length.
#[must_use]
pub fn inside_corner_slit(outer: &Loop2, holes: &[Loop2], corner: Vec2, a: Vec2, b: Vec2, gap: f64, spread: f64, depth: f64) -> Option<[Vec2; 4]> {
    if !(gap > 0.0 && gap.is_finite() && depth > 0.0 && depth.is_finite() && spread.is_finite()) {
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
    let long = depth / sin + gap;
    let clear = wide / 2.0 * cos / sin + gap;
    let side = into.perp() * (wide / 2.0);
    Some([corner - into * clear - side, corner + into * long - side, corner + into * long + side, corner - into * clear + side])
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
        Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]).ccw()
    }

    /// A flange 30 long along its anchor (its chart's x) and 20 out from it (its chart's y),
    /// laid in the flat with its anchor's start at (0, 5), so the flange lies out toward +y from
    /// y = 5.
    fn flange() -> (Anchor, Loop2, Rigid2) {
        let ends = Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::new(1.0, 0.0) };
        let place = Rigid2 { cos: 1.0, sin: 0.0, shift: Vec2::new(0.0, 5.0) };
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
        let place = Rigid2 { cos: 0.6, sin: 0.8, shift: Vec2::new(1.25, -3.5) };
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

//! Automatic placement of a new dimension (#29994): with the setting on, the dimension the
//! Dimension tool is placing takes the most readable spot near where its default would be, its
//! dimension line above, below or inside what it measures and its value centred on that line.
//!
//! The rules follow the dimensioning conventions Kakoulis et al. (2023) collect from ISO 128-1
//! and ASME Y14.5, scored as in the label-placement study of Christensen, Marks and Shieber (1995):
//! each label picks among enumerated candidate spots, ranked by preference and scored by
//! overlaps. Placed greedily, one new dimension at a time, since the others must not move:
//! - hard: the value overlaps no other value, dimension line, arrowhead, sketch curve,
//!   constraint glyph or panel (a margin of a quarter of the text height), and the new dimension
//!   line crosses no other dimension's lines; extension lines may cross each other;
//! - cost: sketch curves the dimension line runs over (dimensioning over the object), how long the extension lines get (as close to the feature as possible), and how
//!   far down the drafter's order of trial the spot is; a spot in line with another value is
//!   preferred, so parallel dimensions stand in rows.
//!
//! Only the dimension being placed is chosen for: the others were placed by the user and stay.
//! Everything is in screen points, against what was drawn this frame.

use cad_geom::label_place;
use cad_values::Vec2;
use egui::{Pos2, Rect};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{DimFrame, DimLayout, decode_text, default_text_offset, dim_layout_reaching, encode_text};

/// What the spot must keep clear of, as drawn this frame (screen points).
pub(super) struct Scene<'a> {
    /// The other dimensions' value boxes.
    pub texts: &'a [Rect],
    /// The other dimensions' lines, each with whether it is an extension line (the rest are
    /// dimension lines, leaders and arcs).
    pub lines: &'a [([Pos2; 2], bool)],
    /// The sketch's curves.
    pub curves: &'a [Vec<Pos2>],
    /// The usable canvas: a value box outside it would not be seen, so no spot puts it there
    /// (the pointer's own spot stays when none is left).
    pub canvas: Rect,
    /// What covers the canvas (floating panels, the ribbon's overlays, cards): a value box under
    /// one would not be seen either; and the constraint glyphs, which it would hide.
    pub covered: &'a [Rect],
}

/// How far the first dimension line stands from what it measures, in text heights: clearly
/// apart from the geometry, so the value is not read as part of it, yet near enough to belong to
/// it. Drafting practice puts the first dimension line about 10 mm from the outline with 3 mm
/// text (3.3 heights) and ISO drawings commonly 8-10 mm with 3.5 mm text (2.3-2.9); a screen is
/// read closer than paper, so the lower end of that range.
const FIRST: f64 = 2.5;

/// How far apart parallel rows of values stand, in text heights: drafting practice spaces
/// parallel dimension lines about 6 mm with 3 mm text, two heights, less than the first row, so
/// a stack reads as one group belonging to the part.
const ROW: f64 = 2.0;

/// The extra cost of a linear dimension on the side away from the pointer: more than one further
/// row on the pointer's side costs (two extension lines each two text heights longer), so the
/// value moves out a row before it changes sides.
const OTHER_SIDE: f64 = 3.0;

/// The stored (frame-relative) text positions to try for `frame`, in the order a drafter would
/// try them: on the side the pointer is (`pointer`, stored form) at the usual distance, then
/// further out in rows, then the other side, then inside what it measures; a value too wide for
/// its extension lines also tries beside each arrow. `px` is the sketch length of a screen point
/// and `half` the value's half size in sketch units.
pub(super) fn candidates(frame: &DimFrame, pointer: Vec2, px: f64, half: Vec2) -> Vec<Vec2> {
    let height = 2.0 * half.y;
    let row = ROW * height;
    let base = default_text_offset(frame, px, half);
    let mut out = Vec::with_capacity(16);
    match *frame {
        DimFrame::Linear { p0, p1, dir } => {
            let side = if pointer.y < 0.0 { -1.0 } else { 1.0 };
            // Never nearer than the app's own default, which keeps the value clear of the line.
            let off = base.y.abs().max(FIRST * height);
            for s in [side, -side] {
                for k in 0..4 {
                    out.push(Vec2::new(0.0, s * (off + row * f64::from(k))));
                }
            }
            let len = label_place::span_along(p0, p1, dir);
            if len < 2.0 * half.x + 24.0 * px {
                let beside = len * 0.5 + half.x + 14.0 * px;
                // Both sides, the pointer's first: where a panel covers the pointer's side the
                // mirrored pair may still be clear (#29997 review).
                for s in [side, -side] {
                    out.extend([Vec2::new(beside, s * off), Vec2::new(-beside, s * off)]);
                }
            }
            // Inside: on the measured span itself, for a gap or an opening with room inside;
            // last of all: drawing standards dimension from the periphery and avoid dimensioning
            // through the object, so [`choose`] takes it only when no spot outside is allowed.
            out.push(Vec2::new(0.0, 0.0));
        }
        DimFrame::Radial { radius, .. } => {
            // Above right first (Imhof 1975), then round the circle in 45° steps; a second ring
            // further out when every spot on the first is taken.
            let degrees = [45.0_f64, 135.0, 315.0, 225.0, 90.0, 0.0, 180.0, 270.0];
            for ring in [0.0, row] {
                let r = radius + 18.0 * px + ring;
                out.extend(degrees.iter().map(|d| label_place::polar(d.to_radians(), r)));
            }
        }
        DimFrame::Angular { d0, sweep, .. } => {
            let mid = label_place::direction(d0) + sweep * 0.5;
            for r in [48.0, 72.0, 96.0] {
                for along in [0.0, 0.25, -0.25] {
                    out.push(label_place::polar(mid + sweep * along, r * px));
                }
            }
        }
        DimFrame::ArcLength { radius, start, sweep, .. } => {
            let mid = label_place::polar(start + sweep * 0.5, 1.0);
            for k in 0..4 {
                out.push(mid * (radius + (20.0 * px).max(FIRST * height) + row * f64::from(k)));
            }
            out.push(mid * (radius - 20.0 * px).max(0.0));
        }
        // An ellipse's half-axis keeps its default: its side decides which end it measures to.
        DimFrame::HalfAxis { .. } => {}
    }
    out
}

/// `text` (stored form) moved along the dimension line to the middle of the dimension, at the
/// distance it has (#26661): halfway between a length's extension lines, halfway round an angle
/// or an arc. A radius or diameter has no two ends to be between, so its value stays.
pub(super) fn in_the_middle(frame: &DimFrame, text: Vec2) -> Vec2 {
    match *frame {
        DimFrame::Linear { .. } => Vec2::new(0.0, text.y),
        // The length from the ellipse's centre to the end on the value's side, which says what is
        // measured.
        DimFrame::HalfAxis { dir, len, .. } => {
            let end = if label_place::on_end_side(Vec2::ZERO, -dir, text) { dir * -len } else { dir * len };
            let axis = DimFrame::Linear { p0: Vec2::ZERO, p1: end, dir };
            decode_text(&axis, in_the_middle(&axis, encode_text(&axis, text)))
        }
        DimFrame::Angular { d0, sweep, .. } => label_place::polar(label_place::direction(d0) + sweep * 0.5, text.length()),
        DimFrame::ArcLength { start, sweep, .. } => label_place::polar(start + sweep * 0.5, text.length()),
        DimFrame::Radial { .. } => text,
    }
}

/// Whether `text` (stored form) already is where [`in_the_middle`] puts it.
pub(super) fn is_in_the_middle(frame: &DimFrame, text: Vec2) -> bool {
    (in_the_middle(frame, text) - text).length() <= 1e-9 * text.length()
}

/// The best spot of [`candidates`] for the dimension, in stored form, or None when every one
/// breaks a hard rule (the pointer's spot then stays). `same_frame` says whether a spot keeps
/// the dimension measuring what it measures (a spot pulled past an end can turn an aligned
/// distance horizontal); `to` maps sketch points to the screen and `size` is the value box's
/// screen size.
#[allow(clippy::too_many_arguments)]
pub(super) fn choose(
    frame: &DimFrame,
    pointer: Vec2,
    px: f64,
    half: Vec2,
    reach: [Option<(Vec2, Vec2)>; 2],
    size: egui::Vec2,
    to: &dyn Fn(Vec2) -> Option<Pos2>,
    same_frame: &dyn Fn(Vec2) -> bool,
    scene: &Scene,
) -> Option<Vec2> {
    // Outside spots first; inside only when every spot outside breaks a hard rule, however
    // costly the outside ones are (a crowded sketch must not pull the value between the lines).
    let (mut best, mut best_inside): (Option<(f64, Vec2)>, Option<(f64, Vec2)>) = (None, None);
    for (rank, spot) in candidates(frame, pointer, px, half).into_iter().enumerate() {
        if !same_frame(spot) {
            continue;
        }
        let lay = dim_layout_reaching(frame, Some(spot), px, half, reach);
        let Some(cost) = cost(&lay, size, px, to, scene) else { continue };
        let linear = matches!(frame, DimFrame::Linear { .. });
        // Between the lines of a linear dimension, or inside the arc of an arc length: both are
        // the fallback tier (#29997 review).
        let inside = match frame {
            DimFrame::Linear { .. } => spot == Vec2::new(0.0, 0.0),
            DimFrame::ArcLength { radius, .. } => label_place::within_radius(spot, *radius),
            _ => false,
        };
        // The pointer's side is the user's choice: the other side only when a row or two
        // further out on it is no better.
        let other_side = linear && !inside && !label_place::same_side_of_line(spot, pointer);
        let cost = cost + 0.5 * rank as f64 + if other_side { OTHER_SIDE } else { 0.0 };
        let tier = if inside { &mut best_inside } else { &mut best };
        if tier.is_none_or(|(b, _)| cost < b) {
            *tier = Some((cost, spot));
        }
    }
    best.or(best_inside).map(|(_, spot)| spot)
}

/// The cost of laying the dimension out as `lay`, or None when it breaks a hard rule.
fn cost(lay: &DimLayout, size: egui::Vec2, px: f64, to: &dyn Fn(Vec2) -> Option<Pos2>, scene: &Scene) -> Option<f64> {
    let screen = |line: &Vec<Vec2>| line.iter().map(|p| to(*p)).collect::<Option<Vec<Pos2>>>();
    let text = Rect::from_center_size(to(lay.text)?, size);
    let clear = text.expand(size.y * 0.25);
    // On the canvas, and clear of every panel and constraint glyph by the same quarter-height
    // margin as of the drawing (#29997 review).
    if !scene.canvas.contains_rect(text) || scene.covered.iter().any(|r| r.intersects(clear)) {
        return None;
    }
    // Nothing drawn under the value or within a quarter of its height of it: no other value,
    // dimension line, arrowhead or sketch curve (a curve through a value makes it unreadable,
    // however cheap the spot is otherwise).
    if scene.texts.iter().any(|r| r.intersects(clear))
        || scene.lines.iter().any(|(s, _)| seg_hits_rect(s[0], s[1], clear))
        || scene.curves.iter().flat_map(|c| c.windows(2)).any(|w| seg_hits_rect(w[0], w[1], clear))
    {
        return None;
    }
    let split = lay.extensions.min(lay.lines.len());
    let (extensions, dimension) = lay.lines.split_at(split);
    let mut cost = 0.0;
    for line in dimension {
        let pts = screen(line)?;
        for w in pts.windows(2) {
            // Nor through another value: a dimension line stops short of its own value, so a new
            // one could otherwise pass through that gap and over the value.
            if scene.lines.iter().any(|(s, _)| segs_cross(w[0], w[1], s[0], s[1]))
                || scene.texts.iter().any(|r| seg_hits_rect(w[0], w[1], r.expand(size.y * 0.25)))
            {
                return None;
            }
            cost += 4.0 * crossings(w[0], w[1], scene.curves) as f64;
        }
    }
    // Its extension lines may cross other extension lines, as the standards allow, but no
    // dimension line and no value (a dimension line stops short of its value, so a value can
    // sit where no line of it is).
    for line in extensions {
        let pts = screen(line)?;
        if pts.windows(2).any(|w| {
            scene.lines.iter().any(|(s, extension)| !extension && segs_cross(w[0], w[1], s[0], s[1]))
                || scene.texts.iter().any(|r| seg_hits_rect(w[0], w[1], r.expand(size.y * 0.25)))
        }) {
            return None;
        }
    }
    // Nor over its own arrows: the value is painted over them, so an arrow tip under it is
    // hidden (a short span with a wider value, centred on it); the spots beside the arrows are
    // tried instead (#29997 review).
    if lay.arrows.iter().any(|(tip, _)| to(*tip).is_some_and(|t| text.contains(t))) {
        return None;
    }
    // Nor its arrowheads, drawn as the drawing loop draws them: their sides may cross other
    // extension lines, as its extension lines may, but no dimension line and no value, with the
    // same margin as its lines keep (#29994 review).
    for (tip, dir) in &lay.arrows {
        if let (Some(t), Some(back)) = (to(*tip), to(*tip - *dir * px)) {
            let pos = |v: Vec2| egui::pos2(v.x as f32, v.y as f32);
            let sides = label_place::arrowhead_sides(plain(t), plain(back), 9.0, 3.0);
            if sides.iter().any(|[a, b]| {
                let (a, b) = (pos(*a), pos(*b));
                scene.lines.iter().any(|(s, extension)| !extension && segs_cross(a, b, s[0], s[1]))
                    || scene.texts.iter().any(|r| seg_hits_rect(a, b, r.expand(size.y * 0.25)))
                    // Nor its own value: painted over the arrowhead, it would hide part of it.
                    || seg_hits_rect(a, b, text)
            }) {
                return None;
            }
        }
    }
    let reach: f64 = extensions.iter().filter_map(screen).map(|p| label_place::polyline_length(&p.into_iter().map(plain).collect::<Vec<_>>())).sum();
    cost += reach / f64::from(size.y.max(1.0)) * 0.5;
    // In line with another value: parallel dimensions read as a row.
    if scene.texts.iter().any(|r| label_place::in_row(plain(r.center()), plain(text.center()), 1.5)) {
        cost -= 1.0;
    }
    Some(cost)
}

/// How many times the segment `a`–`b` crosses the polylines `curves`.
fn crossings(a: Pos2, b: Pos2, curves: &[Vec<Pos2>]) -> usize {
    curves.iter().flat_map(|c| c.windows(2)).filter(|w| segs_cross(a, b, w[0], w[1])).count()
}

/// A screen point as a plain value, for the placement maths in solidcore.
fn plain(p: Pos2) -> Vec2 {
    Vec2::new(f64::from(p.x), f64::from(p.y))
}

/// Whether the segments `a`–`b` and `c`–`d` cross or touch.
fn segs_cross(a: Pos2, b: Pos2, c: Pos2, d: Pos2) -> bool {
    label_place::segments_meet(plain(a), plain(b), plain(c), plain(d))
}

/// Whether the segment `a`–`b` runs into the rectangle `r`.
fn seg_hits_rect(a: Pos2, b: Pos2, r: Rect) -> bool {
    label_place::segment_meets_box(plain(a), plain(b), plain(r.min), plain(r.max))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A horizontal 100-point line at the origin, one sketch unit per point, laid out with a
    /// 20 x 10 value box.
    fn line_frame() -> DimFrame {
        DimFrame::Linear { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(100.0, 0.0), dir: Vec2::new(1.0, 0.0) }
    }

    fn pick(scene: &Scene, pointer: Vec2) -> Option<Vec2> {
        let to = |p: Vec2| Some(Pos2::new(p.x as f32, p.y as f32));
        choose(&line_frame(), pointer, 1.0, Vec2::new(10.0, 5.0), [None, None], egui::vec2(20.0, 10.0), &to, &|_| true, scene)
    }

    /// With nothing in the way, the value goes 2.5 text heights out (25 for a 10-high value) on
    /// the pointer's side, centred on its line, whichever side the pointer is on.
    #[test]
    fn a_free_dimension_takes_the_usual_spot_on_the_pointers_side() {
        let scene = Scene { texts: &[], lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        assert_eq!(pick(&scene, Vec2::new(30.0, 40.0)), Some(Vec2::new(0.0, 25.0)));
        assert_eq!(pick(&scene, Vec2::new(-30.0, -40.0)), Some(Vec2::new(0.0, -25.0)));
    }

    /// A value already at the usual spot pushes the new one a row further out on the same
    /// side, not across to the other side or on top of it.
    #[test]
    fn a_taken_spot_moves_the_value_one_row_out() {
        let taken = [Rect::from_center_size(Pos2::new(50.0, 25.0), egui::vec2(20.0, 10.0))];
        let scene = Scene { texts: &taken, lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        let spot = pick(&scene, Vec2::new(0.0, 30.0)).unwrap();
        assert!((spot.y - (25.0 + 20.0)).abs() < 1e-9, "one row of two text heights further out, same side: {spot:?}");
    }

    /// Another dimension's dimension line across the pointer's side, below every spot there,
    /// sends the value to the other side: the new extension lines would cross it.
    #[test]
    fn another_dimensions_line_sends_the_value_to_the_free_side() {
        let blocking = [([Pos2::new(-50.0, 10.0), Pos2::new(150.0, 10.0)], false)];
        let scene = Scene { texts: &[], lines: &blocking, curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        let spot = pick(&scene, Vec2::new(0.0, 30.0)).unwrap();
        assert!(spot.y < 0.0, "the free side: {spot:?}");
    }

    /// A sketch curve through the usual spot (dimensioning over the object) costs more than a
    /// free spot a row further out.
    #[test]
    fn a_curve_under_the_usual_spot_moves_the_value_clear_of_it() {
        let curve = vec![vec![Pos2::new(0.0, 25.0), Pos2::new(100.0, 25.0)]];
        let scene = Scene { texts: &[], lines: &[], curves: &curve, canvas: Rect::EVERYTHING, covered: &[] };
        let spot = pick(&scene, Vec2::new(0.0, 30.0)).unwrap();
        assert!((spot.y - 25.0).abs() > 5.0, "clear of the curve: {spot:?}");
    }

    /// #29994 review: a spot whose value would fall off the canvas is not taken. With the
    /// canvas ending just above the line, the usual spot above (y 25) and every row further out
    /// lie outside it, so the value goes below, on the visible side; with no visible spot at all
    /// nothing is chosen and the pointer's spot stays.
    /// A curve that passes just beside the usual spot, inside the quarter-height margin but
    /// outside the value's own box, moves the value: a curve that close reads as struck through.
    /// On the old code only a curve through the box itself counted, and only as a cost, so the
    /// value stayed at the usual spot (0, 25).
    #[test]
    fn a_curve_grazing_the_usual_spot_moves_the_value() {
        let curve = vec![vec![Pos2::new(-50.0, 31.5), Pos2::new(150.0, 31.5)]];
        let scene = Scene { texts: &[], lines: &[], curves: &curve, canvas: Rect::EVERYTHING, covered: &[] };
        let spot = pick(&scene, Vec2::new(0.0, 30.0)).unwrap();
        assert!((spot.y - 25.0).abs() > 5.0, "moved off the curve: {spot:?}");
        let text = Rect::from_center_size(Pos2::new(50.0, spot.y as f32), egui::vec2(20.0, 10.0)).expand(2.5);
        assert!(!seg_hits_rect(curve[0][0], curve[0][1], text), "clear of it, margin included: {spot:?}");
    }

    /// #29997 review: a panel that begins just beside the usual spot, inside the quarter-height
    /// margin (1 point from the value's box at (40, 20)-(60, 30)) but outside the box itself,
    /// moves the value, as a curve that close does. On the old code only the box was tested
    /// against panels, so the value stayed at the usual spot (0, 25), crowded against the panel.
    #[test]
    fn a_panel_beside_the_usual_spot_moves_the_value() {
        let panel = [Rect::from_min_max(Pos2::new(-1000.0, 31.0), Pos2::new(1000.0, 1000.0))];
        let scene = Scene { texts: &[], lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &panel };
        let spot = pick(&scene, Vec2::new(0.0, 30.0)).unwrap();
        assert!((spot.y - 25.0).abs() > 5.0, "moved off the panel: {spot:?}");
        let text = Rect::from_center_size(Pos2::new(50.0, spot.y as f32), egui::vec2(20.0, 10.0)).expand(2.5);
        assert!(!panel[0].intersects(text), "clear of it, margin included: {spot:?}");
    }

    /// #29997 review: a span of 10 points under a value 20 points wide: centred above it, the
    /// value hides both arrow tips, at x 0 and 10. The value goes beside the arrows instead, and
    /// neither tip is under it. On the old code the centred spot (0, 25) was taken.
    #[test]
    fn a_short_span_does_not_hide_its_arrows_under_its_value() {
        let frame = DimFrame::Linear { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(10.0, 0.0), dir: Vec2::new(1.0, 0.0) };
        let to = |p: Vec2| Some(Pos2::new(p.x as f32, p.y as f32));
        let scene = Scene { texts: &[], lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        let (half, size) = (Vec2::new(10.0, 5.0), egui::vec2(20.0, 10.0));
        let spot = choose(&frame, Vec2::new(5.0, 30.0), 1.0, half, [None, None], size, &to, &|_| true, &scene).unwrap();
        assert!(spot.x.abs() > 1.0, "not centred over the arrows: {spot:?}");
        let lay = dim_layout_reaching(&frame, Some(spot), 1.0, half, [None, None]);
        let text = Rect::from_center_size(to(lay.text).unwrap(), size);
        assert!(!lay.arrows.iter().any(|(tip, _)| text.contains(to(*tip).unwrap())), "an arrow under the value: {spot:?}");
    }

    #[test]
    fn a_spot_off_the_canvas_is_not_taken() {
        let below = Rect::from_min_max(Pos2::new(-1000.0, -1000.0), Pos2::new(1000.0, 15.0));
        let scene = Scene { texts: &[], lines: &[], curves: &[], canvas: below, covered: &[] };
        let spot = pick(&scene, Vec2::new(0.0, 30.0)).unwrap();
        assert!(spot.y <= 0.0 && Rect::from_center_size(Pos2::new(50.0, spot.y as f32), egui::vec2(20.0, 10.0)).max.y <= 15.0, "{spot:?}");
        let tiny = Rect::from_min_max(Pos2::new(500.0, 500.0), Pos2::new(501.0, 501.0));
        let scene = Scene { texts: &[], lines: &[], curves: &[], canvas: tiny, covered: &[] };
        assert_eq!(pick(&scene, Vec2::new(0.0, 30.0)), None);
    }

    /// A spot under a panel that covers the canvas is not taken: the value goes to the next
    /// visible spot, and with every spot covered nothing is chosen (the pointer's spot stays).
    #[test]
    fn a_spot_under_a_covering_panel_is_not_taken() {
        let open = Scene { texts: &[], lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        let usual = pick(&open, Vec2::new(0.0, 30.0)).unwrap();
        assert!(usual.y > 0.0, "{usual:?}");
        let panel = [Rect::from_min_max(Pos2::new(-1000.0, 15.0), Pos2::new(1000.0, 1000.0))];
        let scene = Scene { texts: &[], lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &panel };
        let spot = pick(&scene, Vec2::new(0.0, 30.0)).unwrap();
        assert!(spot.y <= 0.0, "a spot under the panel was taken: {spot:?}");
        let all = [Rect::EVERYTHING];
        let scene = Scene { texts: &[], lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &all };
        assert_eq!(pick(&scene, Vec2::new(0.0, 30.0)), None);
    }

    /// When every spot is taken the pointer's spot stays: never worse than placing by hand.
    #[test]
    fn with_every_spot_taken_nothing_is_chosen() {
        let everywhere = [Rect::from_center_size(Pos2::new(50.0, 0.0), egui::vec2(1000.0, 1000.0))];
        let scene = Scene { texts: &everywhere, lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        assert_eq!(pick(&scene, Vec2::new(0.0, 30.0)), None);
    }

    /// A spot that would change what the dimension measures is never taken.
    #[test]
    fn a_spot_that_changes_the_measurement_is_skipped() {
        let scene = Scene { texts: &[], lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        let to = |p: Vec2| Some(Pos2::new(p.x as f32, p.y as f32));
        let above_only = |s: Vec2| s.y < 0.0;
        let spot =
            choose(&line_frame(), Vec2::new(0.0, 30.0), 1.0, Vec2::new(10.0, 5.0), [None, None], egui::vec2(20.0, 10.0), &to, &above_only, &scene);
        assert!(spot.is_some_and(|s| s.y < 0.0), "{spot:?}");
    }

    /// Another dimension's extension line across the pointer's side does not move the value:
    /// extension lines may cross each other.
    #[test]
    fn another_extension_line_may_cross_the_new_ones() {
        let crossing = [([Pos2::new(-50.0, 10.0), Pos2::new(150.0, 10.0)], true)];
        let scene = Scene { texts: &[], lines: &crossing, curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        assert_eq!(pick(&scene, Vec2::new(0.0, 30.0)), Some(Vec2::new(0.0, 25.0)));
    }

    /// #29994 review: an extension line does not run through another dimension's value. A value
    /// at (0, 12), over the new dimension's extension at x = 0 but clear of its usual spot and of
    /// its dimension line, sends the value to the other side. Before, only dimension lines were
    /// checked, and the usual spot above (0, 25) was taken with its extension through the value.
    #[test]
    fn an_extension_line_does_not_run_through_another_value() {
        let value = [Rect::from_center_size(Pos2::new(0.0, 12.0), egui::vec2(20.0, 10.0))];
        let scene = Scene { texts: &value, lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        let spot = pick(&scene, Vec2::new(0.0, 30.0)).unwrap();
        assert!(spot.y < 0.0, "an extension through the value: {spot:?}");
    }

    /// Inside what it measures only when every spot outside is blocked: a free spot a row out
    /// wins over inside, whose extension lines would be shorter.
    #[test]
    fn inside_is_the_last_resort() {
        let taken = [Rect::from_center_size(Pos2::new(50.0, 25.0), egui::vec2(20.0, 10.0))];
        let scene = Scene { texts: &taken, lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        assert_ne!(pick(&scene, Vec2::new(0.0, 30.0)), Some(Vec2::new(0.0, 0.0)));
        // Dimension lines above and below every outside row leave only inside.
        let walls = [([Pos2::new(-50.0, 12.0), Pos2::new(150.0, 12.0)], false), ([Pos2::new(-50.0, -12.0), Pos2::new(150.0, -12.0)], false)];
        let scene = Scene { texts: &[], lines: &walls, curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        assert_eq!(pick(&scene, Vec2::new(0.0, 30.0)), Some(Vec2::new(0.0, 0.0)));
    }

    /// #29994 review: a crowded outside still beats inside. Short curves cross every outside
    /// row's dimension line but stop short of the measured span, so each outside spot costs far
    /// more than the old fixed premium on inside (1000); inside must still wait until no spot
    /// outside is allowed at all. The hatch leaves a band free where the value goes (x 50 ± 14):
    /// a curve under the value itself rules the spot out.
    #[test]
    fn inside_waits_however_crowded_the_outside_is() {
        let hatch: Vec<Vec<Pos2>> = (0..300)
            .filter(|i| !(108..=192).contains(i))
            .flat_map(|i| {
                let x = i as f32 / 3.0;
                [vec![Pos2::new(x, 8.0), Pos2::new(x, 200.0)], vec![Pos2::new(x, -8.0), Pos2::new(x, -200.0)]]
            })
            .collect();
        let scene = Scene { texts: &[], lines: &[], curves: &hatch, canvas: Rect::EVERYTHING, covered: &[] };
        let spot = pick(&scene, Vec2::new(0.0, 30.0));
        assert!(spot.is_some_and(|s| s.y.abs() > 1.0), "outside, not inside: {spot:?}");
    }

    /// #29994 review: a new dimension line must not run through another value. A dimension
    /// line stops short of its own value, so another's could pass through that gap: a value
    /// sitting on the usual row's dimension line, away from the new value itself, sends the new
    /// one a row further out.
    #[test]
    fn a_dimension_line_never_runs_through_another_value() {
        let value = [Rect::from_center_size(Pos2::new(10.0, 25.0), egui::vec2(8.0, 8.0))];
        let scene = Scene { texts: &value, lines: &[], curves: &[], canvas: Rect::EVERYTHING, covered: &[] };
        assert_eq!(pick(&scene, Vec2::new(0.0, 30.0)), Some(Vec2::new(0.0, 45.0)));
    }

    /// #26661: the middle of every kind of dimension at the value's own distance: a length keeps
    /// its side of the line, a half-axis the end it measures to, a radius its place.
    #[test]
    fn the_middle_keeps_the_distance_the_side_and_the_end() {
        let near = |a: Vec2, b: Vec2| assert!((a - b).length() < 1e-9, "{a:?} is not {b:?}");
        near(in_the_middle(&line_frame(), Vec2::new(70.0, -30.0)), Vec2::new(0.0, -30.0));
        let half = DimFrame::HalfAxis { center: Vec2::new(5.0, 5.0), dir: Vec2::new(0.0, 1.0), len: 20.0 };
        near(in_the_middle(&half, Vec2::new(-8.0, 3.0)), Vec2::new(-8.0, 10.0));
        near(in_the_middle(&half, Vec2::new(8.0, -30.0)), Vec2::new(8.0, -10.0));
        let quarter = std::f64::consts::FRAC_PI_2;
        let angle = DimFrame::Angular { vertex: Vec2::ZERO, d0: Vec2::new(0.0, 1.0), sweep: quarter };
        let on_bisector = Vec2::new(-1.0, 1.0) * (10.0 / 2f64.sqrt());
        near(in_the_middle(&angle, Vec2::new(-8.0, 6.0)), on_bisector);
        assert!(is_in_the_middle(&angle, on_bisector) && !is_in_the_middle(&angle, Vec2::new(-8.0, 6.0)));
        let arc = DimFrame::ArcLength { center: Vec2::ZERO, radius: 4.0, start: quarter, sweep: quarter };
        near(in_the_middle(&arc, Vec2::new(-6.0, 8.0)), on_bisector);
        let radial = DimFrame::Radial { center: Vec2::ZERO, radius: 4.0, diameter: false, arc: None };
        near(in_the_middle(&radial, Vec2::new(-6.0, 8.0)), Vec2::new(-6.0, 8.0));
    }

    /// Stored positions decode back to the sketch points they came from.
    #[test]
    fn decode_inverts_the_stored_form() {
        let f = DimFrame::Linear { p0: Vec2::new(10.0, 5.0), p1: Vec2::new(10.0, 45.0), dir: Vec2::new(0.0, 1.0) };
        let at = Vec2::new(-7.0, 31.0);
        let stored = solidcraft_engine::sketch::encode_text(&f, at);
        assert!((solidcraft_engine::sketch::decode_text(&f, stored) - at).len() < 1e-9);
    }
}

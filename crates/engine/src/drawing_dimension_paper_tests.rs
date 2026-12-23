use cad_geom::det::DetMath;
use cad_values::{Plane, Vec3};
use solidcraft_doc::drawing::dimension::{AngleArm, Member, ModelEdge, ModelFace, ModelPoint, Silhouette, Status, symbol_name, text_shown};
use solidcraft_doc::drawing::dimension::{text_with_fields, text_with_quantity};
use solidcraft_doc::drawing::flat_ref::FlatRef;
use solidcraft_doc::drawing::measure::{Measured, Reading, SilhouetteSide};
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::Source as FieldSource;
use solidcraft_geom::drawing_view::{NamedView, Scale};
use solidcraft_geom::paper::Scene;
use solidcraft_geom::paper::line::LineGroup;
use solidcraft_sketch::{TextMetrics, font_data};

use super::*;

/// The front view at `scale`: X to the right on paper and Z up, centred on the origin of paper
/// with the point (0, 0) of its plane there.
fn view_at(scale: &str) -> ViewFrame {
    let scale: Scale = scale.parse().unwrap();
    ViewFrame::new(NamedView::Front.basis(), scale, Vec2::ZERO, Vec2::ZERO).unwrap()
}

fn dimension(kind: DimensionKind, offset_mm: f64, text: TextPlace) -> Dimension {
    Dimension {
        id: 7,
        view: 8,
        kind,
        offset_mm,
        text,
        decimals: 2,
        override_text: None,
        text_height: None,
        text_gap_mm: None,
        text_along: None,
        text_line: None,
        text_direction: None,
        length_format: None,
        first_end: None,
        second_end: None,
        tolerance: None,
        role: Default::default(),
        last_good: None,
        from_model: None,
        extension_from_point: false,
    }
}

fn edge() -> ModelEdge {
    ModelEdge { body: "B".into(), origin_feature: 1, name: "e".into(), path: Vec::new() }
}

/// An angle's line: the edge above.
fn arm() -> AngleArm {
    edge().into()
}

fn corner() -> ModelPoint {
    ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint {
        body: "B".into(),
        origin_feature: 1,
        edges: vec!["e".into(), "f".into()],
        centre: false,
        end_of_first: None,
        extreme: None,
        path: Vec::new(),
    })
}

fn face() -> ModelFace {
    ModelFace { body: "B".into(), origin_feature: 1, name: "f".into(), path: Vec::new() }
}

fn read(points: &[[f64; 2]], text: &str) -> Resolved {
    Resolved {
        status: Status::Ok,
        measured: None,
        text: Some(text.into()),
        number: None,
        label: None,
        tolerance: None,
        warnings: Vec::new(),
        members: Vec::new(),
        exact: true,
        // Front view: x along X and y along Z.
        points: points.iter().map(|[x, y]| Vec3::new(*x, 0.0, *y)).collect(),
        reach: [Vec::new(), Vec::new()],
    }
}

fn length(direction: LinearDirection) -> DimensionKind {
    DimensionKind::Length { edge: edge(), direction, reading: Reading::Projected }
}

/// `dimension` on paper in the built-in font, in English, with aligned ISO text.
fn laid(dimension: &Dimension, resolved: &Resolved, frame: &ViewFrame) -> Option<OnPaper> {
    laid_as(dimension, resolved, frame, 0.0, TextDirection::Aligned)
}

/// `dimension` on paper in the built-in font, in English, at `rotation` degrees and `direction`.
fn laid_as(dimension: &Dimension, resolved: &Resolved, frame: &ViewFrame, rotation: f64, direction: TextDirection) -> Option<OnPaper> {
    paper_group(
        dimension,
        resolved,
        frame,
        rotation,
        None,
        LineGroup::DEFAULT,
        [EndStyle::default(); 2],
        direction,
        &PaperFonts::new("", "en", true),
        ViewShape::default(),
        TEXT_MM,
    )
}

fn drawn(kind: DimensionKind, offset: f64, points: &[[f64; 2]], text: &str, scale: &str) -> Group {
    laid(&dimension(kind, offset, TextPlace::Centred), &read(points, text), &view_at(scale)).unwrap().group
}

/// A group's text, run by run.
fn runs(group: &Group) -> Vec<&TextRun> {
    group
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Text(run) => Some(run),
            _ => None,
        })
        .collect()
}

/// A line of `text`'s width in the built-in font, measured by the rule sketch text is drawn with: also
/// what the command's tests take a dimension's text box to be as wide as.
pub(crate) fn measured(text: &str) -> f64 {
    TextMetrics::new(&font_data(None).unwrap(), &TextStyle::default()).unwrap().line_width(text, TEXT_MM).unwrap()
}

/// A dimension's lines are its line group's thin line: 0.25 mm in the default group, 0.35 mm in
/// the 0.7 mm one.
#[test]
fn a_dimensions_lines_are_its_groups_thin_line() {
    let widths = |group| {
        let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
        let drawn = paper_group(
            &d,
            &read(&[[0.0, 0.0], [40.0, 0.0]], "40.00"),
            &view_at("1:1"),
            0.0,
            None,
            group,
            [EndStyle::default(); 2],
            TextDirection::Aligned,
            &PaperFonts::new("", "en", true),
            ViewShape::default(),
            TEXT_MM,
        )
        .unwrap()
        .group;
        let strokes = drawn.items.iter().filter_map(|i| match i {
            Item::Stroke { width_mm, .. } => Some(*width_mm),
            _ => None,
        });
        strokes.collect::<Vec<f64>>()
    };
    let (default, wide) = (widths(LineGroup::DEFAULT), widths(LineGroup::Mm0_7));
    assert!(!default.is_empty() && default.len() == wide.len());
    assert!(default.iter().all(|w| *w == 0.25) && wide.iter().all(|w| *w == 0.35), "{default:?} {wide:?}");
}

/// How a dimension's lines end moves nothing else: whatever the style, its text sits in the same box
/// and its arrows' tips are where a filled arrowhead puts them, on a span the arrows fit inside and on
/// one too short for them.
#[test]
fn a_dimensions_text_and_tips_stay_put_whatever_its_lines_end_in() {
    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    for (span, text) in [(40.0, "40.00"), (4.0, "4.00")] {
        let at = |end| {
            let on = paper_group(
                &d,
                &read(&[[0.0, 0.0], [span, 0.0]], text),
                &view_at("1:1"),
                0.0,
                None,
                LineGroup::DEFAULT,
                [end; 2],
                TextDirection::Aligned,
                &PaperFonts::new("", "en", true),
                ViewShape::default(),
                TEXT_MM,
            )
            .unwrap();
            let texts: Vec<TextRun> = runs(&on.group).into_iter().cloned().collect();
            (on.layout.text_boxes, on.layout.arrows, texts)
        };
        let filled = at(EndStyle::FilledArrow);
        assert!(!filled.0.is_empty() && !filled.1.is_empty(), "{span}: {filled:?}");
        for end in EndStyle::ALL {
            assert_eq!(at(end), filled, "{span} mm, {}", end.name());
        }
    }
}

/// `kind` on paper through a view at 1:1 turned by `rotation` degrees, a dot at its first end and
/// nothing at its second, its members reading `members`: each arrow's end and tip, and the dots' centres.
/// Text level on the sheet is laid out on paper's axes, not the view's: the ends are the same.
fn ended(kind: DimensionKind, points: &[[f64; 2]], rotation: f64, members: &[f64]) -> (Vec<(LineEnd, Vec2)>, Vec<Vec2>) {
    let mut resolved = read(points, "40.00");
    let measured = |value| Measured { value, foreshortened: false };
    resolved.members = members.iter().map(|value| Member { measured: measured(*value), text: "1".into() }).collect();
    let dimension = dimension(kind, 10.0, TextPlace::Centred);
    // A turned view's frame already puts its points where they are on paper.
    let (sin, cos) = solidcraft_doc::drawing::view::turn_sin_cos(rotation);
    let Plane { origin, x, y } = NamedView::Front.basis();
    let basis = Plane { origin, x: x * cos - y * sin, y: x * sin + y * cos };
    let frame = ViewFrame::new(basis, "1:1".parse().unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap();
    let drawn = |direction| {
        let on = paper_group(
            &dimension,
            &resolved,
            &frame,
            rotation,
            None,
            LineGroup::DEFAULT,
            [EndStyle::Dot, EndStyle::None],
            direction,
            &PaperFonts::new("", "en", true),
            ViewShape::default(),
            TEXT_MM,
        )
        .unwrap();
        assert_eq!(on.layout.arrows.len(), on.layout.arrow_ends.len());
        let dots = on.group.items.iter().filter(|item| matches!(item, Item::Fill { .. })).map(|item| fill_box(item).center()).collect();
        let tips = on.layout.arrows.iter().map(|(tip, _)| *tip);
        (on.layout.arrow_ends.iter().copied().zip(tips).collect::<Vec<_>>(), dots)
    };
    let (aligned, level) = (drawn(TextDirection::Aligned), drawn(TextDirection::Unidirectional));
    let same = aligned.0.len() == level.0.len() && aligned.0.iter().all(|(end, tip)| level.0.iter().any(|(e, t)| e == end && t.dist(*tip) < 1e-6));
    assert!(same, "{aligned:?} {level:?}");
    aligned
}

/// The tips `ended` gives for `end`, after checking a dot is at every first end and nowhere else.
fn tips_at(drawn: &(Vec<(LineEnd, Vec2)>, Vec<Vec2>), end: LineEnd) -> Vec<Vec2> {
    let of = |end| drawn.0.iter().filter(move |(at, _)| *at == end).map(|(_, tip)| *tip).collect::<Vec<_>>();
    let firsts = of(LineEnd::First);
    assert_eq!(drawn.1.len(), firsts.len(), "{drawn:?}");
    assert!(firsts.iter().all(|tip| drawn.1.iter().any(|dot| dot.dist(*tip) < 1e-6)), "{drawn:?}");
    of(end)
}

/// A line's first end is at the point it measures from, whether that is drawn on its left, its
/// right, its top or its bottom, and the mark stays at that point when the view is turned half round.
#[test]
fn a_lines_first_end_is_at_its_first_point_whichever_way_it_runs() {
    use LinearDirection::{Aligned, Horizontal, Vertical};
    let centre = |rotation| {
        let both = ended(length(Horizontal), &[[0.0, 0.0], [40.0, 0.0]], rotation, &[]);
        (tips_at(&both, LineEnd::First)[0], tips_at(&both, LineEnd::Second)[0])
    };
    let (left, right) = centre(0.0);
    assert!(close(right.x - left.x, 40.0) && close(right.y, left.y), "{left:?} {right:?}");
    for (direction, a, b) in [(Horizontal, [0.0, 0.0], [40.0, 0.0]), (Vertical, [0.0, 0.0], [0.0, 40.0]), (Aligned, [0.0, 0.0], [30.0, -40.0])] {
        for rotation in [0.0, 180.0] {
            let one = ended(length(direction), &[a, b], rotation, &[]);
            let other = ended(length(direction), &[b, a], rotation, &[]);
            let (first, second) = (tips_at(&one, LineEnd::First)[0], tips_at(&one, LineEnd::Second)[0]);
            // A view turned half round runs the other way on paper; its ends stay at their points.
            let turned = if rotation == 0.0 { 1.0 } else { -1.0 };
            let along = (second - first) * turned;
            let upright = ended(length(direction), &[a, b], 0.0, &[]);
            let expected = tips_at(&upright, LineEnd::Second)[0] - tips_at(&upright, LineEnd::First)[0];
            assert!(along.dist(expected) < 1e-6, "{direction:?} {rotation}: {along:?} {expected:?}");
            let (swapped_first, swapped_second) = (tips_at(&other, LineEnd::First)[0], tips_at(&other, LineEnd::Second)[0]);
            let back = (swapped_second - swapped_first) * turned;
            assert!(back.dist(expected * -1.0) < 1e-6, "{direction:?} {rotation}: {back:?} {expected:?}");
        }
    }
}

/// An angle's first end is on the line it names first, whichever way round the lines are and on
/// either side of the angle.
#[test]
fn an_angles_first_end_is_on_its_first_line() {
    let kind = |other_side| DimensionKind::Angle { a: arm(), b: arm(), reading: Reading::Projected, other_side };
    let (flat, steep) = ([[0.0, 0.0], [40.0, 0.0]], [[0.0, 0.0], [20.0, 34.0]]);
    let origin = view_at("1:1").to_paper(Vec3::new(0.0, 0.0, 0.0));
    for other_side in [false, true] {
        // The flat line is level on paper: an end is on it when its tip is level with the corner.
        let level = |points: [[f64; 2]; 4], end| {
            let tips = tips_at(&ended(kind(other_side), &points, 0.0, &[]), end);
            assert_eq!(tips.len(), 1);
            (tips[0].y - origin.y).abs() < 1e-6
        };
        let (flat_first, steep_first) = ([flat[0], flat[1], steep[0], steep[1]], [steep[0], steep[1], flat[0], flat[1]]);
        assert!(level(flat_first, LineEnd::First) && !level(flat_first, LineEnd::Second), "{other_side}");
        assert!(!level(steep_first, LineEnd::First) && level(steep_first, LineEnd::Second), "{other_side}");
    }
}

/// Every link of a chain has a first end, at its earlier point, and a second: where two links meet
/// each draws its own. A baseline set's links all have their first end at the origin.
#[test]
fn every_link_of_a_set_has_its_own_first_and_second_end() {
    let xs = |tips: Vec<Vec2>| tips.iter().map(|tip| (tip.x * 1e6).round() / 1e6).collect::<Vec<_>>();
    for flip in [1.0, -1.0] {
        let points = [[0.0, 0.0], [30.0 * flip, 0.0], [70.0 * flip, 0.0]];
        let chain = DimensionKind::Chain { points: Vec::new(), direction: LinearDirection::Horizontal };
        let drawn = ended(chain, &points, 0.0, &[30.0, 40.0]);
        let (first, second) = (xs(tips_at(&drawn, LineEnd::First)), xs(tips_at(&drawn, LineEnd::Second)));
        assert_eq!((first.len(), second.len()), (2, 2));
        assert_eq!(second[0], first[1], "both links mark the point they share");
        assert!(close(second[0] - first[0], 30.0 * flip) && close(second[1] - first[1], 40.0 * flip), "{first:?} {second:?}");

        let baseline = DimensionKind::Baseline { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal };
        let drawn = ended(baseline, &points, 0.0, &[30.0, 70.0]);
        let (first, second) = (xs(tips_at(&drawn, LineEnd::First)), xs(tips_at(&drawn, LineEnd::Second)));
        assert_eq!(first[0], first[1], "both start at the origin");
        assert!(close(second[0] - first[0], 30.0 * flip) && close(second[1] - first[1], 70.0 * flip), "{first:?} {second:?}");
    }
}

/// A diameter's first end is the rim nearest its text; a radius has no second end.
#[test]
fn a_diameters_first_end_is_the_rim_nearest_its_text() {
    let points = [[0.0, 0.0], [20.0, 0.0], [-20.0, 0.0], [20.0, 0.0]];
    let centre = view_at("1:1").to_paper(Vec3::new(0.0, 0.0, 0.0));
    let across = ended(DimensionKind::Radial { edge: edge(), diameter: true, linear: None }, &points, 0.0, &[]);
    let (first, second) = (tips_at(&across, LineEnd::First), tips_at(&across, LineEnd::Second));
    assert_eq!((first.len(), second.len()), (1, 1));
    assert!(first[0].x > centre.x && second[0].x < centre.x, "an unplaced text is up and to the right: {first:?} {second:?}");
    let radius = ended(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }, &points, 0.0, &[]);
    assert_eq!((tips_at(&radius, LineEnd::First).len(), tips_at(&radius, LineEnd::Second).len()), (1, 0));
}

/// A group's lines, each point by point, and its arrowheads' tips.
fn parts(group: &Group) -> (Vec<Vec<Vec2>>, Vec<Vec2>) {
    let (mut lines, mut tips) = (Vec::new(), Vec::new());
    for item in &group.items {
        match item {
            Item::Stroke { path, .. } => {
                let mut line = vec![path[0].start()];
                line.extend(path.iter().map(|seg| seg.end()));
                lines.push(line);
            }
            Item::Fill { region } => tips.push(region.outer.segs[0].start()),
            Item::Text(_) | Item::Rule { .. } | Item::Picture(_) => {}
        }
    }
    (lines, tips)
}

/// The box round a fill's corners.
fn fill_box(item: &Item) -> Aabb2 {
    let Item::Fill { region } = item else { panic!("not a fill") };
    region.outer.segs.iter().fold(Aabb2::EMPTY, |all, seg| all.union(&seg.bounds()))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// The same edge at three scales: its arrows' tips are its length apart at the view's scale, and
/// its arrowheads, its gap, its overshoot and its offset are the same on paper.
#[test]
fn a_dimension_is_the_same_size_on_paper_at_any_scale() {
    for (scale, factor) in [("1:1", 1.0), ("1:2", 0.5), ("1:5", 0.2)] {
        let group = drawn(length(LinearDirection::Aligned), 10.0, &[[0.0, 30.0], [80.0, 30.0]], "80.00", scale);
        assert_eq!((group.object, group.kind), (7, ObjectKind::Dimension));
        let (lines, tips) = parts(&group);
        assert_eq!(tips.len(), 2, "{scale}");
        let top = 30.0 * factor;
        assert!(tips.iter().all(|t| close(t.y, top + 10.0)), "{scale}: {tips:?}");
        assert!(close(tips[1].dist(tips[0]), 80.0 * factor), "{scale}: {tips:?}");
        // The two extension lines: 1 clear of the edge, 2 past the dimension line.
        let upright: Vec<&Vec<Vec2>> = lines.iter().filter(|l| close(l[0].x, l[1].x)).collect();
        assert_eq!(upright.len(), 2, "{scale}: {lines:?}");
        for line in upright {
            assert!(close(line[0].y, top + 1.0) && close(line[1].y, top + 12.0), "{scale}: {line:?}");
        }
        // Each arrowhead is the arrow's own size: as long as it is, and as wide as its point opens there.
        let Terminator::Arrow { length_mm, angle, .. } = ARROW else { panic!("a dimension's arrowhead is an arrow") };
        let wide = 2.0 * length_mm * (angle / 2.0).det_tan();
        for item in group.items.iter().filter(|item| matches!(item, Item::Fill { .. })) {
            let size = fill_box(item);
            assert!(close(size.max.x - size.min.x, length_mm) && close(size.max.y - size.min.y, wide), "{scale}: {size:?}");
        }
    }
}

/// The arrows sit inside when the span holds them and the text, and outside pointing in when it
/// doesn't. Inside, the line stops at their bases; the tips stay the span apart either way.
#[test]
fn arrows_go_inside_or_outside_by_the_span() {
    let kind = || length(LinearDirection::Horizontal);
    let wide = drawn(kind(), 10.0, &[[0.0, 0.0], [40.0, 0.0]], "40.00", "1:1");
    let (lines, tips) = parts(&wide);
    let line = lines.iter().find(|l| close(l[0].y, l[1].y)).unwrap();
    assert!(close(line[0].x, 3.0) && close(line[1].x, 37.0), "stops at the bases: {line:?}");
    assert!(close(tips[0].x, 0.0) && close(tips[1].x, 40.0), "{tips:?}");

    let tight = drawn(kind(), 10.0, &[[0.0, 0.0], [5.0, 0.0]], "5.00", "1:1");
    let (lines, tips) = parts(&tight);
    let line = lines.iter().find(|l| close(l[0].y, l[1].y)).unwrap();
    assert!(line[0].x < 0.0 && line[1].x > 5.0, "tails outside: {line:?}");
    assert!(close(tips[0].x, 0.0) && close(tips[1].x, 5.0), "{tips:?}");
}

/// Offsets: zero is on what it measures, with no extension lines; the sign is the side, whichever
/// way round the edge's ends are.
#[test]
fn an_offset_says_which_side_whichever_way_round_the_points_are() {
    let line_y = |offset: f64, a: [f64; 2], b: [f64; 2]| parts(&drawn(length(LinearDirection::Aligned), offset, &[a, b], "1", "1:1")).1[0].y;
    let (a, b) = ([0.0, 0.0], [50.0, 0.0]);
    for (offset, y) in [(10.0, 10.0), (-10.0, -10.0)] {
        assert!(close(line_y(offset, a, b), y) && close(line_y(offset, b, a), y), "{offset}");
    }
    // Upright: positive is to the left.
    let upright = parts(&drawn(length(LinearDirection::Aligned), 10.0, &[[0.0, 50.0], [0.0, 0.0]], "1", "1:1")).1;
    assert!(upright.iter().all(|t| close(t.x, -10.0)), "{upright:?}");
    let flat = drawn(length(LinearDirection::Aligned), 0.0, &[a, b], "1", "1:1");
    assert_eq!(parts(&flat).0.len(), 1, "only the dimension line");
    // An offset smaller than the gap: the extension lines stay whole, the dimension line still stops
    // at the arrows' bases.
    let (lines, _) = parts(&drawn(length(LinearDirection::Aligned), 0.5, &[a, b], "1", "1:1"));
    assert!(lines.iter().any(|l| close(l[0].x, 3.0) && close(l[1].x, 47.0)), "{lines:?}");
    assert_eq!(lines.iter().filter(|l| close(l[0].x, l[1].x)).count(), 2, "{lines:?}");
}

/// A horizontal dimension of a slanted edge, and one along a direction of the view.
#[test]
fn a_line_runs_in_its_dimensions_direction() {
    let slant = [[0.0, 0.0], [30.0, 40.0]];
    let tips = parts(&drawn(length(LinearDirection::Horizontal), 5.0, &slant, "1", "1:1")).1;
    assert!(close(tips[0].y, tips[1].y) && close(tips[1].x - tips[0].x, 30.0), "{tips:?}");
    let tips = parts(&drawn(length(LinearDirection::Vertical), 5.0, &slant, "1", "1:1")).1;
    assert!(close(tips[0].x, tips[1].x) && close((tips[1].y - tips[0].y).abs(), 40.0), "{tips:?}");
    let along = LinearDirection::Along(Vec2::new(0.0, 2.0));
    let tips = parts(&drawn(length(along), 5.0, &slant, "1", "1:1")).1;
    assert!(close(tips[0].x, tips[1].x), "{tips:?}");
    // A direction of no length, and an aligned line whose ends are one point, have no place.
    let none = |kind, points: &[[f64; 2]]| laid(&dimension(kind, 5.0, TextPlace::Centred), &read(points, "1"), &view_at("1:1"));
    assert!(none(length(LinearDirection::Along(Vec2::ZERO)), &slant).is_none());
    assert!(none(length(LinearDirection::Aligned), &[[1.0, 1.0], [1.0, 1.0]]).is_none());
}

/// An angle's two lines meet where they cross, even when they stop short of it; its arrows are the
/// offset from there, on the rays either side of the smaller angle, or with `other_side` the larger.
#[test]
fn an_angle_is_drawn_at_the_point_its_lines_meet() {
    let kind = |other_side| DimensionKind::Angle { a: arm(), b: arm(), reading: Reading::Projected, other_side };
    let square = [[10.0, 0.0], [50.0, 0.0], [0.0, 10.0], [0.0, 50.0]];
    let tips = parts(&drawn(kind(false), 20.0, &square, "90", "1:1")).1;
    let mut seen: Vec<(i64, i64)> = tips.iter().map(|t| (t.x.round() as i64, t.y.round() as i64)).collect();
    seen.sort();
    assert_eq!(seen, vec![(0, 20), (20, 0)]);

    // Rays 60 degrees apart; the larger angle takes one of them round to 120.
    let (c, s) = (0.5, 3f64.sqrt() / 2.0);
    let sixty = [[0.0, 0.0], [50.0, 0.0], [0.0, 0.0], [50.0 * c, 50.0 * s]];
    for (other_side, degrees) in [(false, 60.0_f64), (true, 120.0)] {
        let tips = parts(&drawn(kind(other_side), 20.0, &sixty, "1", "1:1")).1;
        assert!(tips.iter().all(|t| close(t.len(), 20.0)), "{tips:?}");
        let between = (tips[0].dot(tips[1]) / 400.0).clamp(-1.0, 1.0).det_acos();
        assert!((between - degrees.to_radians()).abs() < 1e-9, "{other_side}: {tips:?}");
    }

    // Parallel lines never meet; nearly parallel ones meet far away, and still lay out.
    let parallel = [[0.0, 0.0], [50.0, 0.0], [0.0, 10.0], [50.0, 10.0]];
    assert!(laid(&dimension(kind(false), 20.0, TextPlace::Centred), &read(&parallel, "0"), &view_at("1:1")).is_none());
    let nearly = [[0.0, 0.0], [50.0, 0.0], [0.0, 10.0], [50.0, 10.0 + 1e-7]];
    let far = drawn(kind(false), 20.0, &nearly, "0", "1:1");
    assert!(!far.items.is_empty());
}

/// A hole's diameter has an arrow on each side of its rim; a radius one, on the arc's middle.
#[test]
fn a_radial_dimensions_arrows_sit_on_its_rim() {
    let hole = DimensionKind::Radial { edge: edge(), diameter: true, linear: None };
    let circle = [[0.0, 0.0], [6.0, 0.0], [-6.0, 0.0], [6.0, 0.0]];
    let tips = parts(&drawn(hole, 10.0, &circle, "Ã˜12.00", "1:2")).1;
    assert_eq!(tips.len(), 2);
    assert!(tips.iter().all(|t| close(t.len(), 3.0)), "at 1:2: {tips:?}");
    assert!(close((tips[0] + tips[1]).len(), 0.0), "opposite: {tips:?}");

    // A quarter arc from east to north: its arrow is on the arc's middle.
    let fillet = DimensionKind::Radial { edge: edge(), diameter: false, linear: None };
    let (r, m) = (5.0, 5.0 * FRAC_1_SQRT_2);
    let tips = parts(&drawn(fillet.clone(), 10.0, &[[0.0, 0.0], [r, 0.0], [m, m], [0.0, r]], "R5.00", "1:1")).1;
    assert_eq!(tips.len(), 1);
    assert!(close(tips[0].x, m) && close(tips[0].y, m), "{tips:?}");
    // The same arc read the other way round.
    let back = parts(&drawn(fillet, 10.0, &[[0.0, 0.0], [0.0, r], [m, m], [r, 0.0]], "R5.00", "1:1")).1;
    assert!(close(back[0].x, m) && close(back[0].y, m), "{back:?}");
}

/// A diameter shown as a linear dimension runs between its circle's two sides along its way: across
/// for horizontal, up for vertical, slanted along a way, its offset from the circle's centre, its
/// text the diameter's; a way of no length has no place. Dragged, its text and its line go where
/// they are dragged, as a length's do.
#[test]
fn a_linear_diameter_runs_between_its_circles_two_sides() {
    let shown = |way| DimensionKind::Radial { edge: edge(), diameter: true, linear: Some(way) };
    // A hole of radius 6 round (10, 20): its centre, then its rim read from east round to east.
    let hole = [[10.0, 20.0], [16.0, 20.0], [4.0, 20.0], [16.0, 20.0]];
    let group = drawn(shown(LinearDirection::Horizontal), 10.0, &hole, "\u{d8}12.00", "1:1");
    let tips = parts(&group).1;
    assert_eq!(tips.len(), 2);
    let xs = (tips[0].x.min(tips[1].x), tips[0].x.max(tips[1].x));
    assert!(close(xs.0, 4.0) && close(xs.1, 16.0) && close(tips[0].y, 30.0) && close(tips[1].y, 30.0), "{tips:?}");
    assert_eq!(runs(&group)[0].text, "\u{d8}12.00");
    let tips = parts(&drawn(shown(LinearDirection::Vertical), 10.0, &hole, "\u{d8}12.00", "1:1")).1;
    let ys = (tips[0].y.min(tips[1].y), tips[0].y.max(tips[1].y));
    assert!(close(ys.0, 14.0) && close(ys.1, 26.0) && close(tips[0].x, 0.0) && close(tips[1].x, 0.0), "{tips:?}");
    let slant = Vec2::new(3.0, 4.0);
    let tips = parts(&drawn(shown(LinearDirection::Along(slant)), 10.0, &hole, "\u{d8}12.00", "1:1")).1;
    let across = tips[1] - tips[0];
    assert!(close(across.len(), 12.0) && close(across.normalized().unwrap().dot(slant * 0.2).abs(), 1.0), "{tips:?}");
    let none = laid(&dimension(shown(LinearDirection::Along(Vec2::ZERO)), 10.0, TextPlace::Centred), &read(&hole, "1"), &view_at("1:1"));
    assert!(none.is_none(), "a way of no length");

    let (frame, fonts) = (view_at("1:1"), PaperFonts::new("", "en", true));
    let (d, r) = (dimension(shown(LinearDirection::Horizontal), 10.0, TextPlace::Centred), read(&hole, "\u{d8}12.00"));
    let after = |drag: Drag| {
        let (offset_mm, text) = dragged(&d, &r, &frame, 0.0, None, TextDirection::Aligned, &fonts, ViewShape::default(), drag, TEXT_MM)
            .unwrap_or_else(|why| panic!("{drag:?}: {why:?}"));
        laid(&Dimension { offset_mm, text, ..d.clone() }, &r, &frame).unwrap().layout
    };
    for p in [Vec2::new(10.0, 40.0), Vec2::new(25.0, 5.0), Vec2::new(-3.0, 18.0)] {
        assert!(box_centre(&after(Drag::Text(p))).dist(p) < 1e-9, "{p:?}");
        assert!(off_the_line(&after(Drag::Line(p)), p) < 1e-9, "{p:?}");
    }
}

/// The visible round runs from south to east. Its radius must point at the part
/// even when the same leader on an ordinary arc would need an extension (#33836).
#[test]
fn a_turned_parts_radius_points_at_the_round_whichever_side_the_text_is_on() {
    let m = 3.0 * FRAC_1_SQRT_2;
    let resolved = read(&[[0.0, 0.0], [0.0, -3.0], [m, -m], [3.0, 0.0]], "R3.00");
    let frame = view_at("1:1");
    let draw = |kind, at| laid(&dimension(kind, 10.0, TextPlace::At(at)), &resolved, &frame).unwrap();
    let round = |at| draw(DimensionKind::Torus { face: face() }, at);
    let arc = |at| draw(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }, at);

    // At 315 degrees the leader already lands on the round.
    let clear = [22.0 * FRAC_1_SQRT_2, -22.0 * FRAC_1_SQRT_2];
    assert_eq!(round(clear).layout, arc(clear).layout);
    // A pick at the start can round just past it. Drop only the extension, keeping the hit.
    let start = [-1e-10, -22.0];
    let mut expected = arc(start).layout;
    expected.lines.retain(|(role, _)| *role != LineRole::Extension);
    assert_eq!(round(start).layout, expected);
    let inside = [0.001, -22.0];
    assert_eq!(round(inside).layout, arc(inside).layout);
    // At 225 degrees both rays miss. From (-16, 12) the opposite ray hits at (2.4, -1.8).
    for (at, expected) in [([-clear[0], clear[1]], Vec2::new(m, -m)), ([-16.0, 12.0], Vec2::new(2.4, -1.8))] {
        let paper = round(at);
        let layout = &paper.layout;
        let ordinary = arc(at).layout;
        assert_eq!(layout.text_boxes, ordinary.text_boxes);
        assert_eq!(lines_as(&ordinary, LineRole::Extension).len(), 1);
        assert!(lines_as(layout, LineRole::Extension).is_empty(), "{layout:?}");
        let (lines, tips) = parts(&paper.group);
        assert!(same_points(&tips, &[expected]), "{tips:?}");
        // On an R3 round at 1:1 the 3 mm arrowhead starts at the centre.
        assert!(lines.len() == 1 && lines[0].iter().any(|p| p.dist(Vec2::ZERO) < 1e-9), "{lines:?}");
        let [(tip, dir)] = layout.arrows.as_slice() else { panic!("{layout:?}") };
        assert!(same_points(&[*tip, *dir], &[expected, expected / 3.0]));
    }

    // Text at the centre leaves only the outside leg. Do not run back through the head.
    let centred = |kind| laid(&dimension(kind, -3.0, TextPlace::At([0.0, 0.0])), &resolved, &frame).unwrap();
    let paper = centred(DimensionKind::Torus { face: face() });
    let ordinary = centred(DimensionKind::Radial { edge: edge(), diameter: false, linear: None });
    assert_eq!(paper.layout.text_boxes, ordinary.layout.text_boxes);
    let (lines, tips) = parts(&paper.group);
    let [line] = lines.as_slice() else { panic!("{lines:?}") };
    let [from, to] = line.as_slice() else { panic!("{line:?}") };
    assert!(close(from.dist(*to), GAP_MM) && close(to.dist(tips[0]), ARROW_LEN_MM));
}

fn round_with_end(dim: &Dimension, resolved: &Resolved, frame: &ViewFrame, height: f64, end: EndStyle) -> OnPaper {
    round_in_group(dim, resolved, frame, height, end, LineGroup::DEFAULT)
}

fn round_in_group(dim: &Dimension, resolved: &Resolved, frame: &ViewFrame, height: f64, end: EndStyle, group: LineGroup) -> OnPaper {
    let fonts = PaperFonts::new("", "en", true);
    let ends = [end, EndStyle::None];
    paper_group(dim, resolved, frame, 0.0, None, group, ends, TextDirection::Aligned, &fonts, ViewShape::default(), height).unwrap()
}

/// A free end of an open arrow must not touch the incoming stroke. Use
/// the two printed widths and leave out the intended centre shaft.
fn check_open_round(open: &OnPaper, filled: &OnPaper) {
    assert_eq!(open.layout.arrows, filled.layout.arrows);
    assert_eq!(open.layout.lines, filled.layout.lines);
    assert_eq!(open.layout.text_boxes, filled.layout.text_boxes);
    let [Item::Stroke { path, width_mm, .. }, Item::Stroke { path: head, width_mm: pen, .. }, ..] = open.group.items.as_slice() else {
        panic!("expected the leader and the two arms");
    };
    let [left, right] = head.as_slice() else { panic!("{head:?}") };
    let (shaft, incoming) = path.split_last().unwrap();
    assert!(shaft.end().dist(left.end()) < 1e-9 && shaft.end().dist(right.start()) < 1e-9);
    let base = (left.start() + right.end()) * 0.5;
    let (lines, tips) = parts(&filled.group);
    assert!(path[0].start().dist(lines[0][0]) < 1e-9);
    assert!(lines[0].last().unwrap().dist(base) < 1e-9 && tips[0].dist(shaft.end()) < 1e-9);
    for corner in [left.start(), right.end()] {
        for segment in incoming {
            assert!(segment.distance_to(corner) > (width_mm + pen) * 0.5, "{corner:?} {path:?}");
        }
    }
}

/// A 1 mm round on paper is shorter than the arrow. Keep the point of
/// contact and leave room for the open arms when the radius misses the label.
#[test]
fn a_small_round_keeps_its_printed_leader() {
    for (r, scale, label) in [(1.0, "1:1", "R1.00"), (2.0, "1:2", "R2.00")] {
        let m = r * FRAC_1_SQRT_2;
        let resolved = read(&[[0.0, 0.0], [0.0, r], [-m, m], [-r, 0.0]], label);
        let frame = view_at(scale);
        let at = |degrees: f64| Vec2::from_angle(degrees.to_radians()) * 11.0;
        let clear = Vec2::new(-15.0, 15.0);
        for pick in [clear, Vec2::new(-20.0, -7.0), at(200.0), at(235.0), at(240.0)] {
            let draw = |kind, end| {
                let dim = dimension(kind, 10.0, TextPlace::At([pick.x, pick.y]));
                round_with_end(&dim, &resolved, &frame, TEXT_MM, end)
            };
            let round = |style| draw(DimensionKind::Torus { face: face() }, style);
            let arc = |style| draw(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }, style);
            if pick == clear {
                for end in [EndStyle::OpenArrow, EndStyle::FilledArrow] {
                    let (round, arc) = (round(end), arc(end));
                    assert_eq!(round.layout, arc.layout);
                    assert_eq!(round.group.items, arc.group.items);
                }
                continue;
            }
            let filled = round(EndStyle::FilledArrow);
            let open = round(EndStyle::OpenArrow);
            check_open_round(&open, &filled);
            let layout = &filled.layout;
            assert_eq!(layout.text_boxes, arc(EndStyle::FilledArrow).layout.text_boxes);
            assert!(lines_as(layout, LineRole::Extension).is_empty());
            let tip = Vec2::new(-FRAC_1_SQRT_2, FRAC_1_SQRT_2);
            let (lines, tips) = parts(&filled.group);
            assert!(same_points(&tips, &[tip]), "{tips:?}");
            let text = layout.text_boxes[0].into_iter().collect::<Aabb2>();
            assert!(!lines[0].windows(2).any(|p| crosses_inside(p[0], p[1], &text)));
            let path = lines_as(layout, LineRole::Dimension)[0];
            assert!(same_points(&parts(&open.group).0[0], path));
            if pick == at(200.0) || pick == Vec2::new(-20.0, -7.0) {
                assert!(close(path[0].y, text.max.y + GAP_MM));
                let &[_, turn, base] = lines[0].as_slice() else { panic!("{lines:?}") };
                assert!(base.dist(tip * 4.0) < 1e-9 && (base - turn).dot(tip - base) > 0.0);
            }
        }
    }
}

/// Even inside the usual text gap a short stroke must reach the back of the
/// head. With the text farther down the original approach already does (#33836).
#[test]
fn a_round_keeps_a_visible_stroke_behind_the_head_in_a_tight_gap() {
    let m = FRAC_1_SQRT_2;
    let resolved = read(&[[0.0, 0.0], [0.0, 1.0], [-m, m], [-1.0, 0.0]], "R1.00");
    let frame = view_at("1:1");
    let tip = Vec2::new(-m, m);
    let base = tip * -2.0;
    for (y, tight) in [(-3.75, true), (-6.0, false), (-12.0, false)] {
        let dim = |kind| dimension(kind, Vec2::new(-0.25, y).len() - 1.0, TextPlace::At([-0.25, y]));
        let arc = laid(&dim(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }), &resolved, &frame).unwrap();
        let text = arc.layout.text_boxes[0].into_iter().collect::<Aabb2>();
        assert_eq!(text.inflated(GAP_MM).contains(base), tight);
        for end in [EndStyle::OpenArrow, EndStyle::FilledArrow] {
            let paper = round_with_end(&dim(DimensionKind::Torus { face: face() }), &resolved, &frame, TEXT_MM, end);
            let (lines, _) = parts(&paper.group);
            let from = if tight {
                Vec2::new(1.0 + m, -1.0 - m)
            } else if y == -6.0 {
                Vec2::new(3.25, -3.25)
            } else {
                lines_as(&arc.layout, LineRole::Dimension)[0][1]
            };
            assert!(from.y > text.max.y && (from - base).dot(tip) < 0.0);
            let expected = match (end, y != -12.0) {
                (EndStyle::OpenArrow, true) => vec![from, tip],
                (EndStyle::OpenArrow, false) => vec![from, base, tip],
                _ => vec![from, base],
            };
            assert!(same_points(&lines[0], &expected), "{lines:?}");
        }
    }
}

/// At 1:2 the R1 leader turns near the arrow base. Reusing the old text end can
/// cut the last zero of the tolerance or enter the head from the side (#33836).
#[test]
fn a_small_round_keeps_the_text_end_when_the_leader_clears_the_label_and_head() {
    let m = FRAC_1_SQRT_2;
    let top = read(&[[0.0, 0.0], [m, m], [0.0, 1.0], [-m, m]], "R1.00 ±0.10");
    let left = read(&[[0.0, 0.0], [0.0, 1.0], [-m, m], [-1.0, 0.0]], "R1.00 ±0.10");
    let frame = view_at("1:2");
    for (resolved, tip, y, crosses, crosses_head) in [
        (&top, Vec2::Y * 0.5, -12.0, false, false),
        (&top, Vec2::Y * 0.5, -5.0, false, true),
        (&top, Vec2::Y * 0.5, -4.0, true, true),
        (&left, Vec2::new(-m, m) * 0.5, -4.0, false, true),
        (&left, Vec2::new(-m, m) * 0.5, -3.0, true, true),
    ] {
        let base = tip * -5.0; // 3 mm back from the tip, 2.5 mm past the centre.
        let offset = Vec2::new(-15.5, y).len() - 0.5;
        let dim = |kind| dimension(kind, offset, TextPlace::At([-15.5, y]));
        let round = dim(DimensionKind::Torus { face: face() });
        let paper = laid(&round, resolved, &frame).unwrap();
        check_open_round(&round_with_end(&round, resolved, &frame, TEXT_MM, EndStyle::OpenArrow), &paper);
        let ordinary = laid(&dim(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }), resolved, &frame).unwrap().layout;
        assert_eq!(paper.layout.text_boxes, ordinary.text_boxes);
        assert!(lines_as(&paper.layout, LineRole::Extension).is_empty());
        let text = paper.layout.text_boxes[0].into_iter().collect::<Aabb2>();
        let end = lines_as(&ordinary, LineRole::Dimension)[0][1];
        assert_eq!(crosses_inside(end, base, &text), crosses);
        let (lines, tips) = parts(&paper.group);
        assert!(same_points(&tips, &[tip]));
        let [line] = lines.as_slice() else { panic!("{lines:?}") };
        let &[.., from, to] = line.as_slice() else { panic!("{line:?}") };
        assert!(!line.windows(2).any(|p| crosses_inside(p[0], p[1], &text)) && close(to.dist(tip), ARROW_LEN_MM));
        if crosses_head {
            assert!((to - from).dot(tip - to) >= 0.0, "{line:?}");
        } else {
            assert!(same_points(line, &[end, base]));
        }
    }
}

/// If the small round's base also lies in the text gap, clipping would erase
/// the line. Approach the same tip from outside only for an actual crossing.
#[test]
fn a_small_round_keeps_a_visible_leader_when_the_base_is_in_the_gap() {
    let m = FRAC_1_SQRT_2;
    let resolved = read(&[[0.0, 0.0], [m, m], [0.0, 1.0], [-m, m]], "R1.00 ±0.10");
    for (y, base_y) in [(-5.0, -2.5), (-3.0, 3.5)] {
        let offset = Vec2::new(-14.75, y).len() - 0.5;
        let dim = dimension(DimensionKind::Torus { face: face() }, offset, TextPlace::At([-14.75, y]));
        let paper = laid(&dim, &resolved, &view_at("1:2")).unwrap();
        let text = paper.layout.text_boxes[0].into_iter().collect::<Aabb2>();
        assert!(text.inflated(GAP_MM).contains(Vec2::new(0.0, -2.5)));
        let (lines, tips) = parts(&paper.group);
        assert!(same_points(&tips, &[Vec2::new(0.0, 0.5)]));
        let [line] = lines.as_slice() else { panic!("{lines:?}") };
        assert!(line.last().unwrap().dist(Vec2::new(0.0, base_y)) < 1e-9, "{line:?}");
        assert!(!line.windows(2).any(|p| crosses_inside(p[0], p[1], &text)));
    }
}

/// Check the printed caps against the last digit, which can extend below the baseline.
fn shoulder_at(r: f64, at: Vec2, height: f64, group: LineGroup) -> OnPaper {
    let m = r * FRAC_1_SQRT_2;
    let shoulder = read(&[[0.0, 0.0], [0.0, -r], [m, -m], [r, 0.0]], &format!("R{r:.2}"));
    let dim = dimension(DimensionKind::Torus { face: face() }, at.len() - r, TextPlace::At([at.x, at.y]));
    let draw = |end| round_in_group(&dim, &shoulder, &view_at("1:1"), height, end, group);
    let filled = draw(EndStyle::FilledArrow);
    let open = draw(EndStyle::OpenArrow);
    check_open_round(&open, &filled);
    assert!(lines_as(&filled.layout, LineRole::Extension).is_empty());
    let text = filled.layout.text_boxes[0].into_iter().collect::<Aabb2>();
    assert!(at.dist((text.min + text.max) * 0.5) < 1e-9);
    let [Item::Stroke { path, width_mm, .. }, Item::Stroke { path: arms, .. }, ..] = open.group.items.as_slice() else { panic!() };
    let caps = [path[0].start(), arms[0].start(), arms[1].end()];
    let text = runs(&open.group);
    let [run] = text.as_slice() else { panic!() };
    let font = solidcraft_geom::paper::text::font_in(&open.fonts, &run.font).unwrap();
    for outline in run.outlines(font) {
        for cap in caps {
            assert!(outline.segs.iter().all(|s| s.distance_to(cap) > width_mm * 0.5), "{at:?}, {cap:?}");
        }
    }
    filled
}

#[test]
fn a_rounds_printed_caps_clear_the_last_digit() {
    for y in [1.9, 2.0, 2.05, 2.125, 2.15, 2.2, 2.225, 2.25, 2.75] {
        let paper = shoulder_at(3.0, Vec2::new(-5.5, y), TEXT_MM, LineGroup::DEFAULT);
        if y >= 2.225 {
            // A clear straight radius keeps its original endpoints.
            let gap = (y - TEXT_MM * 0.5) * 0.5;
            assert!(same_points(&parts(&paper.group).0[0], &[Vec2::new(-gap, gap), Vec2::ZERO]));
        }
    }
    // A thicker pen can clear the nominal box but still reach the zero.
    for y in [1.775, 1.8, 2.25] {
        shoulder_at(3.0, Vec2::new(-4.7, y), 2.5, LineGroup::Mm1);
    }
}

/// When an open arm touches a digit, a straight radius still fits inside the
/// arc. A quarter millimetre higher the original approach already fits.
#[test]
fn a_small_round_checks_the_open_arms_even_on_a_straight_approach() {
    for (r, x) in [(1.0, -7.5), (1.25, -7.0), (1.5, -6.5)] {
        for y in [3.25, 3.0] {
            let at = Vec2::new(x, y);
            let paper = shoulder_at(r, at, TEXT_MM, LineGroup::DEFAULT);
            let (lines, tips) = parts(&paper.group);
            let [tip] = tips.as_slice() else { panic!("{tips:?}") };
            assert!(close(tip.len(), r) && tip.x > EPS && tip.y < -EPS);
            let &[from, base] = lines[0].as_slice() else { panic!("{lines:?}") };
            assert!(close(from.cross(*tip), 0.0) && close(base.cross(*tip), 0.0));
            if y == 3.25 {
                let u = at.normalized().unwrap();
                let from = at - u * (TEXT_MM * 0.5 / u.y + GAP_MM);
                assert!(same_points(&tips, &[-u * r]));
                assert!(same_points(&lines[0], &[from, u * (ARROW_LEN_MM - r)]));
            }
        }
    }
}

/// A straight continuation through the centre is already a hit, even
/// when the user has lined the radius up with a tangent point.
#[test]
fn a_round_keeps_a_straight_continuation_to_either_end() {
    for axis in [Vec2::X, -Vec2::Y] {
        let paper = shoulder_at(3.0, -axis * 22.0, TEXT_MM, LineGroup::DEFAULT);
        let (lines, tips) = parts(&paper.group);
        assert!(same_points(&tips, &[axis * 3.0]));
        assert!(lines[0].iter().all(|p| close(p.cross(axis), 0.0)));
    }
}

#[test]
fn a_round_keeps_its_approach_when_the_label_just_clears_the_base() {
    let printed = |y| parts(&shoulder_at(3.0, Vec2::new(-5.5, y), TEXT_MM, LineGroup::DEFAULT).group);
    let (before, tips) = printed(1.75);
    assert!(same_points(&tips, &[-Vec2::Y * 3.0]));
    for y in [1.775, 1.8, 1.9, 2.05, 2.1, 2.15, 2.2] {
        let (after, moved) = printed(y);
        assert!(same_points(&tips, &moved));
        assert_eq!(before[0].len(), after[0].len(), "{after:?}");
        assert!(before[0].iter().zip(&after[0]).all(|(a, b)| a.dist(*b) < GAP_MM), "{after:?}");
    }
}

/// Both upper arms reach inside the text box. Only the second touches the R.
#[test]
fn a_round_keeps_a_straight_radius_in_the_space_between_glyphs() {
    let r = 1.25;
    let m = r * FRAC_1_SQRT_2;
    let disc = read(&[[0.0, 0.0], [0.0, r], [-m, m], [-r, 0.0]], "R1.25");
    for (at, clear) in [(Vec2::new(4.8, -3.2), true), (Vec2::new(5.4, -3.1), false)] {
        let dim = dimension(DimensionKind::Torus { face: face() }, at.len() - r, TextPlace::At([at.x, at.y]));
        let draw = |end| round_with_end(&dim, &disc, &view_at("1:1"), TEXT_MM, end);
        let filled = draw(EndStyle::FilledArrow);
        check_open_round(&draw(EndStyle::OpenArrow), &filled);
        let (lines, tips) = parts(&filled.group);
        let radial = -at.normalized().unwrap() * r;
        if clear {
            let base = radial * (1.0 - ARROW_LEN_MM / r);
            let edge = at * ((at.y + TEXT_MM * 0.5) / at.y);
            assert!(same_points(&tips, &[radial]));
            assert!(same_points(&lines[0], &[(edge + base) * 0.5, base]));
        } else {
            let [tip] = tips.as_slice() else { panic!("{tips:?}") };
            assert!(close(tip.len(), r) && tip.x < -EPS && tip.y > EPS && tip.dist(radial) > EPS);
            assert!(lines[0].len() == 2 && lines[0].iter().all(|p| close(p.cross(*tip), 0.0)));
        }
    }
}

/// On a turned view the text gap can swallow the entire shaft of an R0.75
/// arrow. A quarter millimetre farther right the existing turn already fits.
#[test]
fn a_round_keeps_a_printed_shaft_when_clipping_leaves_only_the_base() {
    let r = 0.75;
    let at = |degrees: f64| Vec2::from_angle(degrees.to_radians());
    let [a, b, c] = [30.0, 75.0, 120.0].map(|angle| at(angle) * r);
    let disc = read(&[[0.0, 0.0], [a.x, a.y], [b.x, b.y], [c.x, c.y]], "R0.75");
    for x in [7.0, 7.25] {
        let offset = Vec2::new(x, -1.0).len() - r;
        let dim = dimension(DimensionKind::Torus { face: face() }, offset, TextPlace::At([x, -1.0]));
        let draw = |end| round_with_end(&dim, &disc, &view_at("1:1"), TEXT_MM, end);
        let filled = draw(EndStyle::FilledArrow);
        check_open_round(&draw(EndStyle::OpenArrow), &filled);
        let (lines, tips) = parts(&filled.group);
        assert!(same_points(&tips, &[b]));
        let &[from, turn, base] = lines[0].as_slice() else { panic!("{lines:?}") };
        let [Item::Stroke { width_mm, .. }, ..] = filled.group.items.as_slice() else { panic!() };
        let back = r - ARROW_LEN_MM;
        assert!(same_points(&[turn, base], &[at(75.0) * (back - 2.0 * width_mm), at(75.0) * back]));
        let text = filled.layout.text_boxes[0].into_iter().collect::<Aabb2>();
        assert!(text.distance_to(from) > width_mm * 0.5 && !crosses_inside(from, turn, &text));
        if x == 7.25 {
            // The corner is one gap behind the turn and halfway across to the far
            // lower corner of the label. The stroke starts halfway to its left edge.
            let axis = at(75.0);
            let far = Vec2::new(text.max.x, text.min.y);
            let leg = axis.perp() * (far.dot(axis.perp()) * 0.5) - axis * GAP_MM;
            let expected = turn + leg * ((text.min.x - turn.x) * 0.5 / leg.x);
            assert!(from.dist(expected) < 1e-9);
        }
    }
}

/// At 1:2 an R6 leader can reach the middle with each pen width. With the
/// label higher, the original continuation through the centre still fits.
#[test]
fn a_round_keeps_its_leader_at_the_edge_of_the_text_gap() {
    let m = 6.0 * FRAC_1_SQRT_2;
    let resolved = read(&[[-26.0, 2.0], [-26.0, -4.0], [-26.0 + m, 2.0 - m], [-20.0, 2.0]], "R6.00");
    let centre = Vec2::new(-13.0, 1.0);
    let frame = view_at("1:2");
    for (x, y, group) in [
        (-6.0, 2.5, LineGroup::DEFAULT),
        (-6.0, 2.75, LineGroup::DEFAULT),
        (-6.0, 3.0, LineGroup::DEFAULT),
        (-7.0, 2.75, LineGroup::Mm0_25),
        (-7.0, 2.75, LineGroup::DEFAULT),
        (-7.0, 2.75, LineGroup::Mm0_7),
    ] {
        let at = Vec2::new(x, y);
        let pick = centre + at;
        let dim = dimension(DimensionKind::Torus { face: face() }, at.len() - 3.0, TextPlace::At([pick.x, pick.y]));
        let draw = |end| round_in_group(&dim, &resolved, &frame, TEXT_MM, end, group);
        let filled = draw(EndStyle::FilledArrow);
        let open = draw(EndStyle::OpenArrow);
        check_open_round(&open, &filled);
        let (lines, tips) = parts(&filled.group);
        let [line] = lines.as_slice() else { panic!("at {at:?}: {lines:?}") };
        if y == 3.0 {
            assert!(same_points(line, &[Vec2::new(-13.5, 1.25), centre]), "{line:?}");
            assert!(same_points(&tips, &[centre - at.normalized().unwrap() * 3.0]));
        } else {
            let middle = centre + Vec2::new(m, -m) * 0.5;
            assert!(same_points(&tips, &[middle]));
            assert!(line.len() == 2 && line[1].dist(centre) < 1e-9);
            assert!(same_points(&parts(&open.group).0[0], &[line[0], middle]));
        }
    }
}

/// When the incoming line would cross the head, point straight at the middle
/// instead. A nearby clear line still hits its original point on the arc (#33836).
#[test]
fn a_round_prefers_a_straight_radius_only_when_the_leader_would_cross_the_head() {
    let m = FRAC_1_SQRT_2;
    let shoulder = read(&[[0.0, 0.0], [0.0, -6.0], [6.0 * m, -6.0 * m], [6.0, 0.0]], "R6.00");
    for (at, height, from, middle) in [
        ([-4.5, 2.75], TEXT_MM, Vec2::new(-0.5, 0.5), true),
        ([-4.5, 3.0], TEXT_MM, Vec2::new(-0.375, 0.25), false),
        ([-3.0, 2.0], 2.5, Vec2::new(-0.375, 0.375), true),
        ([-3.0, 2.5], 2.5, Vec2::new(-0.3, 0.25), false),
    ] {
        let pick = Vec2::new(at[0], at[1]);
        let tip = if middle { Vec2::new(m, -m) * 3.0 } else { -pick.normalized().unwrap() * 3.0 };
        let draw = |kind, style| {
            let dim = dimension(kind, pick.len() - 3.0, TextPlace::At(at));
            round_with_end(&dim, &shoulder, &view_at("1:2"), height, style)
        };
        let ordinary = draw(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }, EndStyle::FilledArrow);
        let path = if middle { vec![from, tip] } else { vec![from, Vec2::ZERO, tip] };
        for style in [EndStyle::FilledArrow, EndStyle::OpenArrow] {
            let paper = draw(DimensionKind::Torus { face: face() }, style);
            assert_eq!(paper.layout.text_boxes, ordinary.layout.text_boxes);
            assert!(lines_as(&paper.layout, LineRole::Extension).is_empty());
            assert!(same_points(lines_as(&paper.layout, LineRole::Dimension)[0], &path));
            let (lines, tips) = parts(&paper.group);
            if style == EndStyle::FilledArrow {
                assert!(same_points(&tips, &[tip]));
                assert!(same_points(&lines[0], &[from, Vec2::ZERO]), "{at:?} {lines:?}");
            } else {
                assert!(same_points(&lines[0], &path), "{at:?} {lines:?}");
            }
        }
    }
}

/// When the label blocks the middle, the stroke can still reach the base
/// without entering the head. Keep the original bend when it already clears.
#[test]
fn a_round_joins_the_base_from_behind_when_a_straight_radius_wont_fit() {
    let m = FRAC_1_SQRT_2;
    let crown = read(&[[0.0, 0.0], [3.5 * m, 3.5 * m], [0.0, 3.5], [-3.5 * m, 3.5 * m]], "R3.50");
    for x in [6.0, 6.75, 16.0] {
        let at = Vec2::new(x, 5.75);
        let dim = dimension(DimensionKind::Torus { face: face() }, at.len() - 3.5, TextPlace::At([x, at.y]));
        let draw = |style| round_with_end(&dim, &crown, &view_at("1:1"), TEXT_MM, style);
        let filled = draw(EndStyle::FilledArrow);
        let open = draw(EndStyle::OpenArrow);
        check_open_round(&open, &filled);
        let (lines, tips) = parts(&filled.group);
        let tip = tips[0];
        let line = &lines[0];
        let &[from, turn, base] = line.as_slice() else { panic!("{line:?}") };
        assert!(close(tip.len(), 3.5) && tip.y >= 3.5 * m - 1e-9 && close(tip.dist(base), ARROW_LEN_MM));
        assert!(close(tip.cross(base), 0.0));
        let text = filled.layout.text_boxes[0].into_iter().collect::<Aabb2>();
        assert!(!line.windows(2).any(|p| crosses_inside(p[0], p[1], &text)));
        assert!((base - turn).dot(tip - base) > 0.0);
        if x == 16.0 {
            assert!(same_points(&[turn, base, tip], &[Vec2::ZERO, Vec2::Y * 0.5, Vec2::Y * 3.5]));
        }
        assert!(same_points(&parts(&open.group).0[0], &[from, turn, tip]));
    }
}

/// At R1 the label can be entirely in front of the only clear head. Keep
/// the middle when it fits and use the inside of the arc for the other turn.
#[test]
fn a_crowded_round_keeps_the_turn_clear_of_the_arrow() {
    let m = FRAC_1_SQRT_2;
    let round = read(&[[0.0, 0.0], [0.0, -1.0], [m, -m], [1.0, 0.0]], "R1.00");
    for (x, crowded) in [(-7.25, true), (-8.0, false)] {
        let dim = dimension(DimensionKind::Torus { face: face() }, -x - 1.0, TextPlace::At([x, 0.0]));
        let draw = |style| round_with_end(&dim, &round, &view_at("1:1"), TEXT_MM, style);
        let filled = draw(EndStyle::FilledArrow);
        let (lines, tips) = parts(&filled.group);
        let &[_, turn, .., base] = lines[0].as_slice() else { panic!("{lines:?}") };
        let &[tip] = tips.as_slice() else { panic!("{tips:?}") };
        if crowded {
            assert!(tip.dist(Vec2::new(m, -m)) < 1e-9 && base.dist(tip * 4.0) < 1e-9);
            assert!(lines[0].windows(3).all(|w| (w[1] - w[0]).dot(w[2] - w[1]) > 0.0));
        } else {
            assert!(close(tip.len(), 1.0) && tip.x > EPS && tip.y < -EPS);
            assert!(base.dist(tip * (1.0 - ARROW_LEN_MM)) < 1e-9);
            assert!(close(turn.cross(tip), 0.0) && (base - turn).dot(tip - base) > 0.0);
        }
        let open = draw(EndStyle::OpenArrow);
        check_open_round(&open, &filled);
        let mut path = lines[0].clone();
        *path.last_mut().unwrap() = tip;
        assert!(same_points(&parts(&open.group).0[0], &path));
    }
}

/// With the label in front of the head, a wide pen can reach an arm
/// even on the first leg of the leader. Keep the thin pen's clear turn.
#[test]
fn a_crowded_round_leaves_room_for_the_printed_line_on_both_legs() {
    let m = FRAC_1_SQRT_2;
    let round = read(&[[0.0, 0.0], [-m, m], [-1.0, 0.0], [-m, -m]], "R1.00");
    for y in [-0.25, 0.25] {
        let dim = dimension(DimensionKind::Torus { face: face() }, Vec2::new(6.0, y).len() - 1.0, TextPlace::At([6.0, y]));
        for group in [LineGroup::DEFAULT, LineGroup::Mm1_4, LineGroup::Mm2] {
            let draw = |end| round_in_group(&dim, &round, &view_at("1:1"), TEXT_MM, end, group);
            let filled = draw(EndStyle::FilledArrow);
            check_open_round(&draw(EndStyle::OpenArrow), &filled);
            let (lines, tips) = parts(&filled.group);
            assert!(same_points(&tips, &[-Vec2::X]));
            if group == LineGroup::DEFAULT {
                assert!(same_points(&lines[0][1..], &[Vec2::new(-5.0, y.signum()), Vec2::new(-4.0, 0.0)]));
            }
        }
    }
}

/// Just outside the same gap an R3.5 arrow still has a clear 0.5 mm radial
/// stroke. Rounding the base into the gap would turn the arrow around.
#[test]
fn a_round_keeps_a_clear_radial_stroke_next_to_the_gap() {
    let m = 3.5 * FRAC_1_SQRT_2;
    let resolved = read(&[[0.0, 0.0], [-m, m], [-3.5, 0.0], [-m, -m]], "R3.50");
    let at = Vec2::new(-2.5, -2.75 - SAME_POINT_MM / 2.0);
    let dim = dimension(DimensionKind::Torus { face: face() }, at.len() - 3.5, TextPlace::At([at.x, at.y]));
    let paper = laid(&dim, &resolved, &view_at("1:1")).unwrap();
    let (lines, tips) = parts(&paper.group);
    assert!(same_points(&tips, &[Vec2::new(-3.5, 0.0)]));
    let [line] = lines.as_slice() else { panic!("{lines:?}") };
    assert!(same_points(line, &[Vec2::ZERO, Vec2::new(-0.5, 0.0)]), "{line:?}");
}

/// The shoulder's text sits above and left of its centre. At one millimetre on paper, a
/// 3 mm arrow pointing straight through the centre can cover the last digit (#33836).
#[test]
fn a_rounds_arrow_clears_its_own_text_without_moving_it() {
    for (r, scale, label, height, pick, offset) in [
        (3.0, "1:3", "R3.00", 5.0, [-(2.0 + 3.0_f64.sqrt()), 1.0], 10.0),
        (1.0, "1:1", "R1.00", TEXT_MM, [-7.75, 2.125], Vec2::new(-7.75, 2.125).len() - 1.0),
        (1.0, "1:1", "R1.00", TEXT_MM, [-8.0, 2.75], Vec2::new(-8.0, 2.75).len() - 1.0),
        (1.0, "1:1", "R1.00", TEXT_MM, [-9.5, 2.5], Vec2::new(-9.5, 2.5).len() - 1.0),
    ] {
        let m = r * FRAC_1_SQRT_2;
        let resolved = read(&[[0.0, 0.0], [0.0, -r], [m, -m], [r, 0.0]], label);
        let draw = |kind, at| {
            paper_group(
                &dimension(kind, offset, TextPlace::At(at)),
                &resolved,
                &view_at(scale),
                0.0,
                None,
                LineGroup::DEFAULT,
                [EndStyle::default(); 2],
                TextDirection::Aligned,
                &PaperFonts::new("", "en", true),
                ViewShape::default(),
                height,
            )
            .unwrap()
        };
        let round = |at| draw(DimensionKind::Torus { face: face() }, at);
        let arc = |at| draw(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }, at);
        let clear = [1.0, -1.0];
        assert_eq!(round(clear).layout, arc(clear).layout);

        let paper = round(pick);
        let layout = &paper.layout;
        assert_eq!(layout.text_boxes, arc(pick).layout.text_boxes);
        assert!(lines_as(layout, LineRole::Extension).is_empty());
        let text = layout.text_boxes[0].into_iter().collect::<Aabb2>();
        let head = paper.group.items.iter().find(|item| matches!(item, Item::Fill { .. })).unwrap();
        assert!(!fill_box(head).meets(&text), "{layout:?}");
        let [(tip, dir)] = layout.arrows.as_slice() else { panic!("{layout:?}") };
        assert!(close(tip.len(), 1.0) && tip.x >= -1e-9 && tip.y <= 1e-9);
        let path = lines_as(layout, LineRole::Dimension)[0];
        let [.., bend, end] = path.as_slice() else { panic!("{path:?}") };
        assert!(end.dist(*tip) < 1e-9 && close((*end - *bend).normalized().unwrap().dot(*dir), 1.0));
        let (lines, _) = parts(&paper.group);
        let base = *tip - *dir * ARROW_LEN_MM;
        assert!(lines.len() == 1 && lines[0].last().unwrap().dist(base) < 1e-9, "{lines:?}");
    }
}

/// On an enlarged shoulder the centre can lie under the last zero while the arrow is well clear.
/// Only the printed stroke needs a break.
#[test]
fn a_rounds_leader_starts_clear_of_its_text() {
    let m = 3.0 * FRAC_1_SQRT_2;
    let resolved = read(&[[0.0, 0.0], [0.0, -3.0], [m, -m], [3.0, 0.0]], "R3.00");
    let frame = view_at("5:1");
    // At y = 2.25 the capitals clear the centre by just 0.5 mm. Keep that stroke intact.
    for y in [2.25, 1.0] {
        let at = Vec2::new(-3.5, y);
        let draw = |kind| laid(&dimension(kind, at.len() - 15.0, TextPlace::At([at.x, at.y])), &resolved, &frame).unwrap();
        let paper = draw(DimensionKind::Torus { face: face() });
        let ordinary = draw(DimensionKind::Radial { edge: edge(), diameter: false, linear: None });
        assert_eq!(paper.layout.text_boxes, ordinary.layout.text_boxes);
        let dir = -at.normalized().unwrap();
        let tip = dir * 15.0;
        let logical = lines_as(&paper.layout, LineRole::Dimension);
        assert!(logical.len() == 1 && same_points(logical[0], &[Vec2::ZERO, tip]), "{logical:?}");
        let (lines, tips) = parts(&paper.group);
        assert!(same_points(&tips, &[tip]));
        let right = paper.layout.text_boxes[0][1].x;
        let start = if y == 1.0 { dir * ((right + GAP_MM) / dir.x) } else { Vec2::ZERO };
        assert!(lines.len() == 1 && same_points(&lines[0], &[start, tip - dir * ARROW_LEN_MM]), "{lines:?}");
    }
}

/// At 225 degrees the redirected leader can cross the last zero with both ends clear.
/// A little farther out the same leader misses the text, even though it enters the gap.
#[test]
fn a_rounds_leader_breaks_only_where_it_crosses_the_text() {
    let m = 3.0 * FRAC_1_SQRT_2;
    let resolved = read(&[[0.0, 0.0], [0.0, -3.0], [m, -m], [3.0, 0.0]], "R3.00");
    let frame = view_at("5:1");
    let dir = Vec2::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2);
    let tip = dir * 15.0;
    let base = tip - dir * ARROW_LEN_MM;
    for (at, crosses) in [(-5.0, false), (-3.0, true)] {
        let draw = |kind| laid(&dimension(kind, Vec2::new(at, at).len() - 15.0, TextPlace::At([at, at])), &resolved, &frame).unwrap();
        let paper = draw(DimensionKind::Torus { face: face() });
        assert_eq!(paper.layout.text_boxes, draw(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }).layout.text_boxes);
        let rect = paper.layout.text_boxes[0];
        let top = rect[2].y + GAP_MM;
        let right = rect[1].x + GAP_MM;
        let from = Vec2::new(top, top);
        let logical = lines_as(&paper.layout, LineRole::Dimension);
        assert!(logical.len() == 1 && same_points(logical[0], &[from, Vec2::ZERO, tip]), "{logical:?}");
        let (lines, tips) = parts(&paper.group);
        assert!(same_points(&tips, &[tip]));
        let expected = if crosses { vec![Vec2::new(right, -right), base] } else { vec![from, Vec2::ZERO, base] };
        assert!(lines.len() == 1 && same_points(&lines[0], &expected), "{lines:?}");
    }
}

/// The arrow points up to y = 10.25 from a base at 7.25. The text gap stops
/// short of the base at y = 4, just reaches it at 4.5 and covers it at 5.
#[test]
fn a_rounds_printed_leader_reaches_the_arrow_past_a_wide_label() {
    let r = 10.25;
    let m = r * FRAC_1_SQRT_2;
    let resolved = read(&[[0.0, 0.0], [m, m], [0.0, r], [-m, m]], "4X R10.25 ±0.10");
    let frame = view_at("1:1");
    for (x, y) in [(-18.0, 4.0), (-20.0, 4.5), (-18.0, 4.5), (-20.0, 5.0), (-18.0, 5.0)] {
        let offset = Vec2::new(x, y).len() - r;
        let draw = |kind| laid(&dimension(kind, offset, TextPlace::At([x, y])), &resolved, &frame).unwrap();
        let paper = draw(DimensionKind::Torus { face: face() });
        let ordinary = draw(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }).layout;
        assert_eq!(paper.layout.text_boxes, ordinary.text_boxes);
        assert!(lines_as(&paper.layout, LineRole::Extension).is_empty());
        let [(tip, dir)] = paper.layout.arrows.as_slice() else { panic!("{:?}", paper.layout.arrows) };
        let base = *tip - *dir * ARROW_LEN_MM;
        let (lines, tips) = parts(&paper.group);
        assert!(same_points(&tips, &[Vec2::new(0.0, r)]), "{tips:?}");
        let [line] = lines.as_slice() else { panic!("{lines:?}") };
        assert!(line.last().unwrap().dist(base) < 1e-9, "at ({x}, {y}): {line:?}, base {base:?}");
        let text = paper.layout.text_boxes[0].into_iter().collect::<Aabb2>();
        assert!(!line.windows(2).any(|p| crosses_inside(p[0], p[1], &text)));
        if y == 4.0 {
            assert!(same_points(line, &[Vec2::new(0.0, 6.75), Vec2::new(0.0, 7.25)]));
        } else if x == -20.0 {
            let end = lines_as(&ordinary, LineRole::Dimension)[0][1];
            assert!(same_points(line, &[end, Vec2::ZERO, Vec2::new(0.0, 7.25)]));
        } else {
            assert!(close(base.y, 13.25), "approach from outside: {line:?}");
        }
    }
}

/// A sphere is drawn as its label says: SÃ˜ as a whole circle's diameter, an arrow each side of its
/// contour; SR as a radius, one arrow on the middle of the arc it reads on.
#[test]
fn a_spheres_size_is_drawn_as_its_label_says() {
    let sphere = || DimensionKind::Sphere { face: face() };
    let lay = |points: &[[f64; 2]], text: &str, label| {
        let r = Resolved { label: Some(label), ..read(points, text) };
        parts(&laid(&dimension(sphere(), 10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group).1
    };
    let whole = [[0.0, 0.0], [10.0, 0.0], [-10.0, 0.0], [10.0, 0.0]];
    let tips = lay(&whole, "SÃ˜20.00", LabelKind::SphericalDiameter);
    assert!(tips.len() == 2 && close((tips[0] + tips[1]).len(), 0.0), "opposite, on the contour: {tips:?}");
    let m = 10.0 * FRAC_1_SQRT_2;
    let dome = [[0.0, 0.0], [10.0, 0.0], [m, m], [0.0, 10.0]];
    let tips = lay(&dome, "SR10.00", LabelKind::SphericalRadius);
    assert!(tips.len() == 1 && close(tips[0].x, m) && close(tips[0].y, m), "{tips:?}");
}

/// A cone is drawn as an angle between its silhouettes, which run out from its apex: its arrows
/// are the offset from the apex, on its own side, 120 degrees apart for a cone of half-angle 60.
#[test]
fn a_cones_angle_is_drawn_between_its_silhouettes() {
    let (c, s) = (0.5, 3f64.sqrt() / 2.0);
    let sides = [[0.0, 0.0], [-50.0 * s, -50.0 * c], [0.0, 0.0], [50.0 * s, -50.0 * c]];
    let tips = parts(&drawn(DimensionKind::Cone { face: face() }, 20.0, &sides, "120.0Â°", "1:1")).1;
    assert!(tips.len() == 2 && tips.iter().all(|t| close(t.len(), 20.0) && t.y < 0.0), "below the apex: {tips:?}");
    let between = (tips[0].dot(tips[1]) / 400.0).clamp(-1.0, 1.0).det_acos();
    assert!((between - 120f64.to_radians()).abs() < 1e-9, "{tips:?}");
}

/// The centre of a group's one line of level text, and whether anything else in the group, or a line
/// from `vertex` out along `rays`, comes into its box. Each piece is checked at 200 points along it.
fn text_crossed(group: &Group, vertex: Vec2, rays: [Vec2; 2]) -> (Vec2, bool) {
    let run = runs(group)[0];
    let half = Vec2::new(measured(&run.text), TEXT_MM) * 0.5;
    let centre = run.origin + half;
    let inside = |p: Vec2| (p.x - centre.x).abs() < half.x && (p.y - centre.y).abs() < half.y;
    let (mut lines, _) = parts(group);
    lines.extend(rays.map(|u| vec![vertex, vertex + u * 100.0]));
    let lines_in =
        lines.iter().flat_map(|l| l.iter().zip(l.iter().skip(1))).any(|(a, b)| (0..=200).any(|i| inside(*a + (*b - *a) * (i as f64 / 200.0))));
    let arrows_in = group.items.iter().filter(|item| matches!(item, Item::Fill { .. })).any(|item| {
        let b = fill_box(item);
        b.max.x > centre.x - half.x && b.min.x < centre.x + half.x && b.max.y > centre.y - half.y && b.min.y < centre.y + half.y
    });
    (centre, lines_in || arrows_in)
}

/// On the 120° sector from 30° to 150° the arc passes the centred value horizontally.
/// Dragging it past either arrow brings a vertical run-on into the value instead (#29390).
#[test]
fn an_angles_arc_and_its_run_on_leave_the_printed_value_clear() {
    let x = 30.0 * 3f64.sqrt();
    let rays = [Vec2::new(x, 30.0), Vec2::new(-x, 30.0)].map(|p| p / 60.0);
    let value = "120.00°";
    let resolved = read(&[[0.0, 0.0], [x, 30.0], [0.0, 0.0], [-x, 30.0]], value);
    let gap = GAP_MM + 0.25 / 2.0; // the default thin stroke's round cap
    for side in [0.0, 1.0, -1.0] {
        let kind = DimensionKind::Angle { a: arm(), b: arm(), reading: Reading::Projected, other_side: true };
        let place = if side == 0.0 { TextPlace::Centred } else { TextPlace::At([side * 40.0, 0.0]) };
        let on = laid(&dimension(kind, 40.0, place), &resolved, &view_at("1:1")).unwrap();
        let (centre, crossed) = text_crossed(&on.group, Vec2::ZERO, rays);
        assert!(!crossed, "{side}: {:?}", on.layout);
        assert_eq!(runs(&on.group)[0].text, value);
        let (lines, tips) = parts(&on.group);
        assert!(same_points(&tips, &rays.map(|ray| ray * 40.0)));
        let arcs = &on.layout.painted_dimension_lines;
        assert_eq!(arcs.len(), 2);
        assert_eq!(&lines[2..], arcs.as_slice());
        if side == 0.0 {
            assert!(centre.dist(Vec2::new(0.0, 40.0)) < 1e-9);
            let stop = measured(value) / 2.0 + gap;
            assert!(close(arcs[0].last().unwrap().x, stop));
            assert!(close(arcs[1][0].x, -stop));
        } else {
            assert!(centre.dist(Vec2::new(side * 40.0, 0.0)) < 1e-9);
            let stop = TEXT_MM / 2.0 + gap;
            assert!(arcs[1].iter().all(|p| p.y >= stop - 1e-9));
            assert!(arcs[1].iter().any(|p| close(p.y, stop)));
        }
    }
}

/// A narrow angle's number that doesn't fit inside it goes outside, beyond the arrow at its
/// counter-clockwise end, a gap past the arrow's tail along the arc's tangent, so neither the part's
/// edges nor the dimension's own lines cross it (#13937): the issue's wedge, a 10Â° corner at 1:1 with its
/// "10.00Â°" 10 mm out. A cone as narrow does the same; a right angle keeps its number in the middle, and a
/// placed number keeps its place.
#[test]
fn a_narrow_angles_number_goes_outside_the_angle() {
    let angle = || DimensionKind::Angle { a: arm(), b: arm(), reading: Reading::Projected, other_side: false };
    let ten = 10f64.to_radians();
    let end = Vec2::from_angle(ten);
    let wedge = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0 * ten.det_tan()], [0.0, 0.0]];
    let group = drawn(angle(), 10.0, &wedge, "10.00Â°", "1:1");
    let (centre, crossed) = text_crossed(&group, Vec2::ZERO, [Vec2::X, end]);
    // From the tip at 10Â°, along the tangent there: a tail of 2 arrows, a gap and the box's half reach.
    let (out, half) = (end.perp(), Vec2::new(measured("10.00Â°"), TEXT_MM) * 0.5);
    let want = end * 10.0 + out * (2.0 * SIZES.arrow + SIZES.gap + half.x * out.x.abs() + half.y * out.y.abs());
    assert!(close(centre.x, want.x) && close(centre.y, want.y), "{centre:?} for {want:?}");
    assert!(!crossed, "{:?}", parts(&group));

    // A cone 10Â° across, its silhouettes running out from its apex: the same.
    let (c, s) = ((ten / 2.0).det_cos(), (ten / 2.0).det_sin());
    let sides = [[0.0, 0.0], [50.0 * c, -50.0 * s], [0.0, 0.0], [50.0 * c, 50.0 * s]];
    let group = drawn(DimensionKind::Cone { face: face() }, 10.0, &sides, "10.0Â°", "1:1");
    let rays = [Vec2::new(c, -s), Vec2::new(c, s)];
    let (centre, crossed) = text_crossed(&group, Vec2::ZERO, rays);
    assert!(!crossed && centre.dot(rays[1].perp()) > 0.0, "beyond the counter-clockwise side: {centre:?} {:?}", parts(&group));

    // A right angle 20 mm out has room: its number stays in the middle.
    let square = [[10.0, 0.0], [50.0, 0.0], [0.0, 10.0], [0.0, 50.0]];
    let (centre, _) = text_crossed(&drawn(angle(), 20.0, &square, "90.00Â°", "1:1"), Vec2::ZERO, [Vec2::X, Vec2::new(0.0, 1.0)]);
    let middle = Vec2::new(1.0, 1.0) * (20.0 * FRAC_1_SQRT_2);
    assert!(close(centre.x, middle.x) && close(centre.y, middle.y), "{centre:?}");

    // A placed number keeps its place in the narrow wedge: the offset out towards it.
    let placed = dimension(angle(), 10.0, TextPlace::At([20.0, 1.0]));
    let group = laid(&placed, &read(&wedge, "10.00Â°"), &view_at("1:1")).unwrap().group;
    let (centre, _) = text_crossed(&group, Vec2::ZERO, [Vec2::X, end]);
    let towards = Vec2::new(20.0, 1.0).normalized().unwrap() * 10.0;
    assert!(close(centre.x, towards.x) && close(centre.y, towards.y), "{centre:?}");
}

/// A chain is one line of frames at one offset: a shared extension line is drawn once, whichever
/// point is further from the line.
#[test]
fn a_chain_is_one_line_with_each_extension_line_once() {
    let kind = DimensionKind::Chain { points: Vec::new(), direction: LinearDirection::Horizontal };
    let member = |text: &str| Member { measured: Measured { value: 1.0, foreshortened: false }, text: text.into() };
    let mut r = read(&[[0.0, 0.0], [10.0, 5.0], [30.0, 0.0], [60.0, 8.0]], "60");
    r.text = None;
    r.members = vec![member("10.00"), member("20.00"), member("30.00")];
    let group = laid(&dimension(kind, 10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group;
    let texts: Vec<&str> = runs(&group).iter().map(|run| run.text.as_str()).collect();
    assert_eq!(texts, ["10.00", "20.00", "30.00"], "each member's own");
    let (lines, tips) = parts(&group);
    let line_y = 4.0 + 10.0;
    assert!(tips.iter().all(|t| close(t.y, line_y)), "{tips:?}");
    assert_eq!(tips.len(), 6);
    let upright = lines.iter().filter(|l| close(l[0].x, l[1].x)).count();
    assert_eq!(upright, 4, "one for each point: {lines:?}");
}

/// A baseline set from (0, 0) to holes at x = 30, 10 and 60 (y = 15), seen at 1:1 with an offset of
/// 10: one dimension from the origin to each, nearest first, their lines at y = 15 + 10 (the
/// outermost point, then the offset), 32 and 39, 7 mm apart, each text a gap above its own line
/// and centred on its span. The origin's extension lines lie along each other: drawn once, the
/// longest. Two targets at one distance stack as two members.
#[test]
fn a_baseline_set_stacks_its_members_nearest_first() {
    let kind = DimensionKind::Baseline { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal };
    let member = |value: f64| Member { measured: Measured { value, foreshortened: false }, text: format!("{value:.2}") };
    let mut r = read(&[[0.0, 0.0], [30.0, 15.0], [10.0, 15.0], [60.0, 15.0]], "60");
    r.text = None;
    r.members = vec![member(30.0), member(10.0), member(60.0)];
    let group = laid(&dimension(kind.clone(), 10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group;
    let texts = runs(&group);
    assert_eq!(texts.iter().map(|run| run.text.as_str()).collect::<Vec<_>>(), ["10.00", "30.00", "60.00"]);
    for (run, (x, line_y)) in texts.iter().zip([(10.0, 25.0), (30.0, 32.0), (60.0, 39.0)]) {
        let start = Vec2::new(x * 0.5 - measured(&run.text) * 0.5, line_y + SIZES.gap);
        assert!(run.origin.dist(start) < 1e-9, "{}: {:?} for {start:?}", run.text, run.origin);
    }
    let (lines, tips) = parts(&group);
    let mut heights: Vec<f64> = tips.iter().map(|t| t.y).collect();
    heights.sort_by(f64::total_cmp);
    assert!(heights.iter().zip([25.0, 25.0, 32.0, 32.0, 39.0, 39.0]).all(|(y, at)| close(*y, at)) && heights.len() == 6, "{tips:?}");
    let upright = |x: f64| lines.iter().filter(|l| l.len() == 2 && close(l[0].x, x) && close(l[1].x, x)).count();
    assert_eq!([upright(0.0), upright(10.0), upright(30.0), upright(60.0)], [1, 1, 1, 1], "{lines:?}");
    let origin_line = lines.iter().find(|l| close(l[0].x, 0.0) && close(l[1].x, 0.0)).unwrap();
    assert!(origin_line.iter().any(|p| p.y > 39.0), "the longest is kept: {origin_line:?}");

    // Below the points: the lines step down from the lowest, the origin.
    let below = laid(&dimension(kind.clone(), -10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group;
    let mut heights: Vec<f64> = parts(&below).1.iter().map(|t| t.y).collect();
    heights.sort_by(f64::total_cmp);
    assert!(heights.iter().zip([-24.0, -24.0, -17.0, -17.0, -10.0, -10.0]).all(|(y, at)| close(*y, at)), "{heights:?}");

    // Two targets at one distance: two members, 7 mm apart, in their order.
    let mut twice = read(&[[0.0, 0.0], [30.0, 15.0], [30.0, 5.0]], "30");
    twice.text = None;
    twice.members = vec![member(30.0), member(30.0)];
    let tips = parts(&laid(&dimension(kind, 10.0, TextPlace::Centred), &twice, &view_at("1:1")).unwrap().group).1;
    let mut heights: Vec<f64> = tips.iter().map(|t| t.y).collect();
    heights.sort_by(f64::total_cmp);
    assert!(heights.iter().zip([25.0, 25.0, 32.0, 32.0]).all(|(y, at)| close(*y, at)) && heights.len() == 4, "{tips:?}");
}

/// An ordinate set from (0, 0) to holes at x = 30, 10 and 60 (y = 15), seen at 1:1 with an offset of
/// 10: no arrows, a leader for each of the four places from a gap off its point up to y = 25 (the
/// outermost point, then the offset), and past each leader's end its number, reading up: 0, 10.00,
/// 30.00 and 60.00, each centred on its leader. None is moved, so none jogs.
#[test]
fn an_ordinate_set_shows_each_number_at_its_leaders_end() {
    let kind = DimensionKind::Ordinate { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal };
    let member = |value: f64| Member { measured: Measured { value, foreshortened: false }, text: format!("{value:.2}") };
    let mut r = read(&[[0.0, 0.0], [30.0, 15.0], [10.0, 15.0], [60.0, 15.0]], "60");
    r.text = None;
    r.members = vec![member(30.0), member(10.0), member(60.0)];
    let group = laid(&dimension(kind.clone(), 10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group;
    let (lines, tips) = parts(&group);
    assert!(tips.is_empty(), "no arrows: {tips:?}");
    let leaders = [(0.0, 0.0), (10.0, 15.0), (30.0, 15.0), (60.0, 15.0)].map(|(x, y)| vec![Vec2::new(x, y + SIZES.gap), Vec2::new(x, 25.0)]);
    assert_eq!(lines.len(), 4, "{lines:?}");
    for leader in &leaders {
        assert!(lines.iter().any(|line| line.len() == 2 && line.iter().zip(leader).all(|(p, q)| p.dist(*q) < 1e-9)), "{leader:?} in {lines:?}");
    }
    let texts = runs(&group);
    assert_eq!(texts.iter().map(|run| run.text.as_str()).collect::<Vec<_>>(), ["0", "10.00", "30.00", "60.00"]);
    for (run, x) in texts.iter().zip([0.0, 10.0, 30.0, 60.0]) {
        assert!(close(run.angle, std::f64::consts::FRAC_PI_2), "{}: reads up, {}", run.text, run.angle);
        // Reading up, its baseline is on its right: a text's height, then the run's start, from the
        // leader's end a gap on.
        let start = Vec2::new(x + TEXT_MM * 0.5, 25.0 + SIZES.gap);
        assert!(run.origin.dist(start) < 1e-9, "{}: {:?} for {start:?}", run.text, run.origin);
    }

    // Below, its leaders run down from a gap under each point to 10 under the lowest, the origin.
    let below = laid(&dimension(kind.clone(), -10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group;
    let ends: Vec<f64> = parts(&below).0.iter().filter_map(|line| line.last().map(|p| p.y)).collect();
    assert!(ends.len() == 4 && ends.iter().all(|y| close(*y, -10.0)), "{ends:?}");
}

/// An ordinate set keeps clear of its view's outline on a turned view too: a 60 x 20 outline (on the
/// view's own axes, from (0, 0)) drawn turned a quarter, a set from (0, 0) to (60, 0), 10 above. Its
/// corners are on the side away from its line, so each leader starts a gap past the outline's far
/// side (y 21) instead of running up the 20 mm sides, and ends 10 past it (y 30): turned with the view,
/// x -21 to -30. A dashed line half a gap past it is hidden and doesn't count. Without the shape, a gap
/// off each corner, as before.
#[test]
fn an_ordinate_leader_on_a_turned_view_starts_past_its_outline() {
    let kind = DimensionKind::Ordinate { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal };
    // Its points as the turned view's frame puts them on paper.
    let mut r = read(&[[0.0, 0.0], [0.0, 60.0]], "60");
    r.text = None;
    r.members = vec![Member { measured: Measured { value: 60.0, foreshortened: false }, text: "60.00".into() }];
    let turned = |p: [f64; 2]| Vec2::new(-p[1], p[0]);
    let corners = [[0.0, 0.0], [60.0, 0.0], [60.0, 20.0], [0.0, 20.0]].map(turned);
    let side = |i: usize| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] };
    let stroke = |path: Vec<Seg2>, pattern| Item::Stroke { path, closed: false, width_mm: 0.5, pattern };
    let hidden = Some(solidcraft_geom::paper::Dashes { lengths_mm: vec![3.0, 1.5], phase_mm: 0.0 });
    let outline = Group {
        object: 8,
        kind: ObjectKind::View,
        items: vec![stroke((0..4).map(side).collect(), None), stroke(vec![Seg2::Line { a: turned([-5.0, 21.5]), b: turned([65.0, 21.5]) }], hidden)],
    };
    let shape = ViewShape { boundary: Some(corners.into_iter().collect()), lines: Some(&outline), neighbours: &[], centre_strokes: &[] };
    let fonts = PaperFonts::new("", "en", true);
    let leaders = |shape| {
        let d = dimension(kind.clone(), 10.0, TextPlace::Centred);
        let mut lines = parts(
            &paper_group(
                &d,
                &r,
                &view_at("1:1"),
                90.0,
                None,
                LineGroup::DEFAULT,
                [EndStyle::default(); 2],
                TextDirection::Aligned,
                &fonts,
                shape,
                TEXT_MM,
            )
            .unwrap()
            .group,
        )
        .0;
        lines.sort_by(|a, b| a[0].y.total_cmp(&b[0].y));
        lines
    };
    let near = |lines: &[Vec<Vec2>], want: [[f64; 2]; 2]| {
        lines.iter().any(|l| l.len() == 2 && l[0].dist(turned(want[0])) < 1e-6 && l[1].dist(turned(want[1])) < 1e-6)
    };
    let clear = leaders(shape);
    assert!(clear.len() == 2 && near(&clear, [[0.0, 21.0], [0.0, 30.0]]) && near(&clear, [[60.0, 21.0], [60.0, 30.0]]), "{clear:?}");
    let unknown = leaders(ViewShape::default());
    assert!(unknown.len() == 2 && near(&unknown, [[0.0, 1.0], [0.0, 10.0]]) && near(&unknown, [[60.0, 1.0], [60.0, 10.0]]), "{unknown:?}");
}

/// A flat pattern dimension to a bend line starts that end's extension line past the flat's outline,
/// as an edge's does, never across the flat from the bend line inside it. A 60 x 20 outline, a bend
/// line at x 40 stopping at y 12, measured from the outline's top left corner, 10 above: the bend's
/// extension line runs up from a gap past the top (y 21), the corner's from a gap past its point (also
/// y 21). The same from a hole at (40, 12) starts a gap past the hole's centre (y 13), as before.
#[test]
fn a_flat_dimension_to_a_bend_line_starts_past_the_flats_outline() {
    let corners = [[0.0, 0.0], [60.0, 0.0], [60.0, 20.0], [0.0, 20.0]].map(|[x, y]| Vec2::new(x, y));
    let outline = Group {
        object: 8,
        kind: ObjectKind::View,
        items: vec![Item::Stroke {
            path: (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect(),
            closed: false,
            width_mm: 0.5,
            pattern: None,
        }],
    };
    let shape = ViewShape { boundary: Some(corners.into_iter().collect()), lines: Some(&outline), neighbours: &[], centre_strokes: &[] };
    let corner = FlatRef::Corner { at: [0.0, 20.0], away: [[-1.0, 0.0], [0.0, 1.0]] };
    let fonts = PaperFonts::new("", "en", true);
    // Where the upright line at x 40 starts: its lower end.
    let start_at_40 = |other: FlatRef| {
        let kind = DimensionKind::FlatDistance { body: "B".into(), a: corner.clone(), b: other, direction: LinearDirection::Horizontal };
        let d = dimension(kind, 10.0, TextPlace::Centred);
        let r = read(&[[0.0, 20.0], [40.0, 12.0]], "40");
        let group = paper_group(
            &d,
            &r,
            &view_at("1:1"),
            0.0,
            None,
            LineGroup::DEFAULT,
            [EndStyle::default(); 2],
            TextDirection::Aligned,
            &fonts,
            shape,
            TEXT_MM,
        )
        .unwrap()
        .group;
        let lines = parts(&group).0;
        let up = lines.iter().find(|l| l.len() == 2 && close(l[0].x, 40.0) && close(l[1].x, 40.0));
        up.map(|l| l[0].y.min(l[1].y)).expect("the extension line at x 40")
    };
    let bend = FlatRef::Bend { at: [40.0, 6.0], along: [0.0, 1.0], apart: None, made: None };
    assert!(close(start_at_40(bend), 21.0), "{}", start_at_40(FlatRef::Bend { at: [40.0, 6.0], along: [0.0, 1.0], apart: None, made: None }));
    let hole = FlatRef::Hole { at: [40.0, 12.0], apart: None, made: None };
    assert!(close(start_at_40(hole.clone()), 13.0), "{}", start_at_40(hole));
}

/// On a view turned other than square, the box round the view on paper stands out past its outline on
/// its own axes. The same 60 x 20 outline turned 45 degrees, its box on paper about 56.6 mm square: the
/// set's line stands 10 past the outline on the view's own axes (y 30), not 10 past that box turned back.
#[test]
fn an_ordinate_set_on_a_view_turned_45_degrees_stands_10_past_its_outline() {
    let kind = DimensionKind::Ordinate { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal };
    let (sin, cos) = (std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2);
    let turned = |p: [f64; 2]| Vec2::new(cos * p[0] - sin * p[1], sin * p[0] + cos * p[1]);
    let at = |p: [f64; 2]| {
        let q = turned(p);
        [q.x, q.y]
    };
    let mut r = read(&[at([0.0, 0.0]), at([60.0, 0.0])], "60");
    r.text = None;
    r.members = vec![Member { measured: Measured { value: 60.0, foreshortened: false }, text: "60.00".into() }];
    let corners = [[0.0, 0.0], [60.0, 0.0], [60.0, 20.0], [0.0, 20.0]].map(turned);
    let outline = Group {
        object: 8,
        kind: ObjectKind::View,
        items: vec![Item::Stroke {
            path: (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect(),
            closed: false,
            width_mm: 0.5,
            pattern: None,
        }],
    };
    let shape = ViewShape { boundary: Some(corners.into_iter().collect()), lines: Some(&outline), neighbours: &[], centre_strokes: &[] };
    let d = dimension(kind, 10.0, TextPlace::Centred);
    let fonts = PaperFonts::new("", "en", true);
    let lines = parts(
        &paper_group(
            &d,
            &r,
            &view_at("1:1"),
            45.0,
            None,
            LineGroup::DEFAULT,
            [EndStyle::default(); 2],
            TextDirection::Aligned,
            &fonts,
            shape,
            TEXT_MM,
        )
        .unwrap()
        .group,
    )
    .0;
    let back = |p: Vec2| Vec2::new(cos * p.x + sin * p.y, -sin * p.x + cos * p.y);
    assert_eq!(lines.len(), 2, "{lines:?}");
    for line in &lines {
        let (start, end) = (back(line[0]), back(line[line.len() - 1]));
        assert!((start.y - 21.0).abs() < 1e-6 && (end.y - 30.0).abs() < 1e-6, "{start:?} to {end:?}");
    }
}

/// Two targets 1 mm apart, and two at one distance: their numbers are moved apart until none overlap,
/// and the leader of each moved one jogs, straight up to 2 mm short of the line, then on a slant to
/// its number. A number that has room stays on its leader.
#[test]
fn ordinate_numbers_that_would_overlap_move_apart_and_their_leaders_jog() {
    let kind = DimensionKind::Ordinate { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal };
    let member = |value: f64| Member { measured: Measured { value, foreshortened: false }, text: format!("{value:.2}") };
    let mut r = read(&[[0.0, 0.0], [30.0, 15.0], [31.0, 15.0], [60.0, 15.0], [60.0, 5.0]], "60");
    r.text = None;
    r.members = vec![member(30.0), member(31.0), member(60.0), member(60.0)];
    let group = laid(&dimension(kind, 10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group;
    // In order along the line: 0, 30, 31, 60 and 60 less their 4.5 mm spacing pool as 23.75 for the
    // first pair and 44.25 for the second, so the numbers stand at 0, 28.25, 32.75, 57.75 and 62.25,
    // each reading up from a text's half height to the right of its place.
    let texts = runs(&group);
    assert_eq!(texts.iter().map(|run| run.text.as_str()).collect::<Vec<_>>(), ["0", "30.00", "31.00", "60.00", "60.00"]);
    for (run, x) in texts.iter().zip([0.0, 28.25, 32.75, 57.75, 62.25]) {
        assert!(close(run.origin.x, x + TEXT_MM * 0.5), "{}: {:?} for {x}", run.text, run.origin);
    }
    let (lines, _) = parts(&group);
    let jogged: Vec<&Vec<Vec2>> = lines.iter().filter(|line| line.len() == 3).collect();
    assert_eq!(jogged.len(), 4, "the two pairs' leaders: {lines:?}");
    for line in &jogged {
        let (start, knee, end) = (line[0], line[1], line[2]);
        assert!(close(start.x, knee.x) && close(knee.y, 23.0) && close(end.y, 25.0) && !close(end.x, knee.x), "{line:?}");
    }
    // The pair 1 mm apart is centred on the middle of their two places, 30.5.
    let middle = |x0: f64, x1: f64| {
        let ends: Vec<f64> = jogged.iter().filter(|l| close(l[0].x, x0) || close(l[0].x, x1)).map(|l| l[2].x).collect();
        (ends.iter().sum::<f64>() / ends.len() as f64, ends.len())
    };
    let (centre, two) = middle(30.0, 31.0);
    assert!(two == 2 && close(centre, 30.5), "{centre} of {two}");
    assert!(lines.iter().any(|l| l.len() == 2 && close(l[0].x, 0.0)), "the origin's has room: {lines:?}");
}

/// An ordinate set from the hole at x = 30 to holes at 10 and 60 (#15539): the one before its origin
/// is one more place along the same line, its leader up to y = 25 like the others and its number,
/// -20.00, first along it, left of the origin's 0. The layout is the one a set on one side gets.
#[test]
fn an_ordinate_before_its_origin_is_one_more_place_along_its_line() {
    let kind = DimensionKind::Ordinate { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal };
    let member = |value: f64| Member { measured: Measured { value, foreshortened: false }, text: format!("{value:.2}") };
    let mut r = read(&[[30.0, 15.0], [10.0, 15.0], [60.0, 15.0]], "30");
    r.text = None;
    r.members = vec![member(-20.0), member(30.0)];
    let group = laid(&dimension(kind, 10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group;
    let texts = runs(&group);
    assert_eq!(texts.iter().map(|run| run.text.as_str()).collect::<Vec<_>>(), ["-20.00", "0", "30.00"]);
    for (run, x) in texts.iter().zip([10.0, 30.0, 60.0]) {
        assert!(close(run.origin.x, x + TEXT_MM * 0.5) && close(run.origin.y, 25.0 + SIZES.gap), "{}: {:?} at {x}", run.text, run.origin);
    }
    let (lines, tips) = parts(&group);
    assert!(tips.is_empty(), "no arrows: {tips:?}");
    let ends: Vec<(f64, f64)> = lines.iter().filter_map(|line| line.last().map(|p| (p.x, p.y))).collect();
    assert!(ends.len() == 3 && ends.iter().all(|(_, y)| close(*y, 25.0)), "{ends:?}");
}

/// A chain as long as a chain goes, with tight spans between its points, stays in one group.
#[test]
fn a_chain_of_the_most_points_lays_out() {
    let kind = DimensionKind::Chain { points: Vec::new(), direction: LinearDirection::Aligned };
    let points: Vec<[f64; 2]> = (0..64).map(|i| [i as f64 * 1.5, 0.0]).collect();
    let mut r = read(&points, "");
    r.text = None;
    let group = laid(&dimension(kind, 10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group;
    assert_eq!(parts(&group).1.len(), 2 * 63);
    let scene = Scene::new(Vec2::new(420.0, 297.0), vec![group]);
    assert!(scene.validate().is_ok());
}

/// The arrows go inside at the text's measured length and outside just short of it: a span of the
/// arrows, a gap each side and the text. Texts of five characters flip at their own widths.
#[test]
fn arrows_flip_at_the_measured_length() {
    let tails = |text: &str, span: f64| {
        let (lines, tips) = parts(&drawn(length(LinearDirection::Horizontal), 10.0, &[[0.0, 0.0], [span, 0.0]], text, "1:1"));
        assert_eq!(tips.len(), 2);
        lines.iter().flatten().any(|p| p.x < -1.0 || p.x > span + 1.0)
    };
    for text in ["80.00", "11111", "WWWWW"] {
        let fits = measured(text) + 2.0 * SIZES.gap + 2.0 * SIZES.arrow;
        assert!(!tails(text, fits + 0.01), "{text}: inside just past {fits}");
        assert!(tails(text, fits - 0.01), "{text}: outside just short of {fits}");
    }
    assert!(measured("WWWWW") > measured("11111") + 1.0, "they differ");
}

/// Set along its line at 0, 45, 90 and 135 degrees: the text reads along the line from the bottom of
/// the sheet, or from the right when it is upright, its middle over the line's and a gap clear of
/// it, and it is as wide as sketch text measures it.
#[test]
fn text_runs_along_its_line_and_reads_from_the_bottom_or_the_right() {
    let width = measured("80.00");
    let s = FRAC_1_SQRT_2;
    let lines = [
        ([[0.0, 0.0], [80.0, 0.0]], Vec2::X),
        ([[0.0, 0.0], [80.0, 80.0]], Vec2::new(s, s)),
        ([[0.0, 0.0], [0.0, 80.0]], Vec2::new(0.0, 1.0)),
        ([[80.0, 0.0], [0.0, 80.0]], Vec2::new(s, -s)),
    ];
    for (points, dir) in lines {
        let group = drawn(length(LinearDirection::Aligned), 10.0, &points, "80.00", "1:1");
        let texts = runs(&group);
        assert_eq!(texts.len(), 1);
        let run = texts[0];
        assert_eq!(run.text, "80.00");
        assert!((run.reach() - width).abs() < 1e-9, "{}", run.reach());
        assert!(close(run.angle, dir.angle()), "{} for {dir:?}", run.angle);
        let middle = Vec2::new(points[0][0] + points[1][0], points[0][1] + points[1][1]) * 0.5;
        let start = middle + dir.perp() * (10.0 + SIZES.gap) - dir * (width * 0.5);
        assert!(run.origin.dist(start) < 1e-9, "{:?} for {start:?}", run.origin);
    }
    // Upright, its start is its lower end, so it reads from the right.
    let group = drawn(length(LinearDirection::Aligned), 10.0, &[[0.0, 80.0], [0.0, 0.0]], "80.00", "1:1");
    assert!(close(runs(&group)[0].angle, std::f64::consts::FRAC_PI_2) && runs(&group)[0].origin.y < 40.0, "{:?}", runs(&group));
}

/// A dimension's own text direction wins over its drawing's: on a line at 30°, its text runs along
/// the line when aligned and lies level when unidirectional, whichever way its drawing sets; with
/// none of its own it follows the drawing. Dragged, its text lands where it is dragged as its own
/// direction lays it out.
#[test]
fn a_dimensions_own_text_direction_wins_over_its_drawings() {
    let (c, s) = (30f64.to_radians().det_cos(), 30f64.to_radians().det_sin());
    let (r, frame) = (read(&[[0.0, 0.0], [80.0 * c, 80.0 * s]], "80.00"), view_at("1:1"));
    let slant = 30f64.to_radians();
    let own = |direction| Dimension { text_direction: direction, ..dimension(length(LinearDirection::Aligned), 10.0, TextPlace::Centred) };
    let angle = |d: &Dimension, drawing| runs(&laid_as(d, &r, &frame, 0.0, drawing).unwrap().group)[0].angle;
    for drawing in [TextDirection::Aligned, TextDirection::Unidirectional] {
        assert!(close(angle(&own(Some(TextDirection::Aligned)), drawing), slant), "aligned under {drawing:?}");
        assert!(close(angle(&own(Some(TextDirection::Unidirectional)), drawing), 0.0), "level under {drawing:?}");
    }
    assert!(close(angle(&own(None), TextDirection::Aligned), slant) && close(angle(&own(None), TextDirection::Unidirectional), 0.0));

    let fonts = PaperFonts::new("", "en", true);
    let level = own(Some(TextDirection::Unidirectional));
    for p in [Vec2::new(25.0, 40.0), Vec2::new(60.0, -5.0)] {
        let (offset_mm, text) =
            dragged(&level, &r, &frame, 0.0, None, TextDirection::Aligned, &fonts, ViewShape::default(), Drag::Text(p), TEXT_MM).unwrap();
        let moved = laid_as(&Dimension { offset_mm, text, ..level.clone() }, &r, &frame, 0.0, TextDirection::Aligned).unwrap().layout;
        assert!(box_centre(&moved).dist(p) < 1e-9, "{p:?}: {moved:?}");
    }
}

/// Whether a dimension's text stands above its line or in it is its own choice of line first
/// (#27222), then its own direction, then its drawing's: each pair laid out as the winner alone.
#[test]
fn a_dimensions_text_line_wins_over_its_own_direction() {
    let (r, frame) = (read(&[[0.0, 0.0], [80.0, 0.0]], "80.00"), view_at("1:1"));
    let plain = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    for (line, as_standard, other) in [
        (TextLine::Above, TextDirection::Aligned, TextDirection::Unidirectional),
        (TextLine::InLine, TextDirection::Unidirectional, TextDirection::Aligned),
    ] {
        let both = Dimension { text_line: Some(line), text_direction: Some(other), ..plain.clone() };
        let want = laid_as(&plain, &r, &frame, 0.0, as_standard).unwrap();
        for drawing in [TextDirection::Aligned, TextDirection::Unidirectional] {
            let got = laid_as(&both, &r, &frame, 0.0, drawing).unwrap();
            assert_eq!((got.group, got.layout), (want.group.clone(), want.layout.clone()), "{line:?} under {drawing:?}");
        }
    }
}

/// An exact dimension's box holds a GD&T symbol as it holds words: the symbol keeps its place beside
/// the number inside the box, and a text of a symbol alone has a box round it too.
#[test]
fn an_exact_dimensions_box_holds_its_gdt_symbol() {
    let normal = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let exact = Dimension { role: DimensionRole::Exact, ..normal.clone() };
    let count = gdt::symbol(Characteristic::Position, Style { text_height_mm: TEXT_MM }).unwrap().items.len();
    let at = |on: &OnPaper| match &last(&on.group, count)[0] {
        Item::Stroke { path, .. } => path[0].start(),
        other => panic!("a stroke first: {other:?}"),
    };
    let r = read(&[[0.0, 0.0], [80.0, 0.0]], &shown("{position} {value}", "80.00"));
    let (plain, boxed) = (laid(&normal, &r, &view_at("1:1")).unwrap(), laid(&exact, &r, &view_at("1:1")).unwrap());
    let beside = |on: &OnPaper| runs(&on.group)[0].origin - at(on);
    assert!(beside(&plain).dist(beside(&boxed)) < 1e-9, "{:?} beside {:?}", beside(&boxed), beside(&plain));
    let alone = laid(&exact, &read(&[[0.0, 0.0], [80.0, 0.0]], &shown("{position}", "80.00")), &view_at("1:1")).unwrap();
    let [start, end, ..] = alone.layout.text_boxes[0];
    assert!(close(end.x - start.x, 2.0 * TEXT_MM + 2.0 * BOX_PAD_MM), "the symbol's square and the room round it: {start:?} {end:?}");
    assert!(alone.group.items.iter().any(|item| matches!(item, Item::Stroke { path, closed: true, .. } if path.len() == 4)), "its box is drawn");
}

/// A text of two lines stands above the line with its last line's baseline a gap clear of it.
#[test]
fn a_text_of_two_lines_stands_clear_of_its_line() {
    let group = drawn(length(LinearDirection::Horizontal), 10.0, &[[0.0, 0.0], [80.0, 0.0]], "80\n00", "1:1");
    let texts = runs(&group);
    assert_eq!(texts.len(), 2);
    assert!(texts[0].origin.y > texts[1].origin.y, "{texts:?}");
    assert!(close(texts[1].origin.y, 10.0 + SIZES.gap), "{texts:?}");
}

/// The marks a dimension needs are in the built-in font: its Ã˜, its Â° and its R are set as they read,
/// and the fonts it names hold each glyph. A character no font has is said and keeps the lines.
#[test]
fn the_marks_are_found_in_the_font_and_a_missing_glyph_is_reported() {
    let circle = DimensionKind::Radial { edge: edge(), diameter: true, linear: None };
    let points = [[0.0, 0.0], [6.0, 0.0], [-6.0, 0.0], [6.0, 0.0]];
    let angle = DimensionKind::Angle { a: arm(), b: arm(), reading: Reading::Projected, other_side: false };
    let lines = [[0.0, 0.0], [30.0, 0.0], [0.0, 0.0], [20.0, 20.0]];
    let radius = DimensionKind::Radial { edge: edge(), diameter: false, linear: None };
    for (kind, points, text) in [(circle.clone(), &points, "\u{d8}12.00"), (angle, &lines, "45.00\u{b0}"), (radius, &points, "R6.00")] {
        let on = laid(&dimension(kind, 10.0, TextPlace::Centred), &read(points, text), &view_at("1:1")).unwrap();
        assert_eq!(on.why, None, "{text}");
        assert_eq!(runs(&on.group)[0].text, text);
        let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group]);
        scene.add_fonts(on.fonts);
        scene.validate().unwrap();
    }
    // U+FFFF, a noncharacter no font maps: Unifont draws a box for unassigned code points (#26297).
    let on = laid(&dimension(circle, 10.0, TextPlace::Centred), &read(&points, "\u{FFFF}"), &view_at("1:1")).unwrap();
    assert!(on.why.as_deref().is_some_and(|why| why.contains("no glyph")), "{:?}", on.why);
    assert!(runs(&on.group).is_empty() && on.fonts.is_empty());
    assert_eq!(parts(&on.group).1.len(), 2, "its arrows");
}

/// A cylinder's dimension runs straight across its silhouettes, beyond the end on its offset's side.
#[test]
fn a_cylinder_is_dimensioned_across_its_silhouettes() {
    let cylinder = || DimensionKind::Cylinder { face: face() };
    // A shaft along X, radius 5, from x = 0 to 40: the end on a positive offset's side is the one
    // furthest along the line's normal.
    let silhouettes = [[0.0, 5.0], [40.0, 5.0], [0.0, -5.0], [40.0, -5.0]];
    let tips = parts(&drawn(cylinder(), 10.0, &silhouettes, "Ã˜10.00", "1:1")).1;
    assert_eq!(tips.len(), 2);
    assert!(close((tips[0].y - tips[1].y).abs(), 10.0) && close(tips[0].x, tips[1].x), "{tips:?}");
    // Along X the line's normal is -x: a positive offset is left of the shaft's left end.
    let out = |offset: f64| parts(&drawn(cylinder(), offset, &silhouettes, "Ã˜10.00", "1:1")).1[0].x;
    assert!(close(out(10.0), -10.0) && close(out(-10.0), 50.0), "{} {}", out(10.0), out(-10.0));

    let side = || Silhouette { face: face(), side: SilhouetteSide::Near };
    let between = || DimensionKind::Silhouettes { a: side(), b: side(), direction: LinearDirection::Aligned };
    let two = [[0.0, 20.0], [40.0, 20.0], [0.0, 12.0], [40.0, 12.0]];
    let tips = parts(&drawn(between(), 10.0, &two, "8.00", "1:1")).1;
    assert!(close((tips[0].y - tips[1].y).abs(), 8.0), "{tips:?}");
    let faces = DimensionKind::Faces { a: face(), b: face(), direction: LinearDirection::Aligned };
    let tips = parts(&drawn(faces, 10.0, &two, "8.00", "1:1")).1;
    assert!(close((tips[0].y - tips[1].y).abs(), 8.0), "{tips:?}");
}

/// What isn't found has no lines; a kind with the wrong number of points never lays out.
#[test]
fn a_dimension_with_no_points_has_no_lines() {
    let mut lost = read(&[], "");
    lost.status = Status::Lost("gone".into(), Vec::new());
    for kind in [
        length(LinearDirection::Aligned),
        DimensionKind::Radial { edge: edge(), diameter: false, linear: None },
        DimensionKind::Cylinder { face: face() },
        DimensionKind::Sphere { face: face() },
        DimensionKind::Cone { face: face() },
    ] {
        assert!(laid(&dimension(kind, 10.0, TextPlace::Centred), &lost, &view_at("1:1")).is_none());
    }
    let chain = DimensionKind::Chain { points: Vec::new(), direction: LinearDirection::Aligned };
    assert!(laid(&dimension(chain, 10.0, TextPlace::Centred), &lost, &view_at("1:1")).is_none());
    let three = read(&[[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]], "1");
    assert!(laid(&dimension(length(LinearDirection::Aligned), 1.0, TextPlace::Centred), &three, &view_at("1:1")).is_none());
}

/// A text's own place, far off the sheet's middle, moves the text and the arc it sits on, never the
/// measured span.
#[test]
fn a_texts_place_keeps_the_span() {
    let at = TextPlace::At([1000.0, -500.0]);
    let group =
        laid(&dimension(length(LinearDirection::Horizontal), 10.0, at), &read(&[[0.0, 0.0], [40.0, 0.0]], "40.00"), &view_at("1:1")).unwrap().group;
    let tips = parts(&group).1;
    assert!(close((tips[1].x - tips[0].x).abs(), 40.0) && close(tips[0].y, 10.0), "{tips:?}");
}

/// A number longer than its span goes outside the extension lines, beyond the arrow at the right (or
/// top) end, a gap past the arrow's tail, with the line run on under it, so no line crosses it
/// (#13393, ISO 129-1): a 10 mm edge at 1:1 and its "10.00", level and upright.
#[test]
fn a_number_too_long_for_its_span_goes_beyond_an_arrow() {
    let width = measured("10.00");
    let beyond = 10.0 + SIZES.arrow * 1.8 + SIZES.gap;
    let group = drawn(length(LinearDirection::Horizontal), 10.0, &[[0.0, 0.0], [10.0, 0.0]], "10.00", "1:1");
    let run = runs(&group)[0];
    assert!(close(run.origin.x, beyond) && close(run.angle, 0.0), "{run:?}");
    let (lines, tips) = parts(&group);
    assert!(close(tips[0].x, 0.0) && close(tips[1].x, 10.0), "{tips:?}");
    let upright: Vec<&Vec<Vec2>> = lines.iter().filter(|l| close(l[0].x, l[1].x)).collect();
    assert_eq!(upright.len(), 2, "{lines:?}");
    assert!(upright.iter().all(|l| l[0].x < run.origin.x), "no extension line crosses it: {lines:?}");
    let under = |l: &Vec<Vec2>| l.iter().all(|p| close(p.y, 10.0)) && l[0].x.min(l[1].x) <= beyond && l[0].x.max(l[1].x) >= beyond + width;
    assert!(lines.iter().any(under), "a line runs on under it: {lines:?}");

    let group = drawn(length(LinearDirection::Vertical), 10.0, &[[0.0, 0.0], [0.0, 10.0]], "10.00", "1:1");
    let run = runs(&group)[0];
    assert!(close(run.origin.y, beyond) && close(run.angle, std::f64::consts::FRAC_PI_2), "{run:?}");
    let level: Vec<Vec<Vec2>> = parts(&group).0.into_iter().filter(|l| close(l[0].y, l[1].y)).collect();
    assert!(level.len() == 2 && level.iter().all(|l| l[0].y < run.origin.y), "{level:?}");
}

/// A number the user placed keeps its place, even where it doesn't fit between the extension lines.
#[test]
fn a_placed_number_keeps_its_place_on_a_short_span() {
    let at = TextPlace::At([5.0, 30.0]);
    let group =
        laid(&dimension(length(LinearDirection::Horizontal), 10.0, at), &read(&[[0.0, 0.0], [10.0, 0.0]], "10.00"), &view_at("1:1")).unwrap().group;
    let run = runs(&group)[0];
    assert!(close(run.origin.x, 5.0 - measured("10.00") * 0.5), "{run:?}");
}

/// A chain's short members keep their numbers in their middles: a number beyond an arrow would land
/// on its neighbour's span, so a set's numbers need a rule of their own.
#[test]
fn a_chains_short_members_keep_their_numbers_between_their_lines() {
    let kind = DimensionKind::Chain { points: Vec::new(), direction: LinearDirection::Horizontal };
    let member = |text: &str| Member { measured: Measured { value: 10.0, foreshortened: false }, text: text.into() };
    let mut r = read(&[[0.0, 0.0], [10.0, 0.0], [20.0, 0.0], [30.0, 0.0]], "30");
    r.text = None;
    r.members = vec![member("10.00"), member("10.00"), member("10.00")];
    let group = laid(&dimension(kind, 10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().group;
    let middles: Vec<f64> = runs(&group).iter().map(|run| run.origin.x + measured("10.00") * 0.5).collect();
    assert!(middles.len() == 3 && middles.iter().zip([5.0, 15.0, 25.0]).all(|(x, mid)| close(*x, mid)), "{middles:?}");
}

/// `layout`'s lines of `role`, in its order.
fn lines_as(layout: &Layout, role: LineRole) -> Vec<&Vec<Vec2>> {
    layout.lines.iter().filter(|(r, _)| *r == role).map(|(_, line)| line).collect()
}

/// Whether `a` and `b` are the same points, each within 1e-9 mm.
fn same_points(a: &[Vec2], b: &[Vec2]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.dist(*q) < 1e-9)
}

/// An 80 mm horizontal length at 1:1, 10 above its edge, names its parts: two extension lines, each
/// from the gap above an end (y 1) to the overshoot past the dimension line (10 + 2 = 12); one
/// dimension line at 10 from tip to tip; an arrow on each end pointing out; and the text's box, as
/// wide as "80.00" measures, over the middle (x 40), from the gap above the line (11) to the
/// capitals' 3.5 above that (14.5). Its corners go as the text reads: start and end on the line's
/// side, then end and start on the far side.
#[test]
fn a_layout_names_its_extension_lines_dimension_lines_arrows_and_text_box() {
    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let layout = laid(&d, &read(&[[0.0, 0.0], [80.0, 0.0]], "80.00"), &view_at("1:1")).unwrap().layout;
    let at = Vec2::new;
    let extensions = lines_as(&layout, LineRole::Extension);
    assert_eq!(extensions.len(), 2, "{layout:?}");
    assert!(same_points(extensions[0], &[at(0.0, 1.0), at(0.0, 12.0)]) && same_points(extensions[1], &[at(80.0, 1.0), at(80.0, 12.0)]), "{layout:?}");
    let along = lines_as(&layout, LineRole::Dimension);
    assert!(along.len() == 1 && same_points(along[0], &[at(0.0, 10.0), at(80.0, 10.0)]), "{layout:?}");
    let arrows: Vec<Vec2> = layout.arrows.iter().flat_map(|(tip, dir)| [*tip, *dir]).collect();
    assert!(same_points(&arrows, &[at(0.0, 10.0), -Vec2::X, at(80.0, 10.0), Vec2::X]), "{layout:?}");
    let half = measured("80.00") * 0.5;
    assert_eq!(layout.text_boxes.len(), 1, "{layout:?}");
    let corners = [at(40.0 - half, 11.0), at(40.0 + half, 11.0), at(40.0 + half, 14.5), at(40.0 - half, 14.5)];
    assert!(same_points(&layout.text_boxes[0], &corners), "{layout:?}");
}

/// The text box of each line of `text_runs_along_its_line_and_reads_from_the_bottom_or_the_right`, at
/// 0, 45, 90 and 135 degrees: its first corner is the run's origin, a gap clear of the line 10 out
/// from the middle of what it measures; it runs along the run's angle for the width "80.00"
/// measures, and stands the capitals' 3.5 high on the side away from the line. Upright from the top
/// down, its line runs up 10 to the left (x -10), so the box reads from the right: up the sheet from
/// y 40 - w/2 to 40 + w/2, its line's side at x -11 and its far side at -14.5.
#[test]
fn a_text_box_is_its_measured_width_at_0_45_90_and_135_degrees() {
    let width = measured("80.00");
    let s = FRAC_1_SQRT_2;
    let lines = [
        ([[0.0, 0.0], [80.0, 0.0]], Vec2::X),
        ([[0.0, 0.0], [80.0, 80.0]], Vec2::new(s, s)),
        ([[0.0, 0.0], [0.0, 80.0]], Vec2::new(0.0, 1.0)),
        ([[80.0, 0.0], [0.0, 80.0]], Vec2::new(s, -s)),
    ];
    let on = |points: [[f64; 2]; 2]| {
        laid(&dimension(length(LinearDirection::Aligned), 10.0, TextPlace::Centred), &read(&points, "80.00"), &view_at("1:1")).unwrap()
    };
    for (points, dir) in lines {
        let on = on(points);
        assert_eq!(on.layout.text_boxes.len(), 1, "{dir:?}: {:?}", on.layout);
        let [start, end, far_end, far_start] = on.layout.text_boxes[0];
        assert!(start.dist(runs(&on.group)[0].origin) < 1e-9, "{dir:?}: {start:?} {:?}", runs(&on.group));
        assert!((end - start).dist(dir * width) < 1e-9, "{dir:?}: {:?}", on.layout.text_boxes);
        let up = dir.perp() * TEXT_MM;
        assert!((far_start - start).dist(up) < 1e-9 && (far_end - end).dist(up) < 1e-9, "{dir:?}: {:?}", on.layout.text_boxes);
        let middle = Vec2::new(points[0][0] + points[1][0], points[0][1] + points[1][1]) * 0.5;
        assert!(start.dist(middle + dir.perp() * (10.0 + SIZES.gap) - dir * (width * 0.5)) < 1e-9, "{dir:?}: {start:?}");
    }
    let upright = on([[0.0, 80.0], [0.0, 0.0]]);
    let (low, high) = (40.0 - width * 0.5, 40.0 + width * 0.5);
    let corners = [Vec2::new(-11.0, low), Vec2::new(-11.0, high), Vec2::new(-14.5, high), Vec2::new(-14.5, low)];
    assert!(upright.layout.text_boxes.len() == 1 && same_points(&upright.layout.text_boxes[0], &corners), "{:?}", upright.layout);
}

/// "10.00" is longer than its 10 mm span holds with the arrows, so with no place of its own its box
/// sits beyond the right arrow, a gap past the arrow's tail: from x 10 + 1.8 x 3 + 1 = 16.4, as wide as
/// it measures, from the gap above the line (11) to 14.5.
#[test]
fn a_short_spans_text_box_sits_beyond_its_arrow() {
    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let layout = laid(&d, &read(&[[0.0, 0.0], [10.0, 0.0]], "10.00"), &view_at("1:1")).unwrap().layout;
    let (from, to) = (10.0 + 1.8 * SIZES.arrow + SIZES.gap, 10.0 + 1.8 * SIZES.arrow + SIZES.gap + measured("10.00"));
    let corners = [Vec2::new(from, 11.0), Vec2::new(to, 11.0), Vec2::new(to, 14.5), Vec2::new(from, 14.5)];
    assert!(layout.text_boxes.len() == 1 && same_points(&layout.text_boxes[0], &corners), "{layout:?}");
}

/// A layout's lines are the group's before its arrowheads stop them: each extension line is one of the
/// group's strokes as it is, the arrows' tips are its arrowheads' tips, and the dimension line runs
/// from tip to tip while its stroke stops at the arrowheads' bases, 3 in from each (3 to 37 on a 40
/// span). Outside arrows (a 5 span) leave the line whole: the stroke is the layout's, its tails 1.8
/// arrows (5.4) past each tip. Each text is placed over its span's middle, so neither has a leader.
#[test]
fn a_layouts_lines_are_the_groups_before_the_arrowheads_stop_them() {
    for (span, text, line, stroke) in [(40.0, "40.00", [0.0, 40.0], [3.0, 37.0]), (5.0, "5.00", [-5.4, 10.4], [-5.4, 10.4])] {
        let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::At([span * 0.5, 30.0]));
        let on = laid(&d, &read(&[[0.0, 0.0], [span, 0.0]], text), &view_at("1:1")).unwrap();
        let (strokes, tips) = parts(&on.group);
        let extensions = lines_as(&on.layout, LineRole::Extension);
        assert_eq!(extensions.len(), 2, "{span}: {:?}", on.layout);
        for extension in extensions {
            assert!(strokes.iter().any(|s| same_points(s, extension)), "{span}: {extension:?} isn't drawn: {strokes:?}");
        }
        let arrow_tips: Vec<Vec2> = on.layout.arrows.iter().map(|(tip, _)| *tip).collect();
        assert!(same_points(&arrow_tips, &tips), "{span}: {arrow_tips:?} {tips:?}");
        let along = lines_as(&on.layout, LineRole::Dimension);
        let at = |[from, to]: [f64; 2]| [Vec2::new(from, 10.0), Vec2::new(to, 10.0)];
        assert!(along.len() == 1 && same_points(along[0], &at(line)), "{span}: {:?}", on.layout);
        assert!(strokes.iter().any(|s| same_points(s, &at(stroke))), "{span}: {strokes:?}");
    }
}

/// The chain of `a_chain_is_one_line_with_each_extension_line_once` (points at x 0, 10, 30 and 60, its
/// line at y 4 + 10 = 14): four extension lines, the shared ones once, at x 0, 10, 30 and 60; three
/// dimension lines; six arrows; and a box for each member in member order, over the member's middle
/// (x 5, 20 and 45), from the gap above the line (15), as wide as the member's own text measures.
#[test]
fn a_chains_layout_has_each_shared_extension_line_once_and_a_box_per_member() {
    let kind = DimensionKind::Chain { points: Vec::new(), direction: LinearDirection::Horizontal };
    let member = |text: &str| Member { measured: Measured { value: 1.0, foreshortened: false }, text: text.into() };
    let mut r = read(&[[0.0, 0.0], [10.0, 5.0], [30.0, 0.0], [60.0, 8.0]], "60");
    r.text = None;
    r.members = vec![member("10.00"), member("20.00"), member("30.00")];
    let layout = laid(&dimension(kind, 10.0, TextPlace::Centred), &r, &view_at("1:1")).unwrap().layout;
    let xs: Vec<f64> = lines_as(&layout, LineRole::Extension).iter().map(|line| line[0].x).collect();
    assert!(xs.len() == 4 && xs.iter().zip([0.0, 10.0, 30.0, 60.0]).all(|(x, want)| close(*x, want)), "{layout:?}");
    assert_eq!((lines_as(&layout, LineRole::Dimension).len(), layout.arrows.len()), (3, 6), "{layout:?}");
    assert_eq!(layout.text_boxes.len(), 3, "{layout:?}");
    for ([start, end, ..], (middle, text)) in layout.text_boxes.iter().zip([(5.0, "10.00"), (20.0, "20.00"), (45.0, "30.00")]) {
        let half = measured(text) * 0.5;
        assert!(same_points(&[*start, *end], &[Vec2::new(middle - half, 15.0), Vec2::new(middle + half, 15.0)]), "{text}: {layout:?}");
    }
}

/// A text the font can't set (U+FFFF, a noncharacter no font maps) leaves its lines and arrows laid
/// out, but no box; the group's `why` says why.
#[test]
fn a_text_the_font_cant_set_has_no_box() {
    let circle = DimensionKind::Radial { edge: edge(), diameter: true, linear: None };
    let points = [[0.0, 0.0], [6.0, 0.0], [-6.0, 0.0], [6.0, 0.0]];
    let on = laid(&dimension(circle, 10.0, TextPlace::Centred), &read(&points, "\u{FFFF}"), &view_at("1:1")).unwrap();
    assert!(on.why.as_deref().is_some_and(|why| why.contains("no glyph")), "{:?}", on.why);
    assert!(on.layout.text_boxes.is_empty(), "{:?}", on.layout);
    assert_eq!(on.layout.arrows.len(), 2, "{:?}", on.layout);
    assert!(!lines_as(&on.layout, LineRole::Dimension).is_empty(), "{:?}", on.layout);
}

/// A radius and an angle name their own parts. The quarter arc of radius 5 from east to north, its text
/// placed up and to the left (135Â°), 10 past the rim: its one extension line is the arc continued from
/// its north end (0, 5), every point 5 from the centre; its one dimension line, the leader, starts at
/// the centre; its arrow on the rim at 135Â°, pointing out. The angle between rays along +x and +y, 20
/// out: its two rays are extension lines, each from 0.15 of 20 (3, at most three gaps) to the overshoot
/// past the arc (22); its arc of radius 20 is its dimension line; its arrows at (20, 0) and (0, 20)
/// point away from each other along the arc.
#[test]
fn a_radial_and_an_angle_name_their_own_parts() {
    let fillet = DimensionKind::Radial { edge: edge(), diameter: false, linear: None };
    let (r, m, s) = (5.0, 5.0 * FRAC_1_SQRT_2, FRAC_1_SQRT_2);
    let arc = [[0.0, 0.0], [r, 0.0], [m, m], [0.0, r]];
    let layout = laid(&dimension(fillet, 10.0, TextPlace::At([-10.0, 10.0])), &read(&arc, "R5.00"), &view_at("1:1")).unwrap().layout;
    let extensions = lines_as(&layout, LineRole::Extension);
    assert_eq!(extensions.len(), 1, "{layout:?}");
    assert!(extensions[0][0].dist(Vec2::new(0.0, r)) < 1e-9 && extensions[0].iter().all(|p| close(p.len(), r)), "{layout:?}");
    let along = lines_as(&layout, LineRole::Dimension);
    assert!(along.len() == 1 && along[0][0].dist(Vec2::ZERO) < 1e-9, "{layout:?}");
    let arrows: Vec<Vec2> = layout.arrows.iter().flat_map(|(tip, dir)| [*tip, *dir]).collect();
    assert!(same_points(&arrows, &[Vec2::new(-m, m), Vec2::new(-s, s)]), "{layout:?}");

    let angle = DimensionKind::Angle { a: arm(), b: arm(), reading: Reading::Projected, other_side: false };
    let square = [[10.0, 0.0], [50.0, 0.0], [0.0, 10.0], [0.0, 50.0]];
    let layout = laid(&dimension(angle, 20.0, TextPlace::Centred), &read(&square, "90"), &view_at("1:1")).unwrap().layout;
    let extensions = lines_as(&layout, LineRole::Extension);
    let at = Vec2::new;
    assert!(extensions.len() == 2 && same_points(extensions[0], &[at(3.0, 0.0), at(22.0, 0.0)]), "{layout:?}");
    assert!(same_points(extensions[1], &[at(0.0, 3.0), at(0.0, 22.0)]), "{layout:?}");
    let along = lines_as(&layout, LineRole::Dimension);
    assert!(along.len() == 1 && along[0].iter().all(|p| close(p.len(), 20.0)), "{layout:?}");
    let arrows: Vec<Vec2> = layout.arrows.iter().flat_map(|(tip, dir)| [*tip, *dir]).collect();
    assert!(same_points(&arrows, &[at(20.0, 0.0), at(0.0, -1.0), at(0.0, 20.0), at(-1.0, 0.0)]), "{layout:?}");
}

/// The centre of a layout's first text box.
fn box_centre(layout: &Layout) -> Vec2 {
    layout.text_boxes[0].iter().fold(Vec2::ZERO, |sum, corner| sum + *corner) * 0.25
}

/// How far `p` is from the line a layout's first dimension line runs along, however far it runs.
fn off_the_line(layout: &Layout, p: Vec2) -> f64 {
    let line = lines_as(layout, LineRole::Dimension)[0];
    let along = (line[1] - line[0]).normalized().unwrap();
    (p - line[0]).dot(along.perp()).abs()
}

/// A dimension dragged ([`dragged`]) lays out where it was dragged: a text dragged to a point has its
/// box's centre there, and a line dragged through a point runs through it. A length across, up and at
/// 30Â°, with its text of one line or two, at points either side of it; a cylinder and two faces either
/// side of their ends, and refused between them; an angle's and a cone's arc round their vertex through
/// the point; a radius's leader turned to it, the text as far out as before; a sphere's text; and a
/// chain's line, whose text isn't dragged.
#[test]
fn a_dragged_dimension_lays_out_where_it_was_dragged() {
    let (frame, fonts) = (view_at("1:1"), PaperFonts::new("", "en", true));
    let after = |d: &Dimension, r: &Resolved, drag: Drag| {
        let (offset_mm, text) = dragged(d, r, &frame, 0.0, None, TextDirection::Aligned, &fonts, ViewShape::default(), drag, TEXT_MM)
            .unwrap_or_else(|why| panic!("{drag:?}: {why:?}"));
        laid(&Dimension { offset_mm, text, ..d.clone() }, r, &frame).unwrap().layout
    };
    let at = Vec2::new;
    let (c, s) = (30f64.to_radians().det_cos(), 30f64.to_radians().det_sin());
    for points in [[[0.0, 0.0], [80.0, 0.0]], [[0.0, 0.0], [0.0, 80.0]], [[0.0, 0.0], [80.0 * c, 80.0 * s]]] {
        for text in ["80.00", "80\n00"] {
            let (d, r) = (dimension(length(LinearDirection::Aligned), 10.0, TextPlace::Centred), read(&points, text));
            for p in [at(25.0, 30.0), at(55.0, -20.0), at(-15.0, 5.0)] {
                let moved = after(&d, &r, Drag::Text(p));
                assert!(box_centre(&moved).dist(p) < 1e-9, "{points:?} {text:?} {p:?}: {moved:?}");
                assert!(off_the_line(&after(&d, &r, Drag::Line(p)), p) < 1e-9, "{points:?} {text:?} {p:?}");
            }
        }
    }

    // A shaft along x, radius 5, from x 0 to 40, and two faces seen edge-on: the line runs across them
    // left of their left ends or right of their right ends, never between.
    let shaft = read(&[[0.0, 5.0], [40.0, 5.0], [0.0, -5.0], [40.0, -5.0]], "10.00");
    let faces = DimensionKind::Faces { a: face(), b: face(), direction: LinearDirection::Aligned };
    for kind in [DimensionKind::Cylinder { face: face() }, faces] {
        let d = dimension(kind, 10.0, TextPlace::Centred);
        for p in [at(-15.0, 2.0), at(55.0, 20.0)] {
            assert!(off_the_line(&after(&d, &shaft, Drag::Line(p)), p) < 1e-9, "{p:?}");
            assert!(box_centre(&after(&d, &shaft, Drag::Text(p))).dist(p) < 1e-9, "{p:?}");
        }
        assert_eq!(
            dragged(&d, &shaft, &frame, 0.0, None, TextDirection::Aligned, &fonts, ViewShape::default(), Drag::Line(at(20.0, 0.0)), TEXT_MM),
            Err(NotDragged::BetweenEnds)
        );
    }

    // An angle and a cone, each with its vertex at the origin.
    let angle = DimensionKind::Angle { a: arm(), b: arm(), reading: Reading::Projected, other_side: false };
    let square = read(&[[10.0, 0.0], [50.0, 0.0], [0.0, 10.0], [0.0, 50.0]], "90");
    let (c, s) = (0.5, 3f64.sqrt() / 2.0);
    let sides = read(&[[0.0, 0.0], [-50.0 * s, -50.0 * c], [0.0, 0.0], [50.0 * s, -50.0 * c]], "120.0Â°");
    for (kind, r, p) in [(angle, square, at(15.0, 20.0)), (DimensionKind::Cone { face: face() }, sides, at(-7.0, -24.0))] {
        let d = dimension(kind, 20.0, TextPlace::Centred);
        let arc = after(&d, &r, Drag::Line(p));
        assert!(lines_as(&arc, LineRole::Dimension).iter().flat_map(|line| line.iter()).all(|q| close(q.len(), 25.0)), "{arc:?}");
        assert!(box_centre(&after(&d, &r, Drag::Text(p))).dist(p) < 1e-9, "{p:?}");
    }

    // A quarter arc of radius 5 from east to north, and a whole sphere of radius 10.
    let m = 5.0 * FRAC_1_SQRT_2;
    let fillet = dimension(DimensionKind::Radial { edge: edge(), diameter: false, linear: None }, 10.0, TextPlace::Centred);
    let arc = read(&[[0.0, 0.0], [5.0, 0.0], [m, m], [0.0, 5.0]], "R5.00");
    let p = at(-12.0, 9.0);
    assert!(box_centre(&after(&fillet, &arc, Drag::Text(p))).dist(p) < 1e-9);
    let turned = box_centre(&after(&fillet, &arc, Drag::Line(p)));
    assert!(close(turned.normalized().unwrap().dot(p.normalized().unwrap()), 1.0) && close(turned.len(), 15.0), "{turned:?}");
    let ball = dimension(DimensionKind::Sphere { face: face() }, 10.0, TextPlace::Centred);
    let whole = Resolved { label: Some(LabelKind::SphericalDiameter), ..read(&[[0.0, 0.0], [10.0, 0.0], [-10.0, 0.0], [10.0, 0.0]], "SÃ˜20.00") };
    assert!(box_centre(&after(&ball, &whole, Drag::Text(p))).dist(p) < 1e-9);

    // A chain's members share one line, through the point; their numbers sit on it.
    let chain = dimension(DimensionKind::Chain { points: Vec::new(), direction: LinearDirection::Horizontal }, 10.0, TextPlace::Centred);
    let member = |text: &str| Member { measured: Measured { value: 1.0, foreshortened: false }, text: text.into() };
    let mut holes = read(&[[0.0, 0.0], [10.0, 5.0], [30.0, 0.0], [60.0, 8.0]], "60");
    holes.text = None;
    holes.members = vec![member("10.00"), member("20.00"), member("30.00")];
    let p = at(25.0, -12.0);
    let moved = after(&chain, &holes, Drag::Line(p));
    assert!(moved.arrows.len() == 6 && moved.arrows.iter().all(|(tip, _)| close(tip.y, p.y)), "{moved:?}");
    assert_eq!(
        dragged(&chain, &holes, &frame, 0.0, None, TextDirection::Aligned, &fonts, ViewShape::default(), Drag::Text(p), TEXT_MM),
        Err(NotDragged::MemberTexts)
    );
}

/// Any measured points and offsets, at the sizes and shapes that break layouts (zero spans, equal
/// points, reversed or parallel lines, huge and tiny values), lay out or say no without a panic; a
/// scene that takes the group either holds it or says why, and when it holds it every point of the
/// layout is finite. A drag of each, to a point of the same values, answers without a panic.
#[test]
fn hostile_points_and_offsets_never_panic() {
    let mut state = 0x4896_9193_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let values = [0.0, -0.0, 1e-300, 1e-9, -1e-9, 1.0, -1.0, 3.0, 6.0, 1e5, -1e5, 1e12, f64::MAX, f64::MIN, f64::NAN, f64::INFINITY];
    let pick = |next: &mut dyn FnMut() -> u64| values[(next() % values.len() as u64) as usize];
    let fonts = PaperFonts::new("", "en", true);
    for _ in 0..4000 {
        let count = (next() % 7) as usize;
        let points: Vec<[f64; 2]> = (0..count).map(|_| [pick(&mut next), pick(&mut next)]).collect();
        let offset = pick(&mut next);
        let text = if next() % 2 == 0 { TextPlace::Centred } else { TextPlace::At([pick(&mut next), pick(&mut next)]) };
        let kinds = [
            length(LinearDirection::Aligned),
            length(LinearDirection::Horizontal),
            length(LinearDirection::Along(Vec2::new(pick(&mut next), pick(&mut next)))),
            DimensionKind::Angle { a: arm(), b: arm(), reading: Reading::Projected, other_side: next() % 2 == 0 },
            DimensionKind::Radial { edge: edge(), diameter: next() % 2 == 0, linear: None },
            DimensionKind::Radial { edge: edge(), diameter: true, linear: Some(LinearDirection::Horizontal) },
            DimensionKind::Radial { edge: edge(), diameter: true, linear: Some(LinearDirection::Along(Vec2::new(pick(&mut next), pick(&mut next)))) },
            DimensionKind::Chain { points: Vec::new(), direction: LinearDirection::Aligned },
            DimensionKind::Baseline { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal },
            DimensionKind::Ordinate { origin: corner(), targets: Vec::new(), direction: LinearDirection::Aligned },
            DimensionKind::Cylinder { face: face() },
            DimensionKind::Sphere { face: face() },
            DimensionKind::Cone { face: face() },
        ];
        let to = Vec2::new(pick(&mut next), pick(&mut next));
        for kind in kinds {
            let d = dimension(kind, offset, text);
            let direction = if next() % 2 == 0 { TextDirection::Aligned } else { TextDirection::Unidirectional };
            for drag in [Drag::Text(to), Drag::Line(to)] {
                let _ = dragged(&d, &read(&points, "1"), &view_at("1:5"), 0.0, None, direction, &fonts, ViewShape::default(), drag, TEXT_MM);
            }
            if let Some(on) = laid_as(&d, &read(&points, "1"), &view_at("1:5"), 0.0, direction) {
                let layout = on.layout;
                let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group]);
                scene.add_fonts(on.fonts);
                if scene.validate().is_ok() {
                    let lines = layout.lines.iter().flat_map(|(_, line)| line);
                    let mut all = lines.chain(layout.arrows.iter().flat_map(|(tip, dir)| [tip, dir])).chain(layout.text_boxes.iter().flatten());
                    assert!(all.all(|p| p.is_finite()), "{points:?} {offset}: {layout:?}");
                }
            }
        }
    }
}

/// A line inside a longer one along it leaves the longer one alone, whichever is drawn first: no
/// layout sends the shorter one second today, so only this shows that order.
#[test]
fn a_line_inside_a_longer_one_is_drawn_once_whichever_comes_first() {
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let (long, short) = (vec![p(0.0, 1.0), p(0.0, 20.0)], vec![p(0.0, 1.0), p(0.0, 13.0)]);
    for order in [[long.clone(), short.clone()], [short, long.clone()]] {
        let mut drawn = Drawn::default();
        order.into_iter().for_each(|line| drawn.line(LineRole::Extension, line));
        assert_eq!(drawn.lines, std::slice::from_ref(&long));
        assert_eq!(drawn.laid.lines, [(LineRole::Extension, long.clone())], "the layout keeps the longer line too");
    }
}

/// Unidirectional (ASME Y14.5-2018 Â§1.7.1) linear dimensions at 0Â°, 45Â°, 90Â° and 135Â° keep their
/// text horizontal (angle 0), centred on the dimension line inside a broken dimension line whose
/// two pieces stop clear of the horizontal text box.
#[test]
fn unidirectional_text_stays_horizontal_inside_a_broken_line_at_0_45_90_and_135_degrees() {
    let width = measured("80.00");
    let half = Vec2::new(width, TEXT_MM) * 0.5;
    let s = FRAC_1_SQRT_2;
    let cases = [
        ([[0.0, 0.0], [80.0, 0.0]], Vec2::X),
        ([[0.0, 0.0], [80.0, 80.0]], Vec2::new(s, s)),
        ([[0.0, 0.0], [0.0, 80.0]], Vec2::new(0.0, 1.0)),
        ([[80.0, 0.0], [0.0, 80.0]], Vec2::new(s, -s)),
    ];
    for (points, dir) in cases {
        let on = laid_as(
            &dimension(length(LinearDirection::Aligned), 10.0, TextPlace::Centred),
            &read(&points, "80.00"),
            &view_at("1:1"),
            0.0,
            TextDirection::Unidirectional,
        )
        .unwrap();
        let texts = runs(&on.group);
        assert_eq!(texts.len(), 1, "{dir:?}");
        let run = texts[0];
        assert!(close(run.angle, 0.0), "{dir:?}: angle {}", run.angle);
        let middle = Vec2::new(points[0][0] + points[1][0], points[0][1] + points[1][1]) * 0.5;
        let centre = middle + dir.perp() * 10.0;
        let start = centre - half;
        assert!(run.origin.dist(start) < 1e-9, "{dir:?}: {:?} for {start:?}", run.origin);
        assert!(box_centre(&on.layout).dist(centre) < 1e-9, "{dir:?}: {:?}", on.layout.text_boxes);
        let along = lines_as(&on.layout, LineRole::Dimension);
        assert_eq!(along.len(), 2, "{dir:?}: broken dimension line: {along:?}");
        let exit = (half.x / dir.x.abs()).min(half.y / dir.y.abs()) + SIZES.gap;
        assert!(along[0][1].dist(centre - dir * exit) < 1e-9, "{dir:?}: {:?}", along[0]);
        assert!(along[1][0].dist(centre + dir * exit) < 1e-9, "{dir:?}: {:?}", along[1]);
    }
}

/// Unidirectional dragging (zero lift) and rotated views both keep text horizontal on the sheet
/// with the dimension line broken around the horizontal text box.
#[test]
fn unidirectional_drag_and_rotated_view_keep_text_horizontal() {
    let (frame, fonts) = (view_at("1:1"), PaperFonts::new("", "en", true));
    let at = Vec2::new;
    for rotation in [0.0, 30.0, 90.0, 180.0] {
        let d = dimension(length(LinearDirection::Aligned), 10.0, TextPlace::Centred);
        let r = read(&[[0.0, 0.0], [80.0, 0.0]], "80.00");
        let on = laid_as(&d, &r, &frame, rotation, TextDirection::Unidirectional).unwrap();
        assert!(close(runs(&on.group)[0].angle, 0.0), "rotation {rotation}: {:?}", runs(&on.group));
        assert_eq!(lines_as(&on.layout, LineRole::Dimension).len(), 2, "rotation {rotation}: {:?}", on.layout);

        for p in [at(25.0, 30.0), at(-15.0, 20.0)] {
            let (offset_mm, text) =
                dragged(&d, &r, &frame, rotation, None, TextDirection::Unidirectional, &fonts, ViewShape::default(), Drag::Text(p), TEXT_MM).unwrap();
            let moved = laid_as(&Dimension { offset_mm, text, ..d.clone() }, &r, &frame, rotation, TextDirection::Unidirectional).unwrap();
            assert!(box_centre(&moved.layout).dist(p) < 1e-9, "rotation {rotation} {p:?}: {:?}", moved.layout);
            assert!(close(runs(&moved.group)[0].angle, 0.0), "rotation {rotation} {p:?}");
        }
    }
}

#[test]
fn rotated_unidirectional_dimension_breaks_the_line_around_stacked_deviations() {
    let d = dimension(length(LinearDirection::Aligned), 10.0, TextPlace::Centred);
    let resolved = Resolved {
        tolerance: Some(ResolvedTolerance::Stacked {
            before: "80.00".into(), upper: "+0.20".into(), lower: "âˆ’0.10".into(), after: String::new()
        }),
        // The points as the quarter-turned view's frame puts them on paper.
        ..read(&[[0.0, 0.0], [0.0, 80.0]], "80.00 +0.20/âˆ’0.10")
    };
    let on = laid_as(&d, &resolved, &view_at("1:1"), 90.0, TextDirection::Unidirectional).unwrap();

    let text = runs(&on.group);
    assert_eq!(text.iter().map(|run| run.text.as_str()).collect::<Vec<_>>(), ["80.00", "+0.20", "âˆ’0.10"]);
    assert!(text.iter().all(|run| close(run.angle, 0.0)));
    assert!(text[1].origin.y > text[2].origin.y);

    let corners = &on.layout.text_boxes[0];
    let lines = lines_as(&on.layout, LineRole::Dimension);
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().any(|line| line.iter().all(|point| point.y < corners[0].y)));
    assert!(lines.iter().any(|line| line.iter().all(|point| point.y > corners[2].y)));
}

/// ISO 129-1 stacked deviations, stacked limits, and inline fit codes lay out cleanly into valid
/// paper scenes: stacked runs use smaller lettering, stack upper above lower to the right of any
/// nominal or indicator prefix, and keep the overall box centred above the dimension line.
#[test]
fn iso_129_1_stacked_deviations_and_limits_lay_out_in_smaller_stacked_runs() {
    use solidcraft_doc::drawing::dimension::ResolvedTolerance;

    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let points = [[0.0, 0.0], [40.0, 0.0]];

    // Unequal deviations: nominal at TEXT_MM, upper above lower at TOL_MM to the right.
    let stacked = Resolved {
        tolerance: Some(ResolvedTolerance::Stacked {
            before: "40.00".into(), upper: "+0.20".into(), lower: "âˆ’0.10".into(), after: String::new()
        }),
        ..read(&points, "40.00 +0.20/âˆ’0.10")
    };
    let on = laid(&d, &stacked, &view_at("1:1")).unwrap();
    let runs: Vec<&TextRun> = on.group.items.iter().filter_map(|i| if let Item::Text(r) = i { Some(r) } else { None }).collect();
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert_eq!((runs[0].text.as_str(), runs[1].text.as_str(), runs[2].text.as_str()), ("40.00", "+0.20", "âˆ’0.10"));
    assert!(runs[1].scale < runs[0].scale && (runs[1].scale - runs[2].scale).abs() < 1e-12);
    assert!(runs[1].origin.x > runs[0].origin.x && runs[2].origin.x > runs[0].origin.x);
    assert!(runs[1].origin.y > runs[2].origin.y);
    let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group]);
    scene.add_fonts(on.fonts);
    scene.validate().unwrap();

    // Limits with Ã˜ indicator prefix: Ã˜ at TEXT_MM, upper limit above lower limit.
    let limits = Resolved {
        label: Some(LabelKind::Diameter),
        tolerance: Some(ResolvedTolerance::Limits { before: "Ã˜".into(), upper: "12.018".into(), lower: "12.000".into(), after: String::new() }),
        ..read(&points, "Ã˜12.018/Ã˜12.000")
    };
    let on = laid(&d, &limits, &view_at("1:1")).unwrap();
    let runs: Vec<&TextRun> = on.group.items.iter().filter_map(|i| if let Item::Text(r) = i { Some(r) } else { None }).collect();
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert_eq!((runs[0].text.as_str(), runs[1].text.as_str(), runs[2].text.as_str()), ("Ã˜", "12.018", "12.000"));
    assert!(runs[1].origin.x > runs[0].origin.x && runs[1].origin.y > runs[2].origin.y);
    let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group]);
    scene.add_fonts(on.fonts);
    scene.validate().unwrap();

    // Inline fit code renders on one baseline and validates cleanly.
    let fit = Resolved { tolerance: Some(ResolvedTolerance::Inline("H7".into())), ..read(&points, "Ã˜12.00 H7") };
    let on = laid(&d, &fit, &view_at("1:1")).unwrap();
    let runs: Vec<&TextRun> = on.group.items.iter().filter_map(|i| if let Item::Text(r) = i { Some(r) } else { None }).collect();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].text, "Ã˜12.00 H7");
    let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group]);
    scene.add_fonts(on.fonts);
    scene.validate().unwrap();
}

/// A text's lines above and below its value's line (#32090) stay lines of their own beside stacked
/// deviations or limits: only the value's line stacks, its nominal between the upper and the lower
/// deviation, the note above all of it and the note below under it, each line starting where the
/// nominal does; and the text's box holds every line.
#[test]
fn notes_above_and_below_stand_outside_a_stacked_tolerance() {
    use solidcraft_doc::drawing::dimension::ResolvedTolerance;

    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let points = [[0.0, 0.0], [40.0, 0.0]];
    let stacked = |before: &str, after: &str| Resolved {
        tolerance: Some(ResolvedTolerance::Stacked { before: before.into(), upper: "+0.20".into(), lower: "−0.10".into(), after: after.into() }),
        ..read(&points, &format!("{before} +0.20/−0.10{after}"))
    };
    let alone = laid(&d, &stacked("40.00", ""), &view_at("1:1")).unwrap();
    let noted = laid(&d, &stacked("NOTE A\n40.00", "TYP\nNOTE B"), &view_at("1:1")).unwrap();
    let texts = runs(&noted.group);
    let at = |text: &str| texts.iter().find(|run| run.text == text).map(|run| run.origin).unwrap_or_else(|| panic!("no {text}: {texts:?}"));
    let (above, nominal, upper, lower, typ, below) = (at("NOTE A"), at("40.00"), at("+0.20"), at("−0.10"), at("TYP"), at("NOTE B"));
    assert!(above.y > upper.y && upper.y > nominal.y && nominal.y > lower.y && lower.y > below.y, "{texts:?}");
    assert!(close(typ.y, nominal.y) && typ.x > upper.x, "the words after the value stay on its line: {texts:?}");
    assert!(close(above.x, nominal.x) && close(below.x, nominal.x), "{texts:?}");
    let height = |on: &OnPaper| on.layout.text_boxes[0][3].dist(on.layout.text_boxes[0][0]);
    assert!(height(&noted) > height(&alone) + 2.0 * TEXT_MM, "two lines more: {} and {}", height(&noted), height(&alone));
    let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![noted.group]);
    scene.add_fonts(noted.fonts);
    scene.validate().unwrap();
}

/// A drag keeps the first side, positive then negative, whose offset is on it ([`side_of`]: -0.0 is on
/// the positive side), and is refused when neither is.
#[test]
fn a_drag_keeps_the_first_side_its_offset_is_on() {
    let kept = on_its_side(|side| Ok((-0.0 * side, TextPlace::Centred)), NotDragged::WithinSet);
    assert_eq!(kept.map(|(offset, _)| (offset, offset.is_sign_negative())), Ok((0.0, true)), "-0.0 on the positive side");
    let negative = on_its_side(|side| Ok((side - 3.0, TextPlace::Centred)), NotDragged::WithinSet);
    assert_eq!(negative, Ok((-4.0, TextPlace::Centred)));
    assert_eq!(on_its_side(|side| Ok((-side, TextPlace::Centred)), NotDragged::BetweenEnds), Err(NotDragged::BetweenEnds));
}

/// A set's line dragged through a point ([`dragged`]) runs through it past what it measures: a
/// baseline's nearest member's line, above the holes or below them, and every ordinate leader's end.
/// A point between the highest hole and the lowest is refused, as is a text drag, whose numbers sit
/// on their members. An ordinate's leaders stand off what its view draws too, and end no nearer it
/// than the shortest set its layout draws.
#[test]
fn a_sets_line_is_dragged_past_its_outermost_point() {
    let (frame, fonts) = (view_at("1:1"), PaperFonts::new("", "en", true));
    let member = |value: f64| Member { measured: Measured { value, foreshortened: false }, text: format!("{value:.2}") };
    let mut holes = read(&[[0.0, 0.0], [10.0, 5.0], [30.0, 0.0], [60.0, 8.0]], "60");
    holes.text = None;
    holes.members = vec![member(10.0), member(30.0), member(60.0)];
    let at = Vec2::new;
    let baseline = DimensionKind::Baseline { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal };
    let ordinate = DimensionKind::Ordinate { origin: corner(), targets: Vec::new(), direction: LinearDirection::Horizontal };
    let drag = |kind: &DimensionKind, shape: ViewShape<'_>, p: Vec2| {
        let d = dimension(kind.clone(), 10.0, TextPlace::Centred);
        dragged(&d, &holes, &frame, 0.0, None, TextDirection::Aligned, &fonts, shape, Drag::Line(p), TEXT_MM).map(|(offset_mm, text)| Dimension {
            offset_mm,
            text,
            ..d
        })
    };
    let after = |kind: &DimensionKind, p: Vec2| {
        laid(&drag(kind, ViewShape::default(), p).unwrap_or_else(|why| panic!("{p:?}: {why:?}")), &holes, &frame).unwrap().group
    };
    // Above, 12 past the highest hole (y 8); below, 15 past the lowest (y 0).
    for (p, above) in [(at(25.0, 20.0), true), (at(25.0, -15.0), false)] {
        let tips = parts(&after(&baseline, p)).1;
        let heights = tips.iter().map(|tip| tip.y);
        let nearest = if above { heights.fold(f64::INFINITY, f64::min) } else { heights.fold(f64::NEG_INFINITY, f64::max) };
        assert!(tips.len() == 6 && close(nearest, p.y), "{p:?}: {tips:?}");
        let leaders = parts(&after(&ordinate, p)).0;
        assert!(leaders.len() == 4 && leaders.iter().all(|l| l.last().is_some_and(|end| close(end.y, p.y))), "{p:?}: {leaders:?}");
    }
    for kind in [&baseline, &ordinate] {
        assert_eq!(drag(kind, ViewShape::default(), at(25.0, 4.0)).map(|d| d.offset_mm), Err(NotDragged::WithinSet));
        let d = dimension(kind.clone(), 10.0, TextPlace::Centred);
        let text = dragged(&d, &holes, &frame, 0.0, None, TextDirection::Aligned, &fonts, ViewShape::default(), Drag::Text(at(25.0, 20.0)), TEXT_MM);
        assert_eq!(text, Err(NotDragged::MemberTexts));
    }
    // The view draws up to y 14: the ordinate's offset is from there, a baseline's from its highest hole.
    let boundary: Aabb2 = [at(-5.0, -2.0), at(70.0, 14.0)].into_iter().collect();
    let view = || ViewShape { boundary: Some(boundary), lines: None, neighbours: &[], centre_strokes: &[] };
    assert!(close(drag(&ordinate, view(), at(25.0, 34.0)).unwrap().offset_mm, 20.0));
    assert!(close(drag(&baseline, view(), at(25.0, 34.0)).unwrap().offset_mm, 26.0));
    // Nearer the view than the shortest set, its leaders end where the layout draws them.
    assert!(close(drag(&ordinate, view(), at(25.0, 14.5)).unwrap().offset_mm, SHORTEST_SET_MM));
    assert_eq!(drag(&ordinate, view(), at(25.0, 10.0)).map(|d| d.offset_mm), Err(NotDragged::WithinSet), "inside what the view draws");
}

/// The effective text height: the dimension's own when it sets one, the drawing's otherwise.
#[test]
fn the_text_height_is_the_dimensions_own_or_the_drawings() {
    use solidcraft_doc::ids::IdSource;
    use solidcraft_geom::drawing_sheet::{Orientation, PaperSize, Sheet};
    let mut ids = IdSource::seeded(3890);
    let a4 = Sheet::standard(PaperSize::A4, Orientation::Landscape);
    let mut drawing = Drawing::new("Bare", "en", "Sheet 1", a4, None, &Default::default(), &mut ids).unwrap();
    let follows = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    assert_eq!(text_height_mm(&drawing, &follows), drawing.text_height);
    drawing.text_height = 7.0;
    assert_eq!(text_height_mm(&drawing, &follows), 7.0);
    let own = Dimension { text_height: Some(5.0), ..follows };
    assert_eq!(text_height_mm(&drawing, &own), 5.0);
}

/// A dimension's text is set at the height asked for, and a set's spacing follows it, scaled.
#[test]
fn a_dimensions_text_and_set_spacing_follow_the_text_height() {
    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let r = read(&[[0.0, 0.0], [40.0, 0.0]], "40.00");
    let group_at = |height| {
        paper_group(
            &d,
            &r,
            &view_at("1:1"),
            0.0,
            None,
            LineGroup::DEFAULT,
            [EndStyle::default(); 2],
            TextDirection::Aligned,
            &PaperFonts::new("", "en", true),
            ViewShape::default(),
            height,
        )
        .unwrap()
        .group
    };
    // How far the text runs from its line's start to the end of its last glyph, in millimetres.
    let width = |group: &Group| runs(group)[0].glyphs.last().map_or(0.0, |g| g.x + g.advance);
    let (small, big) = (group_at(TEXT_MM), group_at(2.0 * TEXT_MM));
    assert!(close(width(&big), 2.0 * width(&small)), "{} vs {}", width(&big), width(&small));
    assert!((width(&small) - measured("40.00")).abs() < 1e-6, "{} vs {}", width(&small), measured("40.00"));
    assert!(close(stack_mm_for(2.0 * TEXT_MM), 2.0 * stack_mm_for(TEXT_MM)));
}

/// An exact (basic) dimension's number is drawn in a closed box, a little larger than its text and
/// at the dimension's line width; a normal one has no box.
#[test]
fn an_exact_dimension_draws_its_number_in_a_box() {
    let normal = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let exact = Dimension { role: DimensionRole::Exact, ..normal.clone() };
    let r = read(&[[0.0, 0.0], [40.0, 0.0]], "40.00");
    let closed = |on: &OnPaper| -> Vec<Vec<Vec2>> {
        on.group
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Stroke { path, closed: true, .. } => {
                    Some(path.iter().filter_map(|s| if let Seg2::Line { a, .. } = s { Some(*a) } else { None }).collect())
                }
                _ => None,
            })
            .collect()
    };
    let plain = laid(&normal, &r, &view_at("1:1")).unwrap();
    assert!(closed(&plain).is_empty());
    let on = laid(&exact, &r, &view_at("1:1")).unwrap();
    let boxes = closed(&on);
    assert_eq!(boxes.len(), 1, "{boxes:?}");
    let around = &on.layout.text_boxes[0];
    assert_eq!(boxes[0].as_slice(), around.as_slice(), "the box is the text's box");
    let width = |corners: &[Vec2; 4]| corners[0].dist(corners[1]);
    assert!(width(around) > width(&plain.layout.text_boxes[0]), "{around:?} wider than {:?}", plain.layout.text_boxes[0]);
    let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group]);
    scene.add_fonts(on.fonts);
    scene.validate().unwrap();
}

/// Linear extension lines for edge-on circular rims start `SIZES.gap` past the outer rim endpoint
/// on the dimension's side instead of from the circle's centre inside the part, on both
/// unturned and rotated views (aligned ISO and unidirectional ASME text); a reach segment that is
/// not perpendicular to the measurement direction is ignored.
#[test]
fn linear_extension_lines_clear_edge_on_rim_reach_with_gap() {
    let linear_kind = DimensionKind::Linear {
        a: solidcraft_doc::drawing::dimension::ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint {
            body: "Shaft".into(),
            origin_feature: 1,
            edges: vec!["F1:rim_a".into()],
            centre: true,
            end_of_first: None,
            extreme: None,
            path: Vec::new(),
        }),
        b: solidcraft_doc::drawing::dimension::ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint {
            body: "Shaft".into(),
            origin_feature: 1,
            edges: vec!["F1:rim_b".into()],
            centre: true,
            end_of_first: None,
            extreme: None,
            path: Vec::new(),
        }),
        direction: LinearDirection::Horizontal,
        reading: Reading::Projected,
    };
    let mut r = read(&[[-20.0, 0.0], [0.0, 0.0]], "20.00");
    // Left rim R10 at x = -20 (z in [-10, 10]), right rim R6 at x = 0 (z in [-6, 6]).
    r.reach = [vec![[Vec3::new(-20.0, 0.0, -10.0), Vec3::new(-20.0, 0.0, 10.0)]], vec![[Vec3::new(0.0, 0.0, -6.0), Vec3::new(0.0, 0.0, 6.0)]]];
    let fonts = PaperFonts::new("", "en", true);
    let view = view_at("1:1");

    for (offset, sign) in [(20.0, 1.0), (-20.0, -1.0)] {
        let d = dimension(linear_kind.clone(), offset, TextPlace::Centred);
        let on = paper_group(
            &d,
            &r,
            &view,
            0.0,
            None,
            LineGroup::DEFAULT,
            [EndStyle::default(); 2],
            TextDirection::Aligned,
            &fonts,
            ViewShape::default(),
            TEXT_MM,
        )
        .unwrap();
        let exts: Vec<&Vec<Vec2>> = on.layout.lines.iter().filter(|(role, _)| *role == LineRole::Extension).map(|(_, l)| l).collect();
        assert_eq!(exts.len(), 2, "two extension lines at offset {offset}");
        assert!(close(exts[0][0].x, -20.0) && close(exts[0][0].y, sign * (10.0 + SIZES.gap)), "left ext start {:?}", exts[0][0]);
        assert!(close(exts[1][0].x, 0.0) && close(exts[1][0].y, sign * (6.0 + SIZES.gap)), "right ext start {:?}", exts[1][0]);
    }

    // On a 90°-turned view (`turn.back` maps into view-local axes and `paper_group` turns back
    // onto paper), both ISO aligned and ASME unidirectional text keep the rim gap.
    let aligned_kind = match linear_kind.clone() {
        DimensionKind::Linear { a, b, reading, .. } => DimensionKind::Linear { a, b, direction: LinearDirection::Aligned, reading },
        other => other,
    };
    for text_dir in [TextDirection::Aligned, TextDirection::Unidirectional] {
        let d = dimension(aligned_kind.clone(), 20.0, TextPlace::Centred);
        let on =
            paper_group(&d, &r, &view, 90.0, None, LineGroup::DEFAULT, [EndStyle::default(); 2], text_dir, &fonts, ViewShape::default(), TEXT_MM)
                .unwrap();
        let exts: Vec<&Vec<Vec2>> = on.layout.lines.iter().filter(|(role, _)| *role == LineRole::Extension).map(|(_, l)| l).collect();
        assert_eq!(exts.len(), 2, "rotated {text_dir:?}");
        // `turn.back` rotates (-20,0)->(0,20), so `LineCoords::forward` runs +Y and +offset sits
        // at -X in view-local coords, which turns back to -Y on paper (below the rims).
        assert!(close(exts[0][0].x, -20.0) && close(exts[0][0].y, -(10.0 + SIZES.gap)), "rotated left {text_dir:?}: {:?}", exts[0][0]);
        assert!(close(exts[1][0].x, 0.0) && close(exts[1][0].y, -(6.0 + SIZES.gap)), "rotated right {text_dir:?}: {:?}", exts[1][0]);
    }

    // A reach segment parallel to the measurement direction is ignored (starts at centre + gap).
    let mut parallel = read(&[[-20.0, 0.0], [0.0, 0.0]], "20.00");
    parallel.reach = [vec![[Vec3::new(-30.0, 0.0, 0.0), Vec3::new(-10.0, 0.0, 0.0)]], Vec::new()];
    let d = dimension(linear_kind, 20.0, TextPlace::Centred);
    let on = paper_group(
        &d,
        &parallel,
        &view,
        0.0,
        None,
        LineGroup::DEFAULT,
        [EndStyle::default(); 2],
        TextDirection::Aligned,
        &fonts,
        ViewShape::default(),
        TEXT_MM,
    )
    .unwrap();
    let exts: Vec<&Vec<Vec2>> = on.layout.lines.iter().filter(|(role, _)| *role == LineRole::Extension).map(|(_, l)| l).collect();
    assert!(close(exts[0][0].y, SIZES.gap), "parallel reach ignored: {:?}", exts[0][0]);
}
/// A dimension between centres starts its extension lines `SIZES.gap` past a centre mark's arm that
/// lies along them (#32487), as a linear one does past an edge-on rim; a reach along the measuring
/// direction is ignored.
#[test]
fn centres_extension_lines_start_past_the_marks_arms() {
    use solidcraft_doc::drawing::dimension::CentreEnd;
    let kind =
        DimensionKind::Centres { a: CentreEnd::Mark(1), b: CentreEnd::Mark(2), direction: LinearDirection::Horizontal, reading: Reading::Projected };
    let mut r = read(&[[-20.0, 0.0], [0.0, 0.0]], "20.00");
    // Each mark's vertical arms, its rim at 4 and 2 past it.
    r.reach = [vec![[Vec3::new(-20.0, 0.0, -6.0), Vec3::new(-20.0, 0.0, 6.0)]], vec![[Vec3::new(0.0, 0.0, 6.0), Vec3::new(0.0, 0.0, -6.0)]]];
    let extensions = |resolved: &Resolved, offset: f64| {
        let on = laid(&dimension(kind.clone(), offset, TextPlace::Centred), resolved, &view_at("1:1")).unwrap();
        on.layout.lines.iter().filter(|(role, _)| *role == LineRole::Extension).map(|(_, l)| l[0]).collect::<Vec<Vec2>>()
    };
    for (offset, sign) in [(20.0, 1.0), (-20.0, -1.0)] {
        let starts = extensions(&r, offset);
        assert_eq!(starts.len(), 2, "two extension lines at offset {offset}");
        assert!(starts.iter().all(|p| close(p.y, sign * (6.0 + SIZES.gap))), "past the arms: {starts:?}");
    }
    r.reach = [vec![[Vec3::new(-26.0, 0.0, 0.0), Vec3::new(-14.0, 0.0, 0.0)]], Vec::new()];
    assert!(close(extensions(&r, 20.0)[0].y, SIZES.gap), "an arm along the distance is ignored");
}

/// A length, an angle and a diameter, each with what it measures and its text.
fn gap_cases() -> Vec<(DimensionKind, Vec<[f64; 2]>, &'static str)> {
    vec![
        (length(LinearDirection::Horizontal), vec![[0.0, 0.0], [40.0, 0.0]], "40.00"),
        (
            DimensionKind::Angle { a: arm(), b: arm(), reading: Reading::Projected, other_side: false },
            vec![[0.0, 0.0], [30.0, 0.0], [0.0, 0.0], [20.0, 20.0]],
            "45.00\u{b0}",
        ),
        (DimensionKind::Radial { edge: edge(), diameter: true, linear: None }, vec![[0.0, 0.0], [6.0, 0.0], [-6.0, 0.0], [6.0, 0.0]], "\u{d8}12.00"),
    ]
}

/// A dimension that sets no text gap draws item for item as one that sets the gap every dimension
/// keeps, 1 mm, on each kind and in both text directions: a drawing saved before a dimension could
/// set its own gap draws as it did (#32090).
#[test]
fn a_dimension_without_its_own_text_gap_draws_as_one_at_the_usual_gap() {
    assert!(close(GAP_MM, 1.0) && close(SIZES.gap, 1.0), "the gaps every drawing was drawn with");
    for (kind, points, text) in gap_cases() {
        let r = read(&points, text);
        let follows = dimension(kind, 10.0, TextPlace::Centred);
        let own = Dimension { text_gap_mm: Some(1.0), ..follows.clone() };
        for direction in [TextDirection::Aligned, TextDirection::Unidirectional] {
            let a = laid_as(&follows, &r, &view_at("1:1"), 0.0, direction).unwrap();
            let b = laid_as(&own, &r, &view_at("1:1"), 0.0, direction).unwrap();
            assert_eq!(a.group, b.group, "{text} {direction:?}");
            assert_eq!(a.layout, b.layout, "{text} {direction:?}");
        }
    }
}

/// A dimension's own text gap never moves its extension lines: they keep their gap from what they
/// measure, on each kind and in both text directions. Above an unbroken line only the text moves,
/// by the gap's change (#32090).
#[test]
fn a_dimensions_text_gap_moves_its_text_and_never_its_extension_lines() {
    let extensions = |on: &OnPaper| on.layout.lines.iter().filter(|(role, _)| *role == LineRole::Extension).cloned().collect::<Vec<_>>();
    for (kind, points, text) in gap_cases() {
        let r = read(&points, text);
        let at = |gap, direction| {
            let d = Dimension { text_gap_mm: Some(gap), ..dimension(kind.clone(), 10.0, TextPlace::Centred) };
            laid_as(&d, &r, &view_at("1:1"), 0.0, direction).unwrap()
        };
        for direction in [TextDirection::Aligned, TextDirection::Unidirectional] {
            assert_eq!(extensions(&at(1.0, direction)), extensions(&at(5.0, direction)), "{text} {direction:?}");
        }
    }
    let r = read(&[[0.0, 0.0], [40.0, 0.0]], "40.00");
    let at = |gap| {
        laid(&Dimension { text_gap_mm: Some(gap), ..dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred) }, &r, &view_at("1:1"))
            .unwrap()
    };
    let (near, far) = (at(1.0), at(5.0));
    assert_eq!(extensions(&near).len(), 2);
    assert_eq!((&near.layout.lines, &near.layout.arrows), (&far.layout.lines, &far.layout.arrows));
    assert_eq!(near.layout.painted_dimension_lines, far.layout.painted_dimension_lines);
    let (a, b) = (near.layout.text_boxes[0], far.layout.text_boxes[0]);
    assert!(a.iter().zip(&b).all(|(p, q)| close(q.x, p.x) && close(q.y, p.y + 4.0)), "4 mm higher: {a:?} {b:?}");
}

/// The centre of `on`'s first text box on the sheet.
fn text_centre(on: &OnPaper) -> Vec2 {
    on.layout.text_boxes[0].iter().fold(Vec2::ZERO, |sum, p| sum + *p) * 0.25
}

/// A dimension's own choice of text above or in its line draws as the standard that sets it so
/// draws it, either way round; with no choice it follows its standard (#27222).
#[test]
fn a_dimensions_text_line_overrides_its_standard() {
    use solidcraft_doc::drawing::dimension::TextLine;
    let r = read(&[[0.0, 0.0], [40.0, 0.0]], "40.00");
    let plain = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    for (line, as_standard, other) in [
        (TextLine::Above, TextDirection::Aligned, TextDirection::Unidirectional),
        (TextLine::InLine, TextDirection::Unidirectional, TextDirection::Aligned),
    ] {
        let own = Dimension { text_line: Some(line), ..plain.clone() };
        let want = laid_as(&plain, &r, &view_at("1:1"), 0.0, as_standard).unwrap();
        for rotation in [0.0, 90.0] {
            let want = laid_as(&plain, &r, &view_at("1:1"), rotation, as_standard).unwrap();
            let got = laid_as(&own, &r, &view_at("1:1"), rotation, other).unwrap();
            assert_eq!((got.group, got.layout), (want.group, want.layout), "{line:?} at {rotation}");
        }
        assert_eq!(laid_as(&own, &r, &view_at("1:1"), 0.0, as_standard).unwrap().layout, want.layout, "{line:?} as its standard");
    }
}

/// A text near or beyond an end of its line stands by the end the sheet shows on the left or the
/// right, on a level line and an upright one and on a view turned any quarter turn: on an upright
/// line the lower end is the left. A dragged text keeps its own place (#27222).
#[test]
fn a_dimensions_text_stands_by_the_end_it_chooses() {
    use solidcraft_doc::drawing::dimension::TextAlong;
    // Aligned, so the line measures its 40 mm whichever way the view turns it.
    let with = |along, text| Dimension { text_along: Some(along), ..dimension(length(LinearDirection::Aligned), 10.0, text) };
    // The read points are the sheet's: a level line, and an upright one.
    for (points, upright) in [([[0.0, 0.0], [40.0, 0.0]], false), ([[0.0, 0.0], [0.0, 40.0]], true)] {
        let r = read(&points, "40.00");
        // Along the sheet's x for a level line, its y for an upright one.
        let along = |p: Vec2| if upright { p.y } else { p.x };
        for direction in [TextDirection::Aligned, TextDirection::Unidirectional] {
            for rotation in [0.0, 180.0, 90.0, 270.0] {
                let middle = text_centre(
                    &laid_as(&dimension(length(LinearDirection::Aligned), 10.0, TextPlace::Centred), &r, &view_at("1:1"), rotation, direction)
                        .unwrap(),
                );
                for (choice, left) in
                    [(TextAlong::NearLeft, true), (TextAlong::BeyondLeft, true), (TextAlong::NearRight, false), (TextAlong::BeyondRight, false)]
                {
                    let at = text_centre(&laid_as(&with(choice, TextPlace::Centred), &r, &view_at("1:1"), rotation, direction).unwrap());
                    let by = along(at) - along(middle);
                    assert!(
                        if left { by < -5.0 } else { by > 5.0 },
                        "{choice:?} at {rotation} {direction:?}, upright {upright}: {at:?} from {middle:?}"
                    );
                }
                // Beyond stands past the end: further from the middle than half the 40 mm line.
                let beyond =
                    text_centre(&laid_as(&with(TextAlong::BeyondLeft, TextPlace::Centred), &r, &view_at("1:1"), rotation, direction).unwrap());
                assert!(along(middle) - along(beyond) > 20.0, "beyond at {rotation} {direction:?}, upright {upright}: {beyond:?}");
            }
        }
    }
    let r = read(&[[0.0, 0.0], [40.0, 0.0]], "40.00");
    let dragged = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::At([30.0, 10.0]));
    let a = laid(&dragged, &r, &view_at("1:1")).unwrap();
    let b = laid(&with(TextAlong::NearLeft, TextPlace::At([30.0, 10.0])), &r, &view_at("1:1")).unwrap();
    assert_eq!(a.layout, b.layout, "a dragged text keeps its own place");
}

/// An angle's text near or beyond an end of its arc stands by its counter-clockwise end for the
/// left, as the arc is seen from its vertex, and by the clockwise end for the right (#27222).
#[test]
fn an_angles_text_stands_by_the_end_it_chooses() {
    use solidcraft_doc::drawing::dimension::TextAlong;
    let (kind, points, text) = gap_cases().swap_remove(1);
    let r = read(&points, text);
    // The 45° angle opens from the x axis: its counter-clockwise end at 45°.
    let angle_of = |along: Option<TextAlong>| {
        let d = Dimension { text_along: along, ..dimension(kind.clone(), 50.0, TextPlace::Centred) };
        let at = text_centre(&laid(&d, &r, &view_at("1:1")).unwrap());
        at.y.det_atan2(at.x).to_degrees()
    };
    let middle = angle_of(None);
    assert!((middle - 22.5).abs() < 1.0, "{middle}");
    assert!(angle_of(Some(TextAlong::NearLeft)) > middle + 3.0 && angle_of(Some(TextAlong::NearLeft)) < 45.0);
    assert!(angle_of(Some(TextAlong::NearRight)) < middle - 3.0 && angle_of(Some(TextAlong::NearRight)) > 0.0);
    assert!(angle_of(Some(TextAlong::BeyondLeft)) > 45.0, "past the 45° ray");
    assert!(angle_of(Some(TextAlong::BeyondRight)) < 0.0, "below the x axis");
}

/// A dimension's text `template` as the drawing shows it, `number` for `{value}`: a GD&T symbol's
/// token is its mark ([`text_shown`]).
fn shown(template: &str, number: &str) -> String {
    text_shown(template, Some(number))
}

/// The last `n` items of `group`: a text's GD&T symbols are drawn after its runs.
fn last(group: &Group, n: usize) -> &[Item] {
    &group.items[group.items.len() - n..]
}

/// `item`'s numbers in order (a stroke's width and whether it closes, then each piece's points,
/// radius and angles; a fill's pieces), to compare drawings within a tolerance.
fn numbers(item: &Item) -> Vec<f64> {
    let piece = |seg: &Seg2| match *seg {
        Seg2::Line { a, b } => vec![a.x, a.y, b.x, b.y],
        Seg2::Arc { center, radius, start, sweep } => vec![center.x, center.y, radius, start, sweep],
        _ => vec![f64::NAN],
    };
    match item {
        Item::Stroke { path, closed, width_mm, .. } => {
            [*width_mm, f64::from(u8::from(*closed))].into_iter().chain(path.iter().flat_map(piece)).collect()
        }
        Item::Fill { region } => std::iter::once(&region.outer).chain(&region.holes).flat_map(|l| l.segs.iter().flat_map(piece)).collect(),
        _ => vec![f64::NAN],
    }
}

/// Whether `a` and `b` are the same items, number for number within 1e-9.
fn same_items(a: &[Item], b: &[Item]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            let (a, b) = (numbers(a), numbers(b));
            a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| close(*x, *y))
        })
}

/// The box round `items`' strokes and fills.
fn ink_box(items: &[Item]) -> Aabb2 {
    let segs = |item: &Item| match item {
        Item::Stroke { path, .. } => path.clone(),
        Item::Fill { region } => region.outer.segs.clone(),
        _ => Vec::new(),
    };
    items.iter().flat_map(segs).fold(Aabb2::EMPTY, |all, seg| all.union(&seg.bounds()))
}

/// The middle of a box.
fn middle(b: &Aabb2) -> Vec2 {
    (b.min + b.max) * 0.5
}

/// Each of the 14 GD&T symbols, alone in a dimension's text at 3.5 mm (#32090), is its feature
/// control frame's symbol item for item ([`gdt::symbol`] at that height), moved to its text's
/// place: its square from the text box's start, centred half a capital above the baseline, its lines
/// 0.35 mm wide. No text run holds a symbol's mark, beside words either.
#[test]
fn a_gdt_symbol_in_dimension_text_is_the_frames_strokes_at_its_text_height() {
    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let points = [[0.0, 0.0], [80.0, 0.0]];
    for c in Characteristic::ALL.iter().copied() {
        let on = laid(&d, &read(&points, &shown(&format!("{{{}}}", symbol_name(c)), "80.00")), &view_at("1:1")).unwrap();
        assert!(on.why.is_none() && runs(&on.group).is_empty(), "{c:?}: {:?} {:?}", on.why, runs(&on.group));
        assert_eq!(on.layout.text_boxes.len(), 1, "{c:?}: {:?}", on.layout);
        let [start, end, ..] = on.layout.text_boxes[0];
        assert!(close(end.x - start.x, 2.0 * TEXT_MM) && close(end.y, start.y), "{c:?}: the frame's square wide: {start:?} {end:?}");
        let frame = gdt::symbol(c, Style { text_height_mm: TEXT_MM }).unwrap();
        let by = start - Vec2::new(0.0, TEXT_MM * 0.5);
        let want = crate::drawing_scene::moved(&Group { object: 0, kind: ObjectKind::Dimension, items: frame.items }, by).items;
        let drawn = last(&on.group, want.len());
        assert!(same_items(drawn, &want), "{c:?}: {drawn:?} for {want:?}");
        assert!(drawn.iter().all(|item| !matches!(item, Item::Stroke { width_mm, .. } if !close(*width_mm, 0.35))), "{c:?}: h/10");
    }
    let on = laid(&d, &read(&points, &shown("{position} {value} {total_runout}", "80.00")), &view_at("1:1")).unwrap();
    let texts: Vec<&str> = runs(&on.group).iter().map(|run| run.text.as_str()).collect();
    assert!(on.why.is_none() && !texts.is_empty(), "{:?} {texts:?}", on.why);
    assert!(texts.iter().all(|text| !text.chars().any(|c| ('\u{FDD0}'..='\u{FDDD}').contains(&c))), "no run holds a mark: {texts:?}");
}

/// A text height outside the frame's lettering range (1.8 to 20 mm), still a dimension's (1 to 50),
/// scales the symbol and never refuses it: perpendicularity's upright stroke stands from the
/// baseline to the capitals' height, its lines a tenth of that wide, its square 2 × the height.
#[test]
fn a_symbol_below_or_above_the_frames_lettering_range_is_scaled_not_refused() {
    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let r = read(&[[0.0, 0.0], [80.0, 0.0]], &shown("{perpendicularity}", "80.00"));
    for cap in [1.0, 1.79, 1.8, 20.0, 20.01, 50.0] {
        let fonts = PaperFonts::new("", "en", true);
        let on = paper_group(
            &d,
            &r,
            &view_at("1:1"),
            0.0,
            None,
            LineGroup::DEFAULT,
            [EndStyle::default(); 2],
            TextDirection::Aligned,
            &fonts,
            ViewShape::default(),
            cap,
        )
        .unwrap();
        assert!(on.why.is_none(), "{cap}: {:?}", on.why);
        let [start, end, ..] = on.layout.text_boxes[0];
        assert!(close(start.dist(end), 2.0 * cap), "{cap}: {start:?} {end:?}");
        let marks = last(&on.group, 2);
        let ink = ink_box(marks);
        assert!(close(ink.min.y, start.y) && close(ink.max.y, start.y + cap), "{cap}: ink {ink:?} from {start:?}");
        assert!(marks.iter().all(|item| matches!(item, Item::Stroke { width_mm, .. } if close(*width_mm, cap / 10.0))), "{cap}: {marks:?}");
    }
}

/// A symbol turns with its text: aligned along a line at 0, 45, 90 and 135 degrees (and upright,
/// reading from the right) and level on views turned that far, its ink's middle stays one capital
/// along the text box from its start and half a capital up.
#[test]
fn a_symbol_turns_with_its_text_at_0_45_90_and_135_degrees() {
    let s = FRAC_1_SQRT_2;
    let d = dimension(length(LinearDirection::Aligned), 10.0, TextPlace::Centred);
    let text = shown("{position}", "80.00");
    let at_its_place = |on: &OnPaper, case: &str| {
        let [start, end, ..] = on.layout.text_boxes[0];
        let dir = (end - start).normalized().unwrap();
        let want = start + dir * TEXT_MM + dir.perp() * (TEXT_MM * 0.5);
        let got = middle(&ink_box(last(&on.group, 3)));
        assert!(got.dist(want) < 1e-9, "{case}: {got:?} for {want:?}");
    };
    for points in
        [[[0.0, 0.0], [80.0, 0.0]], [[0.0, 0.0], [80.0, 80.0]], [[0.0, 0.0], [0.0, 80.0]], [[80.0, 0.0], [0.0, 80.0]], [[0.0, 80.0], [0.0, 0.0]]]
    {
        let on = laid(&d, &read(&points, &text), &view_at("1:1")).unwrap();
        at_its_place(&on, &format!("aligned {points:?}"));
    }
    for rotation in [0.0, 45.0, 90.0, 135.0] {
        let on = laid_as(&d, &read(&[[0.0, 0.0], [80.0 * s, 80.0 * s]], &text), &view_at("1:1"), rotation, TextDirection::Unidirectional).unwrap();
        let [start, end, ..] = on.layout.text_boxes[0];
        assert!(close(end.y, start.y), "unidirectional at {rotation}: level");
        at_its_place(&on, &format!("unidirectional at {rotation}"));
    }
}

/// A symbol at the start or the end of a text widens its box by its square (2 × the capitals), the
/// words starting after a symbol before them; a text of a symbol alone has a box all the same. The
/// arrows fit by the wider box: inside just past the span that holds it, outside just short.
#[test]
fn a_symbol_at_the_start_or_end_or_alone_widens_the_text_box_by_its_advance() {
    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let points = [[0.0, 0.0], [80.0, 0.0]];
    let width = |on: &OnPaper| on.layout.text_boxes[0][1].x - on.layout.text_boxes[0][0].x;
    let words = measured("80.00");
    for template in ["{position}{value}", "{value}{flatness}"] {
        let on = laid(&d, &read(&points, &shown(template, "80.00")), &view_at("1:1")).unwrap();
        assert!(on.why.is_none() && on.layout.text_boxes.len() == 1, "{template}: {:?}", on.why);
        assert!(close(width(&on), words + 2.0 * TEXT_MM), "{template}: {}", width(&on));
        let run = runs(&on.group)[0];
        let from = if template.starts_with("{position}") { 2.0 * TEXT_MM } else { 0.0 };
        assert!(close(run.origin.x - on.layout.text_boxes[0][0].x, from), "{template}: {:?}", run.origin);
    }
    let alone = laid(&d, &read(&points, &shown("{position}", "80.00")), &view_at("1:1")).unwrap();
    assert!(alone.layout.text_boxes.len() == 1 && close(width(&alone), 2.0 * TEXT_MM), "{:?}", alone.layout);
    let outside = |span: f64| {
        let on = laid(&d, &read(&[[0.0, 0.0], [span, 0.0]], &shown("{position}{value}", "80.00")), &view_at("1:1")).unwrap();
        parts(&on.group).0.iter().flatten().any(|p| p.x < -1.0 || p.x > span + 1.0)
    };
    let fits = words + 2.0 * TEXT_MM + 2.0 * SIZES.gap + 2.0 * SIZES.arrow;
    assert!(!outside(fits + 0.01) && outside(fits - 0.01), "the arrows flip at {fits}");
}

/// A symbol beside a stacked tolerance stays on the value's line: one before the nominal stands
/// level with it, half a capital up, before it; one after the stack likewise, after the stack; the
/// notes above and below stay lines of their own (#32090).
#[test]
fn a_symbol_beside_a_stacked_tolerance_stays_on_the_value_line() {
    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let points = [[0.0, 0.0], [40.0, 0.0]];
    let (position, flatness) = (shown("{position}", ""), shown("{flatness}", ""));
    let (before, after) = (format!("NOTE A\n{position} 40.00"), format!(" {flatness}\nNOTE B"));
    let stacked = Resolved {
        tolerance: Some(ResolvedTolerance::Stacked { before: before.clone(), upper: "+0.20".into(), lower: "−0.10".into(), after: after.clone() }),
        ..read(&points, &format!("{before} +0.20/−0.10{after}"))
    };
    let on = laid(&d, &stacked, &view_at("1:1")).unwrap();
    assert!(on.why.is_none(), "{:?}", on.why);
    let texts = runs(&on.group);
    let at = |text: &str| texts.iter().find(|run| run.text.trim() == text).map(|run| run.origin).unwrap_or_else(|| panic!("no {text}: {texts:?}"));
    let (above, nominal, upper, below) = (at("NOTE A"), at("40.00"), at("+0.20"), at("NOTE B"));
    // Position's three strokes, then flatness's one, after every run.
    let marks = last(&on.group, 4);
    let (p, f) = (middle(&ink_box(&marks[..3])), middle(&ink_box(&marks[3..])));
    assert!(close(p.y, nominal.y + TEXT_MM * 0.5) && close(f.y, nominal.y + TEXT_MM * 0.5), "on the value's line: {p:?} {f:?} {nominal:?}");
    assert!(p.x < nominal.x && f.x > upper.x, "before the nominal and after the stack: {p:?} {f:?}");
    assert!(above.y > p.y && below.y < nominal.y, "the notes stay lines of their own: {texts:?}");
    let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group]);
    scene.add_fonts(on.fonts);
    scene.validate().unwrap();
}

/// One text holding a field of its sheet, `{qty}` and a GD&T symbol together (#32090) is drawn in
/// the order written: the field's value and the count as words, then the symbol's own strokes,
/// then the number, each after the one before it along the line.
#[test]
fn a_field_a_count_and_a_symbol_in_one_dimension_text_are_drawn_in_order() {
    let field = |source: FieldSource, key: &str| match (source, key) {
        (FieldSource::Sheet, "number") => "2".to_owned(),
        _ => String::new(),
    };
    let template = "SHEET {sheet.number} {qty}X {position} {value}";
    let text = shown(&text_with_quantity(&text_with_fields(template, field), Some(4)), "80.00");
    let d = dimension(length(LinearDirection::Horizontal), 10.0, TextPlace::Centred);
    let on = laid(&d, &read(&[[0.0, 0.0], [80.0, 0.0]], &text), &view_at("1:1")).unwrap();
    assert!(on.why.is_none() && on.layout.text_boxes.len() == 1, "{:?} {:?}", on.why, on.layout);
    let mut texts = runs(&on.group);
    texts.sort_by(|a, b| a.origin.x.total_cmp(&b.origin.x));
    let words: Vec<&str> = texts.iter().flat_map(|run| run.text.split_whitespace()).collect();
    assert_eq!(words, ["SHEET", "2", "4X", "80.00"], "the field's value, the count, then the number");
    let frame = gdt::symbol(Characteristic::Position, Style { text_height_mm: TEXT_MM }).unwrap();
    let marks = last(&on.group, frame.items.len());
    assert!(marks.iter().all(|item| matches!(item, Item::Stroke { width_mm, .. } if close(*width_mm, 0.35))), "the frame's strokes: {marks:?}");
    let ink = ink_box(marks);
    let at = |words: &str| texts.iter().find(|run| run.text.contains(words)).unwrap_or_else(|| panic!("no {words}: {texts:?}"));
    let (count, number) = (at("4X"), at("80.00"));
    assert!(count.origin.x + count.reach() <= ink.min.x + 1e-9, "the symbol after the count: {ink:?} {count:?}");
    assert!(ink.max.x <= number.origin.x + 1e-9, "and before the number: {ink:?} {number:?}");
}

/// The view's lines as one stroke of `seg`, `width_mm` wide, dashed by `pattern` when it has one.
fn one_stroke(seg: Seg2, width_mm: f64, pattern: Option<solidcraft_geom::paper::Dashes>) -> Group {
    Group { object: 8, kind: ObjectKind::View, items: vec![Item::Stroke { path: vec![seg], closed: false, width_mm, pattern }] }
}

/// Each extension line's start in `on`'s layout, lowest first.
fn extension_starts(on: &OnPaper) -> Vec<Vec2> {
    let mut starts: Vec<Vec2> = lines_as(&on.layout, LineRole::Extension).iter().map(|line| line[0]).collect();
    starts.sort_by(|a, b| a.y.total_cmp(&b.y));
    starts
}

/// An extension line starts a gap past the outer end of a visible edge it is in line with (#32542): a
/// riser 30 high from (0, 0), its length's line 20 to its right, and the base's top edge from (0, 0) to
/// (10, 0) drawn as a visible edge: the lower extension line starts at (11, 0), not (1, 0). The same
/// edge drawn dashed (hidden), as thin as a hatch line, or 0.5 off the line isn't in line: (1, 0), as
/// with no lines at all. Nothing is in line with the upper end: (1, 30) every time.
#[test]
fn an_extension_line_starts_past_a_visible_edge_in_line_and_not_a_hidden_or_thin_one() {
    let d = dimension(length(LinearDirection::Aligned), -20.0, TextPlace::Centred);
    let r = read(&[[0.0, 0.0], [0.0, 30.0]], "30.00");
    let fonts = PaperFonts::new("", "en", true);
    let (wide, thin) = (LineKind::Visible.width_mm(LineGroup::DEFAULT), LineKind::Thin.width_mm(LineGroup::DEFAULT));
    let starts_of = |d: &Dimension, lines: Option<Group>| {
        let shape = ViewShape { boundary: None, lines: lines.as_ref(), neighbours: &[], centre_strokes: &[] };
        extension_starts(
            &paper_group(
                d,
                &r,
                &view_at("1:1"),
                0.0,
                None,
                LineGroup::DEFAULT,
                [EndStyle::default(); 2],
                TextDirection::Aligned,
                &fonts,
                shape,
                TEXT_MM,
            )
            .unwrap(),
        )
    };
    let starts = |lines: Option<Group>| starts_of(&d, lines);
    let base = |y: f64| Seg2::Line { a: Vec2::new(0.0, y), b: Vec2::new(10.0, y) };
    let from = |x: f64| [Vec2::new(x, 0.0), Vec2::new(1.0, 30.0)];
    let visible = starts(Some(one_stroke(base(0.0), wide, None)));
    assert!(same_points(&visible, &from(11.0)), "{visible:?}");
    // A dimension from an older drawing keeps starting at its point (1, 0), as it did before #32542.
    let older = Dimension { extension_from_point: true, ..d.clone() };
    let kept = starts_of(&older, Some(one_stroke(base(0.0), wide, None)));
    assert!(same_points(&kept, &from(1.0)), "an older drawing's dimension: {kept:?}");
    let hidden = Some(solidcraft_geom::paper::Dashes { lengths_mm: vec![3.0, 1.5], phase_mm: 0.0 });
    let not_in_line = [
        ("no lines", None),
        ("dashed", Some(one_stroke(base(0.0), wide, hidden))),
        ("thin", Some(one_stroke(base(0.0), thin, None))),
        ("beside", Some(one_stroke(base(0.5), wide, None))),
    ];
    for (what, lines) in not_in_line {
        let got = starts(lines);
        assert!(same_points(&got, &from(1.0)), "{what}: {got:?}");
    }
}

/// The same riser and edge on a view turned 30 degrees, both drawn turned on paper: the edge is still
/// in line after the turn (parallel within 1e-9), so the lower extension line starts at (11, 0) on the
/// view's own axes, turned onto paper with it, and the upper one at (1, 30) turned.
#[test]
fn an_in_line_edge_on_a_view_turned_30_degrees_is_found() {
    let (sin, cos) = solidcraft_doc::drawing::view::turn_sin_cos(30.0);
    let turned = |x: f64, y: f64| Vec2::new(cos * x - sin * y, sin * x + cos * y);
    let at = |x: f64, y: f64| {
        let p = turned(x, y);
        [p.x, p.y]
    };
    let d = dimension(length(LinearDirection::Aligned), -20.0, TextPlace::Centred);
    let r = read(&[at(0.0, 0.0), at(0.0, 30.0)], "30.00");
    let lines = one_stroke(Seg2::Line { a: turned(0.0, 0.0), b: turned(10.0, 0.0) }, LineKind::Visible.width_mm(LineGroup::DEFAULT), None);
    let shape = ViewShape { boundary: None, lines: Some(&lines), neighbours: &[], centre_strokes: &[] };
    let fonts = PaperFonts::new("", "en", true);
    let on = paper_group(
        &d,
        &r,
        &view_at("1:1"),
        30.0,
        None,
        LineGroup::DEFAULT,
        [EndStyle::default(); 2],
        TextDirection::Aligned,
        &fonts,
        shape,
        TEXT_MM,
    )
    .unwrap();
    let starts = extension_starts(&on);
    for want in [turned(11.0, 0.0), turned(1.0, 30.0)] {
        assert!(starts.iter().any(|p| p.dist(want) < 1e-9), "{want:?} in {starts:?}");
    }
}

/// Linear extension lines anchored to a hole's centre start `SIZES.gap` past the end of the hole's
/// centre mark or centreline stroke instead of from the hole's centre, while non-centre corner
/// endpoints are unaffected.
#[test]
fn linear_extension_lines_start_past_hole_centre_mark_ends() {
    let pt = |edge: &str, centre: bool| {
        solidcraft_doc::drawing::dimension::ModelPoint::Body(solidcraft_doc::drawing::dimension::BodyPoint {
            body: "Plate".into(),
            origin_feature: 1,
            edges: vec![edge.into()],
            centre,
            extreme: None,
            end_of_first: None,
            path: Vec::new(),
        })
    };
    let linear_kind = DimensionKind::Linear {
        a: pt("F1:hole_a", true),
        b: pt("F1:hole_b", true),
        direction: LinearDirection::Horizontal,
        reading: Reading::Projected,
    };
    let r = read(&[[-20.0, 0.0], [20.0, 0.0]], "40.00");
    // Left hole R4 + 2 mm overshoot (±6 mm), right hole R6 + 2 mm overshoot (±8 mm).
    let strokes = [
        (Vec2::new(-26.0, 0.0), Vec2::new(-14.0, 0.0)),
        (Vec2::new(-20.0, -6.0), Vec2::new(-20.0, 6.0)),
        (Vec2::new(12.0, 0.0), Vec2::new(28.0, 0.0)),
        (Vec2::new(20.0, -8.0), Vec2::new(20.0, 8.0)),
    ];
    let shape = ViewShape { centre_strokes: &strokes, ..ViewShape::default() };
    let fonts = PaperFonts::new("", "en", true);
    let view = view_at("1:1");

    for (offset, sign) in [(25.0, 1.0), (-25.0, -1.0)] {
        let d = dimension(linear_kind.clone(), offset, TextPlace::Centred);
        let on = paper_group(&d, &r, &view, 0.0, None, LineGroup::DEFAULT, [EndStyle::default(); 2], TextDirection::Aligned, &fonts, shape, TEXT_MM)
            .unwrap();
        let exts: Vec<&Vec<Vec2>> = on.layout.lines.iter().filter(|(role, _)| *role == LineRole::Extension).map(|(_, l)| l).collect();
        assert_eq!(exts.len(), 2, "two extension lines at offset {offset}");
        assert!(close(exts[0][0].x, -20.0) && close(exts[0][0].y, sign * (6.0 + SIZES.gap)), "left hole ext {:?}", exts[0][0]);
        assert!(close(exts[1][0].x, 20.0) && close(exts[1][0].y, sign * (8.0 + SIZES.gap)), "right hole ext {:?}", exts[1][0]);
    }

    // A non-centre corner that happens to lie on a centreline is not shifted by centre_strokes.
    let corner_kind = DimensionKind::Linear {
        a: pt("F1:corner_a", false),
        b: pt("F1:hole_b", true),
        direction: LinearDirection::Horizontal,
        reading: Reading::Projected,
    };
    let d = dimension(corner_kind, 25.0, TextPlace::Centred);
    let on =
        paper_group(&d, &r, &view, 0.0, None, LineGroup::DEFAULT, [EndStyle::default(); 2], TextDirection::Aligned, &fonts, shape, TEXT_MM).unwrap();
    let exts: Vec<&Vec<Vec2>> = on.layout.lines.iter().filter(|(role, _)| *role == LineRole::Extension).map(|(_, l)| l).collect();
    assert!(close(exts[0][0].y, SIZES.gap), "non-centre corner stays at gap: {:?}", exts[0][0]);
    assert!(close(exts[1][0].y, 8.0 + SIZES.gap), "centre endpoint clears mark: {:?}", exts[1][0]);
}

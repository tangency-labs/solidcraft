use solidcraft_doc::drawing::dimension::ModelEdge;
use solidcraft_geom::paper::Scene;
use solidcraft_geom::paper::annotate::Terminator;
use solidcraft_geom::paper::text::TextRun;

use super::*;

const LINE_MM: f64 = 0.25;

fn balloon(at: [f64; 2]) -> Balloon {
    Balloon {
        id: 7,
        view: 8,
        edge: ModelEdge { body: "B".into(), origin_feature: 1, name: "e".into(), path: vec![1] },
        at,
        parts_list: None,
        along: None,
    }
}

/// `balloon` showing `item`, in the built-in font, in English.
fn drawn(balloon: &Balloon, item: Option<&str>, tip: Option<Vec2>) -> OnPaper {
    balloon_group(balloon, item, RADIUS_MM, tip, LINE_MM, &PaperFonts::new("", "en", true))
}

fn arrow_mm() -> f64 {
    let Terminator::Arrow { length_mm, .. } = ARROW else { panic!("a balloon's leader ends in an arrowhead") };
    length_mm
}

fn close(a: Vec2, b: Vec2) -> bool {
    a.dist(b) < 1e-9
}

/// The balloon's circles, its leader's points, its arrowhead's tip and its number's run.
fn parts(group: &Group) -> (Vec<&Item>, Vec<Vec2>, Option<Vec2>, Option<&TextRun>) {
    let (mut circles, mut line, mut tip, mut run) = (Vec::new(), Vec::new(), None, None);
    for item in &group.items {
        match item {
            Item::Stroke { closed: true, .. } => circles.push(item),
            Item::Stroke { path, .. } => line = path.iter().flat_map(|seg| [seg.start(), seg.end()]).collect(),
            Item::Fill { region } => tip = Some(region.outer.segs[0].start()),
            Item::Text(text) => run = Some(text),
            _ => {}
        }
    }
    (circles, line, tip, run)
}

fn circle_of(group: &Group) -> Vec<solidcraft_kernel::api::record::Seg2> {
    let (circles, ..) = parts(group);
    assert_eq!(circles.len(), 1, "one circle: {group:?}");
    let Item::Stroke { path, width_mm, .. } = circles[0] else { panic!("a circle") };
    assert_eq!(*width_mm, LINE_MM);
    path.clone()
}

fn valid(on: &OnPaper) {
    let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group.clone()]);
    scene.add_fonts(on.fonts.iter().cloned());
    scene.validate().unwrap();
}

/// A number in a circle of 5 at its place, level and in its middle, and a leader from the arrow's end
/// to the rim, along the line to the centre: by hand, (-40, 0) to (60, 40) leaves the rim 5 short.
#[test]
fn a_balloon_is_a_circle_round_its_number_with_a_leader_to_its_arrow() {
    let on = drawn(&balloon([60.0, 40.0]), Some("12"), Some(Vec2::new(-40.0, 0.0)));
    assert_eq!((on.group.object, on.group.kind, on.why.as_deref(), on.pending), (7, ObjectKind::Balloon, None, false));
    valid(&on);
    assert_eq!(circle_of(&on.group), Loop2::circle(Vec2::new(60.0, 40.0), RADIUS_MM).segs);
    let (_, line, tip, run) = parts(&on.group);
    assert!(close(tip.unwrap(), Vec2::new(-40.0, 0.0)), "{tip:?}");
    let way = Vec2::new(100.0, 40.0).normalized().unwrap();
    assert!(close(line[0], Vec2::new(-40.0, 0.0) + way * arrow_mm()), "stops at the arrowhead's base: {line:?}");
    assert!(close(*line.last().unwrap(), Vec2::new(60.0, 40.0) - way * RADIUS_MM), "{line:?}");
    let run = run.unwrap();
    assert_eq!((run.text.as_str(), run.angle), ("12", 0.0));
    assert!((run.origin.x + run.reach() * 0.5 - 60.0).abs() < 1e-9, "centred across: {:?}", run.origin);
}

/// A number too wide for the least circle gets a larger one, a gap clear of its corners.
#[test]
fn a_wide_number_gets_a_wider_circle() {
    let on = drawn(&balloon([0.0, 0.0]), Some("12.34.56"), None);
    let run = parts(&on.group).3.unwrap();
    let text = Text::set(Some("12.34.56"), TEXT_MM, &PaperFonts::new("", "en", true), &TextStyle::default());
    assert!((text.half.x * 2.0 - run.reach()).abs() < 1e-9);
    let radius = text.half.len() + GAP_MM;
    assert!(radius > RADIUS_MM, "{radius}");
    assert_eq!(circle_of(&on.group), Loop2::circle(Vec2::ZERO, radius).segs);
}

/// A balloon's size for its number is the circle the sheet draws round it, whatever the number: none,
/// narrow, wide, or one no font can set.
#[test]
fn a_balloons_size_is_the_circle_it_draws() {
    let lettering = PaperFonts::new("", "en", true);
    for item in [None, Some("1"), Some("12.34.56"), Some("999990"), Some("\u{378}")] {
        let circle = circle_of(&drawn(&balloon([30.0, 20.0]), item, None).group);
        assert_eq!(circle, Loop2::circle(Vec2::new(30.0, 20.0), one_size(item, &lettering)).segs, "{item:?}");
    }
    assert!(one_size(Some("12.34.56"), &lettering) > RADIUS_MM);
}

/// A list's one size is its widest number's, and a balloon on it is drawn at that size; a size less
/// than its own number needs never shrinks it (#13067).
#[test]
fn a_balloon_is_drawn_at_its_lists_size() {
    let lettering = PaperFonts::new("", "en", true);
    let wide = one_size(["1", "12.34.56", "2"], &lettering);
    assert_eq!(wide, one_size(Some("12.34.56"), &lettering));
    assert_eq!(one_size(None, &lettering), RADIUS_MM);
    let on = |item: &str, size: f64| circle_of(&balloon_group(&balloon([0.0, 0.0]), Some(item), size, None, LINE_MM, &lettering).group);
    assert_eq!(on("1", wide), Loop2::circle(Vec2::ZERO, wide).segs);
    assert_eq!(on("12.34.56", RADIUS_MM), Loop2::circle(Vec2::ZERO, wide).segs);
}

/// A lost balloon keeps its circle and number with no leader; one with no row keeps an empty circle
/// and its leader; an arrow inside or just outside the circle draws no leader and says so; and a
/// number the font can't set keeps the rest.
#[test]
fn what_it_cant_draw_leaves_the_rest_and_says_why() {
    let lost = drawn(&balloon([0.0, 0.0]), Some("3"), None);
    assert!(parts(&lost.group).1.is_empty() && parts(&lost.group).3.is_some() && lost.why.is_none());
    let empty = drawn(&balloon([100.0, 100.0]), None, Some(Vec2::new(130.0, 100.0)));
    assert!(parts(&empty.group).3.is_none() && parts(&empty.group).2.is_some() && empty.why.is_none());
    assert_eq!(circle_of(&empty.group), Loop2::circle(Vec2::new(100.0, 100.0), RADIUS_MM).segs);
    valid(&empty);
    let at_rim = RADIUS_MM + arrow_mm();
    for tip in [Vec2::ZERO, Vec2::new(0.1, 0.0), Vec2::new(2.0, 0.0), Vec2::new(RADIUS_MM, 0.0), Vec2::new(at_rim, 0.0)] {
        let near = drawn(&balloon([0.0, 0.0]), Some("3"), Some(tip));
        assert!(parts(&near.group).2.is_none(), "{tip:?}");
        assert_eq!(near.why.as_deref(), Some("its arrow ends too near its circle to draw"), "{tip:?}");
        assert_eq!(circle_of(&near.group).len(), Loop2::circle(Vec2::ZERO, RADIUS_MM).segs.len());
    }
    assert!(parts(&drawn(&balloon([0.0, 0.0]), Some("3"), Some(Vec2::new(at_rim + 0.01, 0.0))).group).2.is_some());
    // An unassigned code point: no font anywhere has a glyph for it.
    let unset = drawn(&balloon([0.0, 0.0]), Some("\u{378}"), Some(Vec2::new(30.0, 0.0)));
    assert!(unset.why.as_deref().is_some_and(|why| why.contains("no glyph")), "{:?}", unset.why);
    assert!(parts(&unset.group).3.is_none() && parts(&unset.group).2.is_some() && unset.fonts.is_empty());
}

/// Any place and any arrow, at the values that break a layout, gives a group, without a panic.
#[test]
fn hostile_places_and_arrows_never_panic() {
    let values = [0.0, -0.0, 1e-300, 1e-9, 1.0, -1.0, 5.0, 8.0, 1e5, -1e5, 1e12, f64::MAX, f64::MIN, f64::NAN, f64::INFINITY];
    for x in values {
        for y in values {
            for tip in [Vec2::ZERO, Vec2::new(x, y), Vec2::new(y, 1.0)] {
                let on = drawn(&balloon([x, y]), Some("1"), Some(tip));
                assert_eq!(on.group.kind, ObjectKind::Balloon);
                let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group]);
                scene.add_fonts(on.fonts);
                let _ = scene.validate();
            }
        }
    }
}

/// A view 100 x 60 mm centred on the origin.
fn plate_view() -> Aabb2 {
    Aabb2 { min: Vec2::new(-50.0, -30.0), max: Vec2::new(50.0, 30.0) }
}

/// The view 20 mm square centred on the origin.
fn square() -> Aabb2 {
    Aabb2 { min: Vec2::new(-10.0, -10.0), max: Vec2::new(10.0, 10.0) }
}

/// The first two leaders, from different tips, that meet.
fn crossing(tips: &[Vec2], at: &[Vec2]) -> Option<(usize, usize)> {
    let p = |v: Vec2| [v.x, v.y];
    (0..tips.len())
        .flat_map(|i| (i + 1..tips.len()).map(move |j| (i, j)))
        .find(|&(i, j)| tips[i] != tips[j] && segments_meet(p(tips[i]), p(at[i]), p(tips[j]), p(at[j])))
}

/// The closest two balloons' centres.
fn closest(at: &[Vec2]) -> f64 {
    (0..at.len()).flat_map(|i| (i + 1..at.len()).map(move |j| at[i].dist(at[j]))).fold(f64::INFINITY, f64::min)
}

/// How far `at` is from the box `around`: 0 inside it.
fn outside(at: Vec2, around: Aabb2) -> f64 {
    at.dist(Vec2::new(at.x.clamp(around.min.x, around.max.x), at.y.clamp(around.min.y, around.max.y)))
}

/// Four tips, each nearest one side of a view 100 x 60 mm, go to that side at their own place
/// along it, a gap (2 mm) and a radius (5 mm) outside the view: (10, 25) is 5 mm below the top, so
/// its balloon is at (10, 37); (-45, 0) is 5 mm from the left, at (-57, 0); (40, -28) is 2 mm above
/// the bottom, at (40, -37); (48, 10) is 2 mm from the right, at (57, 10).
#[test]
fn a_balloon_goes_to_the_side_its_tip_is_nearest() {
    let tips = [Vec2::new(10.0, 25.0), Vec2::new(-45.0, 0.0), Vec2::new(40.0, -28.0), Vec2::new(48.0, 10.0)];
    let at = frame(&tips, plate_view(), 5.0, 2.0).unwrap().places;
    let want = [Vec2::new(10.0, 37.0), Vec2::new(-57.0, 0.0), Vec2::new(40.0, -37.0), Vec2::new(57.0, 10.0)];
    for (got, want) in at.iter().zip(want) {
        assert!(got.dist(want) < 1e-9, "{at:?}");
    }
}

/// A column 20 mm tall holds one balloon 12 mm across with a 2 mm gap. Three tips near the left
/// side: the top one is as far from the middle as the bottom one, so it goes to the top row first,
/// at (-9, 17); then the bottom one to the bottom row, at (-9, -17); the middle one keeps the
/// column, at (-17, 0).
#[test]
fn a_full_column_passes_its_outer_balloons_to_the_rows() {
    let tips = [Vec2::new(-9.0, -8.0), Vec2::new(-9.0, 0.0), Vec2::new(-9.0, 8.0)];
    let at = frame(&tips, square(), 5.0, 2.0).unwrap().places;
    let want = [Vec2::new(-9.0, -17.0), Vec2::new(-17.0, 0.0), Vec2::new(-9.0, 17.0)];
    for (got, want) in at.iter().zip(want) {
        assert!(got.dist(want) < 1e-9, "{at:?}");
    }
}

/// No tips give no balloons; one tip gives one balloon, on its nearest side: (0, 3) is 7 mm below
/// the top of the 20 mm square, so its balloon is at (0, 17).
#[test]
fn none_and_one() {
    assert_eq!(frame(&[], square(), 5.0, 2.0).unwrap().places, Vec::new());
    let at = frame(&[Vec2::new(0.0, 3.0)], square(), 5.0, 2.0).unwrap().places;
    assert!(at[0].dist(Vec2::new(0.0, 17.0)) < 1e-9, "{at:?}");
}

/// Crowds on every side and in every corner, spaced for a wide number ("10.12.3", by the size
/// rule the sheet draws its circle with): no two balloons touch, a row's never reach a column's at
/// the corners, and every balloon is a gap clear of the view.
#[test]
fn neighbours_never_overlap_anywhere_at_the_corners_too() {
    let radius = one_size(Some("10.12.3"), &PaperFonts::new("", "en", true));
    assert!(radius > RADIUS_MM, "{radius}");
    let around = plate_view();
    let mut tips = Vec::new();
    for k in 0..40 {
        let t = k as f64 / 40.0;
        tips.push(Vec2::new(-49.0 + t, 29.0 - t));
        tips.push(Vec2::new(49.0 - t, -29.0 + t));
        tips.push(Vec2::new(-49.0, -30.0 + 60.0 * t));
        tips.push(Vec2::new(-50.0 + 100.0 * t, 29.5));
    }
    let at = frame(&tips, around, radius, 2.0).unwrap().places;
    assert!(closest(&at) >= 2.0 * radius + 2.0 - 1e-9, "{}", closest(&at));
    assert!(at.iter().all(|c| outside(*c, around) >= radius + 2.0 - 1e-9), "{at:?}");
    assert_eq!(crossing(&tips, &at), None);
}

/// When the passes of swaps run out, the leaders that still cross are counted and said, never
/// left silently. Tips (0, 0) and (10, 0) with balloons at (10, 10) and (0, 10): the leaders cross
/// at (5, 5). With no pass both still cross, and the warning says so; one pass swaps them, and
/// none cross. A frame that needs no more passes than it has warns of nothing.
#[test]
fn crossings_left_when_the_passes_run_out_are_counted_and_said() {
    let tips = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)];
    let mut at = [Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)];
    let crossing = uncross(&tips, &mut at, 0);
    assert_eq!(crossing, 2);
    let warning = Framed { places: at.to_vec(), crossing }.warning();
    assert_eq!(warning.as_deref(), Some("2 leaders still cross; move them by hand"));
    assert_eq!(uncross(&tips, &mut at, 1), 0);
    assert_eq!(at, [Vec2::new(0.0, 10.0), Vec2::new(10.0, 10.0)]);
    assert_eq!(frame(&tips, square(), 5.0, 2.0).unwrap().warning(), None);
}

/// What can't be placed is refused, never placed wrong.
#[test]
fn hostile_frames_are_refused() {
    let tip = [Vec2::new(0.0, 0.0)];
    assert!(frame(&[Vec2::new(f64::NAN, 0.0)], square(), 5.0, 2.0).is_err());
    assert!(frame(&[Vec2::new(1e300, 0.0)], square(), 5.0, 2.0).is_err());
    assert!(frame(&tip, Aabb2::EMPTY, 5.0, 2.0).is_err());
    assert!(frame(&tip, Aabb2 { min: Vec2::new(-1e9, 0.0), max: Vec2::new(1.0, 1.0) }, 5.0, 2.0).is_err());
    for (radius, gap) in [(0.0, 2.0), (-1.0, 2.0), (f64::NAN, 2.0), (1e9, 2.0), (5.0, -1.0), (5.0, f64::INFINITY)] {
        assert!(frame(&tip, square(), radius, gap).is_err(), "{radius} {gap}");
    }
    assert!(frame(&vec![Vec2::new(0.0, 0.0); MAX_FRAMED + 1], square(), 5.0, 2.0).is_err());
}

/// Frames of every shape, sized from a fixed seed: random tips, tips repeated, tips in a line, all
/// at one point, on the boundary, in tiny and large views; 1 to 60 balloons, and 0, 1, 2 and 1000.
/// Every balloon keeps a pitch from the others and a gap and a radius from the view, every centre
/// is finite, and no two leaders from different tips meet.
#[test]
fn frames_of_every_shape_keep_their_pitch_and_never_cross() {
    let mut seed = 0x0001_3067_u64;
    let mut next = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let random: Vec<usize> = (0..600).map(|_| 1 + (next() * 60.0) as usize).collect();
    let fixed = [0, 1, 2, 1000].into_iter().flat_map(|n| std::iter::repeat_n(n, 5));
    for (case, n) in random.into_iter().chain(fixed).enumerate() {
        let half = [1e-6, 0.5, 20.0, 400.0][case % 4];
        let around = Aabb2 { min: Vec2::new(-half, -half * 0.6), max: Vec2::new(half, half * 0.6) };
        let mut point = || Vec2::new((next() * 2.0 - 1.0) * half, (next() * 2.0 - 1.0) * half * 0.6);
        let tips: Vec<Vec2> = match case % 5 {
            0 => (0..n).map(|_| point()).collect(),
            1 => {
                let few: Vec<Vec2> = (0..3).map(|_| point()).collect();
                (0..n).map(|k| few[k % 3]).collect()
            }
            2 => (0..n).map(|k| Vec2::new(-half + 2.0 * half * k as f64 / n as f64, half * 0.1)).collect(),
            3 => vec![point(); n],
            _ => (0..n)
                .map(|k| if k % 2 == 0 { Vec2::new(half, (next() - 0.5) * half) } else { Vec2::new((next() - 0.5) * half, -half * 0.6) })
                .collect(),
        };
        let (radius, gap) = (1.0 + next() * 6.0, next() * 3.0);
        let framed = frame(&tips, around, radius, gap).unwrap();
        assert_eq!(framed.crossing, 0, "case {case}: {n} balloons ran out of passes");
        let at = framed.places;
        assert_eq!(at.len(), tips.len());
        assert!(at.iter().all(|c| c.is_finite()), "case {case}");
        assert!(closest(&at) >= (2.0 * radius + gap) * (1.0 - 1e-9), "case {case}: {} < {}", closest(&at), 2.0 * radius + gap);
        assert!(at.iter().all(|c| outside(*c, around) >= (radius + gap) * (1.0 - 1e-9)), "case {case}");
        assert_eq!(crossing(&tips, &at), None, "case {case}: {n} balloons");
    }
}

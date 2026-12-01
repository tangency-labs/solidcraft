use solidcore_record::Seg2;
use solidcraft_geom::paper::Scene;
use solidcraft_geom::paper::text::TextRun;
use solidcraft_geom::prelude::*;

use super::*;

const LINE_MM: f64 = 0.25;

fn tag(at: [f64; 2], size_mm: f64) -> Tag {
    Tag { id: 7, row: 8, sheet: 9, at, size_mm, text: None, lost: None }
}

/// `tag` showing `shows`, in the built-in font, in English.
fn drawn(tag: &Tag, shows: &str) -> OnPaper {
    tag_group(tag, shows, LINE_MM, &PaperFonts::new("", "en", true))
}

/// The outline's corners in order, and the text's runs.
fn parts(group: &Group) -> (Vec<Vec2>, Vec<&TextRun>) {
    let (mut corners, mut runs) = (Vec::new(), Vec::new());
    for item in &group.items {
        match item {
            Item::Stroke { path, closed: true, width_mm, .. } => {
                assert_eq!(*width_mm, LINE_MM);
                corners = path.iter().map(Seg2::start).collect();
            }
            Item::Text(run) => runs.push(run),
            other => panic!("a tag draws its outline and its text: {other:?}"),
        }
    }
    (corners, runs)
}

/// How far `p` is inside the triangle `corners` (counter-clockwise): its distance to the nearest edge.
fn inside(corners: &[Vec2], p: Vec2) -> f64 {
    let edge = |i: usize| (corners[i], corners[(i + 1) % 3]);
    (0..3).map(edge).map(|(a, b)| (b - a).perp().normalized().unwrap().dot(p - a)).fold(f64::INFINITY, f64::min)
}

/// How far the text's box is inside the outline: its nearest corner's distance to an edge.
fn clearance(on: &OnPaper) -> f64 {
    let (corners, _) = parts(&on.group);
    let [text] = on.layout.text_boxes[..] else { panic!("one text box: {:?}", on.layout) };
    text.iter().map(|p| inside(&corners, *p)).fold(f64::INFINITY, f64::min)
}

/// The text's cap height: its box's height, for one line.
fn cap(on: &OnPaper) -> f64 {
    let [text] = on.layout.text_boxes[..] else { panic!("one text box: {:?}", on.layout) };
    text[3].y - text[0].y
}

fn valid(on: &OnPaper) {
    let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group.clone()]);
    scene.add_fonts(on.fonts.iter().cloned());
    scene.validate().unwrap();
}

/// A 10 mm tag at (100, 50) by hand: its apex 10/√3 above its place and its base corners 5 to each
/// side, 10/(2√3) below, so its place is its centroid. Its letter sits a gap inside every edge, level,
/// across its middle, and its run is as wide as its box.
#[test]
fn a_tag_is_a_point_up_triangle_round_its_revision() {
    let on = drawn(&tag([100.0, 50.0], 10.0), "A");
    assert_eq!((on.group.object, on.group.kind, on.why.as_deref(), on.pending), (7, ObjectKind::RevisionTag, None, false));
    valid(&on);
    let (corners, runs) = parts(&on.group);
    let r3 = 3f64.sqrt();
    let by_hand = [Vec2::new(100.0, 50.0 + 10.0 / r3), Vec2::new(95.0, 50.0 - 5.0 / r3), Vec2::new(105.0, 50.0 - 5.0 / r3)];
    for (corner, expected) in corners.iter().zip(by_hand) {
        assert!(corner.dist(expected) < 1e-12, "{corners:?}");
    }
    assert_eq!(corners.len(), 3);
    let centroid = (corners[0] + corners[1] + corners[2]) * (1.0 / 3.0);
    assert!(centroid.dist(Vec2::new(100.0, 50.0)) < 1e-12);
    assert!(clearance(&on) >= GAP_MM - 1e-9, "{}", clearance(&on));
    let [run] = runs[..] else { panic!("one run: {runs:?}") };
    let [text] = on.layout.text_boxes[..] else { panic!() };
    assert_eq!(run.angle, 0.0);
    assert!(((text[0].x + text[1].x) * 0.5 - 100.0).abs() < 1e-9, "centred across: {text:?}");
    assert!((run.reach() - (text[1].x - text[0].x)).abs() < 1e-9 && (run.origin.x - text[0].x).abs() < 1e-9);
    assert!(cap(&on) > 0.0 && cap(&on) <= TEXT_MM);
}

/// The letters are as large as fit: a wider revision gets smaller ones, and either sits exactly a
/// gap from the edges it is nearest, which is no larger letters fit.
#[test]
fn a_wider_revision_gets_smaller_letters_as_large_as_fit() {
    let (a, ab) = (drawn(&tag([0.0, 0.0], 8.0), "A"), drawn(&tag([0.0, 0.0], 8.0), "AB"));
    assert!(cap(&ab) < cap(&a), "{} {}", cap(&ab), cap(&a));
    for on in [&a, &ab] {
        assert!(cap(on) < TEXT_MM);
        assert!((clearance(on) - GAP_MM).abs() < 1e-9, "{}", clearance(on));
        valid(on);
    }
}

/// A large tag keeps a dimension's cap height and centres its letters on its place.
#[test]
fn a_large_tag_keeps_the_usual_letters_on_its_centroid() {
    let on = drawn(&tag([200.0, 100.0], 40.0), "B");
    assert!((cap(&on) - TEXT_MM).abs() < 1e-9, "{}", cap(&on));
    let [text] = on.layout.text_boxes[..] else { panic!() };
    let middle = (text[0] + text[2]) * 0.5;
    assert!(middle.dist(Vec2::new(200.0, 100.0)) < 1e-9, "{middle:?}");
    assert!(clearance(&on) > GAP_MM);
}

/// A tag too small for its revision keeps its outline, leaves its text out, and says the side that
/// holds it; a tag of that side holds it. An empty revision draws the outline alone.
#[test]
fn a_tag_too_small_for_its_revision_says_the_side_that_holds_it() {
    let small = drawn(&tag([50.0, 50.0], 1.0), "C");
    assert_eq!(parts(&small.group).0.len(), 3);
    assert!(parts(&small.group).1.is_empty() && small.layout.text_boxes.is_empty() && small.fonts.is_empty());
    let why = small.why.as_deref().unwrap();
    let side: f64 = why.rsplit("at least ").next().and_then(|rest| rest.strip_suffix(" mm")).unwrap().parse().unwrap();
    assert!(why.starts_with("its side is too short for its text"), "{why}");
    let fits = drawn(&tag([50.0, 50.0], side), "C");
    assert!(fits.why.is_none() && !parts(&fits.group).1.is_empty(), "{side}: {:?}", fits.why);
    assert!(cap(&fits) >= solidcraft_doc::drawing::note::CAP_MM.start() - 1e-9);
    assert!(drawn(&tag([50.0, 50.0], side - 0.1), "C").why.is_some(), "{side} is the least that holds it");
    let empty = drawn(&tag([50.0, 50.0], 5.0), "");
    assert!(empty.why.is_none() && parts(&empty.group).1.is_empty() && parts(&empty.group).0.len() == 3);
    // An unassigned code point: no font anywhere has a glyph for it.
    let unset = drawn(&tag([50.0, 50.0], 10.0), "\u{378}");
    assert!(unset.why.as_deref().is_some_and(|why| why.contains("no glyph")), "{:?}", unset.why);
}

/// Every side the record allows gives three distinct corners and a valid group, and any place, at
/// the values that break a layout, gives a group without a panic.
#[test]
fn every_side_and_hostile_places_draw_without_a_panic() {
    for tenth in 10..=500 {
        let on = drawn(&tag([210.0, 148.5], f64::from(tenth) / 10.0), "A1");
        let (corners, _) = parts(&on.group);
        assert!(corners[0].dist(corners[1]) > 0.5 && corners[1].dist(corners[2]) > 0.5 && corners[2].dist(corners[0]) > 0.5);
        valid(&on);
    }
    let values = [0.0, -0.0, 1e-300, 1.0, -1.0, 1e5, 1e12, f64::MAX, f64::MIN, f64::NAN, f64::INFINITY];
    for x in values {
        for size in values {
            let on = drawn(&tag([x, x], size), "A");
            assert_eq!(on.group.kind, ObjectKind::RevisionTag);
            let mut scene = Scene::new(Vec2::new(420.0, 297.0), vec![on.group]);
            scene.add_fonts(on.fonts);
            let _ = scene.validate();
        }
    }
}

/// Each arc of `arcs`: where it starts, its middle and where it ends.
fn arc_points(arcs: &[Seg2]) -> Vec<(Vec2, Vec2, Vec2)> {
    let at = |center: Vec2, radius: f64, t: f64| center + Vec2::from_angle(t) * radius;
    let ends = |seg: &Seg2| match *seg {
        Seg2::Arc { center, radius, start, sweep } => {
            (at(center, radius, start), at(center, radius, start + sweep / 2.0), at(center, radius, start + sweep))
        }
        _ => panic!("a cloud draws arcs only: {seg:?}"),
    };
    arcs.iter().map(ends).collect()
}

const BOX: [[f64; 2]; 4] = [[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]];

fn cloud(points: &[[f64; 2]], arc_mm: f64) -> Cloud {
    Cloud { id: 9, row: 3, on: solidcraft_geom::revision::CloudOn::View(4), points: points.to_vec(), arc_mm, lost: None }
}

/// Worked by hand: a 40 x 20 mm box with 10 mm arcs cuts its long sides into 4 chords and its short
/// ones into 2, 12 arcs of radius 10 / √3 turning 120°. Each bulges out of the box by
/// 10 / √3 - 10 / (2√3) = 10 / (2√3) mm at its middle, and each starts where the one before ends.
#[test]
fn a_cloud_round_a_box_draws_120_degree_arcs_bulging_outward() {
    let arcs = cloud_arcs(&BOX, 10.0, true);
    assert_eq!(arcs.len(), 12);
    let bulge = 10.0 / (2.0 * 3f64.sqrt());
    for seg in &arcs {
        let Seg2::Arc { radius, sweep, .. } = *seg else { panic!("{seg:?}") };
        assert!((radius - 10.0 / 3f64.sqrt()).abs() < 1e-12 && (sweep - CLOUD_SWEEP).abs() < 1e-12, "{seg:?}");
    }
    let points = arc_points(&arcs);
    assert!(points[0].0.dist(Vec2::ZERO) < 1e-12, "it starts on the first corner");
    for (k, (_, _, end)) in points.iter().enumerate() {
        let next = points[(k + 1) % points.len()].0;
        assert!(end.dist(next) < 1e-9, "arc {k} ends where the next starts");
    }
    // The first chord runs (0, 0) to (10, 0): its arc's middle is below it. The long side's last
    // arc ends on the corner (40, 0). The short side's first chord, (40, 0) to (40, 5), bulges right.
    assert!(points[0].1.dist(Vec2::new(5.0, -bulge)) < 1e-9, "{:?}", points[0].1);
    assert!(points[3].2.dist(Vec2::new(40.0, 0.0)) < 1e-9);
    assert!(points[4].1.dist(Vec2::new(40.0 + bulge, 2.5)) < 1e-9, "{:?}", points[4].1);
    // A side under half an arc long is still one chord, and one 14 mm long with 10 mm arcs is one.
    assert_eq!(cloud_arcs(&[[0.0, 0.0], [14.0, 0.0], [14.0, 4.0]], 10.0, true).len(), 3);
}

/// Drawn clockwise, the same box gives the same arcs, still bulging out of it: they turn the other
/// way.
#[test]
fn a_clockwise_cloud_still_bulges_outward() {
    let clockwise: Vec<[f64; 2]> = BOX.iter().rev().copied().collect();
    assert!(!cloud(&clockwise, 10.0).anticlockwise() && cloud(&BOX, 10.0).anticlockwise());
    let arcs = cloud_arcs(&clockwise, 10.0, false);
    assert_eq!(arcs.len(), 12);
    let inside = |p: Vec2| p.x > 0.0 && p.x < 40.0 && p.y > 0.0 && p.y < 20.0;
    for (seg, (_, middle, _)) in arcs.iter().zip(arc_points(&arcs)) {
        let Seg2::Arc { sweep, .. } = *seg else { panic!("{seg:?}") };
        assert!((sweep + CLOUD_SWEEP).abs() < 1e-12, "{seg:?}");
        assert!(!inside(middle), "{middle:?}");
    }
    let sorted_middles = |arcs: &[Seg2]| {
        let mut middles: Vec<[f64; 2]> = arc_points(arcs).iter().map(|(_, m, _)| [m.x, m.y]).collect();
        middles.sort_by(|a, b| a.partial_cmp(b).unwrap());
        middles
    };
    for (a, b) in sorted_middles(&cloud_arcs(&BOX, 10.0, true)).iter().zip(&sorted_middles(&arcs)) {
        assert!((a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9, "{a:?} {b:?}");
    }
}

/// A cloud on paper is one closed stroke in its line: its points stand from the origin given, its
/// first arc starts on its first corner and its last ends there.
#[test]
fn a_cloud_on_paper_is_one_closed_stroke_from_its_origin() {
    let outline = cloud(&[[-20.0, -10.0], [20.0, -10.0], [20.0, 10.0], [-20.0, 10.0]], 10.0);
    let on_paper = cloud_group(&outline, Vec2::new(200.0, 150.0), LINE_MM);
    assert_eq!((on_paper.group.object, on_paper.group.kind), (9, ObjectKind::RevisionCloud));
    assert!(on_paper.fonts.is_empty() && on_paper.why.is_none() && !on_paper.pending);
    let [Item::Stroke { path, closed: true, width_mm, pattern: None }] = on_paper.group.items.as_slice() else { panic!("{:?}", on_paper.group) };
    assert_eq!(*width_mm, LINE_MM);
    let points = arc_points(path);
    assert_eq!(points.len(), 12);
    assert!(points[0].0.dist(Vec2::new(180.0, 140.0)) < 1e-9, "{:?}", points[0].0);
    assert!(points[11].2.dist(Vec2::new(180.0, 140.0)) < 1e-9, "{:?}", points[11].2);
}

/// Random outlines, star-shaped round a centre so they never cross, with sides from 0.1 mm to
/// 4000 mm, drawn either way round, in arcs of 1 to 50 mm: every arc is finite and starts where the
/// one before ends, the count is each side's chords summed, and each arc bulges away from the
/// centre.
#[test]
fn fuzzed_clouds_close_with_no_gap_and_bulge_outward() {
    // A small deterministic generator, as the geometry layer's tests use.
    let mut seed: u64 = 0xc10d;
    let mut unit = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    for round in 0..2000 {
        let n = 3 + (unit() * [5.0, 40.0, 197.0][round % 3]) as usize;
        let scale = [3.0, 20.0, 1000.0][round % 3];
        let mut angles: Vec<f64> = (0..n).map(|_| unit() * std::f64::consts::TAU).collect();
        angles.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let centre = Vec2::new(unit() * 200.0, unit() * 200.0);
        let mut points: Vec<[f64; 2]> = angles.iter().map(|t| centre + Vec2::from_angle(*t) * (scale * (0.2 + unit()))).map(|p| [p.x, p.y]).collect();
        if round % 2 == 1 {
            points.reverse();
        }
        // The centre is inside, and sees every side from inside, while no gap between corners is a
        // half turn or more.
        let gaps = angles.windows(2).map(|w| w[1] - w[0]).chain([angles[0] + std::f64::consts::TAU - angles[n - 1]]);
        let centre_inside = gaps.fold(0.0, f64::max) < std::f64::consts::PI;
        let arc_mm = 1.0 + unit() * 49.0;
        let arcs = cloud_arcs(&points, arc_mm, cloud(&points, arc_mm).anticlockwise());
        let sides = points.iter().zip(points.iter().cycle().skip(1));
        let count: usize = sides.map(|(a, b)| revision::chords(Vec2::from(*a).dist(Vec2::from(*b)), arc_mm)).sum();
        assert_eq!(arcs.len(), count, "round {round}");
        let ends = arc_points(&arcs);
        for (k, (start, middle, end)) in ends.iter().enumerate() {
            assert!(start.is_finite() && middle.is_finite() && end.is_finite(), "round {round} arc {k}");
            let next = ends[(k + 1) % ends.len()].0;
            assert!(end.dist(next) <= 1e-9 * (1.0 + end.dist(Vec2::ZERO)), "round {round} arc {k}: {end:?} {next:?}");
            // The middle of the arc is farther from the centre than the middle of its chord.
            let outward = middle.dist(centre) > start.lerp(*end, 0.5).dist(centre) - 1e-9;
            assert!(outward || !centre_inside, "round {round} arc {k} bulges in");
        }
    }
}

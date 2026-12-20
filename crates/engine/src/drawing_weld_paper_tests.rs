use solidcraft_doc::display_units::DecimalMarker;
use solidcraft_feature_weld::symbol_drawing::{IdentificationLine, Kind, Size, WeldSide};
use solidcraft_geom::paper::Dashes;

use super::*;

const LINE_MM: f64 = 0.25;

fn fillet(size: f64) -> WeldSide {
    WeldSide { kind: Kind::Fillet, size: Some(Size::Leg(size)), length_mm: None, intermittent: None, contour: None }
}

fn arrow_side(all_round: bool) -> Weld {
    Weld { arrow_side: Some(fillet(6.0)), other_side: None, all_round, field: false, tail: None }
}

const ISO_A: Convention = Convention::Iso2553_2019A { identification: IdentificationLine::Above };

/// `symbol` drawn in `convention` from `elbow`, in the built-in font, in English, its sizes to one
/// place with a point.
fn drawn(symbol: &Weld, convention: Convention, elbow: Vec2, arrow: Option<Vec2>) -> OnPaper {
    let sizes = |value| size_text(value, 1, &NumberFormat::default());
    weld_symbol_group(5, symbol, convention, elbow, arrow, LINE_MM, EndStyle::default(), &PaperFonts::new("", "en", true), sizes)
}

fn leader(paper: &OnPaper) -> Option<&Vec<Vec2>> {
    paper.layout.lines.iter().find(|(role, _)| *role == LineRole::Leader).map(|(_, line)| line)
}

fn line(a: Vec2, b: Vec2, pattern: Option<Dashes>) -> Item {
    Item::Stroke { path: vec![Seg2::Line { a, b }], closed: false, width_mm: LINE_MM, pattern }
}

fn view(items: Vec<Item>) -> Group {
    Group { object: 1, kind: ObjectKind::View, items }
}

#[test]
fn a_joint_is_seen_where_a_solid_line_passes_and_hidden_where_only_a_dashed_one_does() {
    let dashed = Some(Dashes { lengths_mm: vec![3.0, 1.5], phase_mm: 0.0 });
    let joint = [Vec2::new(5.0, 0.1), Vec2::new(15.0, 0.1)];
    let middle = joint_samples(joint, 0.5);
    let solid = view(vec![line(Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), None)]);
    let hidden = view(vec![line(Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), dashed.clone())]);
    let both = view(vec![line(Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), dashed), line(Vec2::new(10.0, -5.0), Vec2::new(10.0, 5.0), None)]);
    assert_eq!(seen_at(&solid, &middle), Some(true));
    assert_eq!(seen_at(&hidden, &middle), Some(false));
    assert_eq!(seen_at(&both, &middle), Some(false), "a solid line crossing the joint doesn't show it");
    let off = joint.map(|p| p + Vec2::new(0.0, 2.0));
    assert_eq!(seen_at(&solid, &joint_samples(off, 0.5)), None, "no line passes 2 mm off");
    // At the joint's end, where only a plate's edge crosses it.
    let edge = view(vec![line(Vec2::new(15.0, -5.0), Vec2::new(15.0, 5.0), None)]);
    assert_eq!(seen_at(&edge, &joint_samples(joint, 1.0)), None);
    // A small circle beside the joint passes the arrow and the point 1 mm along, but not between.
    let circle = Seg2::Arc { center: Vec2::new(10.5, 0.1), radius: 0.5, start: 0.0, sweep: std::f64::consts::TAU };
    let small = view(vec![Item::Stroke { path: vec![circle], closed: true, width_mm: LINE_MM, pattern: None }]);
    assert_eq!(seen_at(&small, &joint_samples(joint, 0.5)), None, "a circle crossing the joint doesn't run along it");
    // Seen end-on, any line through it shows it.
    let at = Vec2::new(10.0, 0.1);
    assert_eq!(joint_samples([at, at], 0.5), vec![at]);
    assert_eq!(seen_at(&both, &joint_samples([at, at], 0.5)), Some(true));
}

#[test]
fn a_joint_is_sampled_toward_its_middle() {
    let near = |got: Vec<Vec2>, want: [[f64; 2]; 3]| got.len() == 3 && got.iter().zip(want).all(|(p, [x, y])| p.dist(Vec2::new(x, y)) < 1e-9);
    let joint = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0)];
    assert!(near(joint_samples(joint, 0.2), [[2.0, 0.0], [2.5, 0.0], [3.0, 0.0]]));
    assert!(near(joint_samples(joint, 1.0), [[10.0, 0.0], [9.5, 0.0], [9.0, 0.0]]));
    // A joint shorter than two steps looks only to its middle.
    let short = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)];
    assert!(near(joint_samples(short, 0.0), [[0.0, 0.0], [0.25, 0.0], [0.5, 0.0]]));
}

#[test]
fn a_symbol_reads_from_its_elbow_with_a_leader_to_its_arrow() {
    let (elbow, arrow) = (Vec2::new(30.0, 20.0), Vec2::new(10.0, 5.0));
    let paper = drawn(&arrow_side(false), ISO_A, elbow, Some(arrow));
    assert_eq!(paper.why, None);
    assert_eq!(paper.group.kind, ObjectKind::WeldSymbol);
    assert_eq!(paper.group.object, 5);
    let line = leader(&paper).expect("a leader");
    assert!(line[0].dist(arrow) < 1e-9 && line[1].dist(elbow) < 1e-9, "{line:?}");
    assert_eq!(paper.layout.arrows.len(), 1);
    // The reference line starts at the elbow and runs along the sheet's x.
    let starts_at_elbow = paper.group.items.iter().any(|item| match item {
        Item::Stroke { path, .. } => {
            matches!(path.first(), Some(Seg2::Line { a, b }) if a.dist(elbow) < 1e-9 && (b.y - elbow.y).abs() < 1e-9 && b.x > elbow.x)
        }
        _ => false,
    });
    assert!(starts_at_elbow, "the reference line starts at the elbow");
    // Its size is written as the profile writes it, by the elbow.
    let text: Vec<&Item> = paper.group.items.iter().filter(|item| matches!(item, Item::Text(_))).collect();
    assert!(!text.is_empty(), "its size is written");
}

#[test]
fn an_all_round_weld_s_leader_stops_at_its_circle() {
    let (elbow, arrow) = (Vec2::new(30.0, 20.0), Vec2::new(30.0, 0.0));
    let iso = drawn(&arrow_side(true), ISO_A, elbow, Some(arrow));
    let aws = drawn(&arrow_side(true), Convention::AwsA2_4_2020, elbow, Some(arrow));
    let end = |paper: &OnPaper| leader(paper).expect("a leader")[1].dist(elbow);
    assert!((end(&iso) - 0.3 * TEXT_MM).abs() < 1e-9, "{}", end(&iso));
    assert!((end(&aws) - 0.45 * TEXT_MM * 10.0 / 7.0).abs() < 1e-9, "{}", end(&aws));
}

#[test]
fn a_symbol_with_no_arrow_has_no_leader() {
    let paper = drawn(&arrow_side(false), ISO_A, Vec2::new(30.0, 20.0), None);
    assert_eq!(leader(&paper), None);
    assert!(paper.layout.arrows.is_empty());
    assert!(!paper.group.items.is_empty(), "it keeps its symbol");
}

#[test]
fn an_arrow_at_the_elbow_is_too_near_to_draw() {
    let at = Vec2::new(30.0, 20.0);
    let paper = drawn(&arrow_side(false), ISO_A, at, Some(at));
    assert_eq!(leader(&paper), None);
    assert!(paper.why.is_some_and(|why| why.contains("too near")));
}

#[test]
fn sizes_are_written_as_the_profile_writes_numbers() {
    let comma = NumberFormat { marker: DecimalMarker::Comma, ..NumberFormat::default() };
    assert_eq!(size_text(6.0, 1, &NumberFormat::default()).unwrap(), ("6".to_string(), 6.0));
    assert_eq!(size_text(4.5, 1, &comma).unwrap(), ("4,5".to_string(), 4.5));
    assert_eq!(size_text(4.25, 1, &NumberFormat::default()).unwrap().1, 4.2, "rounded half to even");
}

#[test]
fn a_symbol_whose_arrow_is_right_of_its_elbow_runs_left() {
    let (elbow, arrow) = (Vec2::new(30.0, 20.0), Vec2::new(45.0, 5.0));
    let paper = drawn(&arrow_side(false), ISO_A, elbow, Some(arrow));
    assert_eq!(paper.why, None);
    let line = leader(&paper).expect("a leader");
    assert!(line[0].dist(arrow) < 1e-9 && line[1].dist(elbow) < 1e-9, "{line:?}");
    // The reference line ends at the elbow, away from the arrow.
    let ends_at_elbow = paper.group.items.iter().any(|item| match item {
        Item::Stroke { path, .. } => {
            matches!(path.first(), Some(Seg2::Line { a, b }) if b.dist(elbow) < 1e-9 && (a.y - elbow.y).abs() < 1e-9 && a.x < elbow.x)
        }
        _ => false,
    });
    assert!(ends_at_elbow, "the reference line runs left to the elbow");
}

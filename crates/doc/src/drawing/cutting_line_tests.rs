use super::*;
use cad_geom::det::DetMath;
use cad_values::Vec3;
use solidcraft_geom::drawing_view::NamedView;

/// A small deterministic generator for seeded test data.
struct Lcg(u64);
impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn line(kind: SectionKind, points: &[(f64, f64)], arrows: ArrowSide) -> Result<CuttingLine> {
    CuttingLine::new(kind, points.iter().map(|&(x, y)| Vec2::new(x, y)).collect(), arrows)
}

fn full(a: (f64, f64), b: (f64, f64), arrows: ArrowSide) -> CuttingLine {
    line(SectionKind::Full, &[a, b], arrows).unwrap()
}

fn axes(plane: Plane) -> (Vec3, Vec3) {
    (plane.x, plane.y)
}

/// A cutting line along one of a view's paper axes gives the view turned a quarter turn about
/// it, exactly: on a front view the top, bottom, left and right views, however the line was drawn.
#[test]
fn a_line_along_a_paper_axis_gives_the_parent_turned_about_it() {
    use ArrowSide::{Left, Right};
    let front = NamedView::Front.basis();
    let cases = [
        // Horizontal, arrows down (to the right of a line drawn left to right), then up.
        (((-10.0, 5.0), (50.0, 5.0)), Right, NamedView::Top),
        (((-10.0, 5.0), (50.0, 5.0)), Left, NamedView::Bottom),
        // The same line drawn right to left: the arrows' side swaps, the view doesn't.
        (((50.0, 5.0), (-10.0, 5.0)), Left, NamedView::Top),
        // Vertical, arrows right, then left.
        (((5.0, -10.0), (5.0, 50.0)), Right, NamedView::Left),
        (((5.0, -10.0), (5.0, 50.0)), Left, NamedView::Right),
    ];
    for ((a, b), arrows, view) in cases {
        let basis = full(a, b, arrows).basis(&front).unwrap();
        assert_eq!(axes(basis), axes(view.basis()), "{arrows:?} → {view:?}");
    }
    // A half section looks across its first segment, not its last (which here runs up).
    let half = line(SectionKind::Half, &[(-10.0, 5.0), (20.0, 5.0), (20.0, 20.0)], Right).unwrap();
    assert_eq!(axes(half.basis(&front).unwrap()), axes(NamedView::Top.basis()));
    // On a top view, a horizontal line with its arrows up gives the front view: as projected below it.
    let top = NamedView::Top.basis();
    assert_eq!(axes(full((0.0, 5.0), (40.0, 5.0), Left).basis(&top).unwrap()), axes(NamedView::Front.basis()));
    let projected = solidcraft_geom::drawing_view::projected_basis(
        &top,
        solidcraft_geom::drawing_view::ProjectedSide::Below,
        solidcraft_geom::cell::Projection::Third,
    )
    .unwrap();
    assert_eq!(axes(full((0.0, 5.0), (40.0, 5.0), Left).basis(&top).unwrap()), axes(projected));
}

/// A slanted line's view looks the arrows' way: its normal is against the arrows, the line lies in
/// its plane, its axes are orthonormal, and it goes through the parent's origin.
#[test]
fn a_slanted_line_looks_the_arrows_way() {
    let parent = Plane { origin: Vec3::new(3.0, -2.0, 7.0), ..NamedView::IsoFrontRight.basis() };
    let (a, b) = (Vec2::new(1.0, 2.0), Vec2::new(1.0 + 30f64.to_radians().det_cos() * 20.0, 2.0 + 30f64.to_radians().det_sin() * 20.0));
    for arrows in [ArrowSide::Left, ArrowSide::Right] {
        let cut = CuttingLine::new(SectionKind::Full, vec![a, b], arrows).unwrap();
        let basis = cut.basis(&parent).unwrap();
        validate_plane(&basis).unwrap();
        let world = |v: Vec2| parent.x * v.x + parent.y * v.y;
        let direction = world((b - a).normalized().unwrap());
        let to_arrows = world(match arrows {
            ArrowSide::Left => (b - a).perp(),
            ArrowSide::Right => -(b - a).perp(),
        })
        .normalized()
        .unwrap();
        assert!((basis.x.cross(basis.y) + to_arrows).len() < 1e-12, "{arrows:?}: the viewer is behind the arrows");
        assert!(basis.x.cross(basis.y).dot(direction).abs() < 1e-12, "the line lies in the view's plane");
        assert_eq!(basis.origin, parent.origin);
    }
}

/// Each segment's plane holds the segment and the parent's normal, its normal toward the arrows.
#[test]
fn each_segment_cuts_along_a_plane_through_it_and_the_parents_normal() {
    let parent = NamedView::Front.basis();
    let normal = parent.x.cross(parent.y);
    for arrows in [ArrowSide::Left, ArrowSide::Right] {
        let cut = line(SectionKind::Offset, &[(0.0, 10.0), (15.0, 10.0), (15.0, 25.0), (40.0, 25.0)], arrows).unwrap();
        let planes = cut.planes(&parent).unwrap();
        assert_eq!(planes.len(), 3);
        for (plane, w) in planes.iter().zip(cut.points().windows(2)) {
            let world = |p: Vec2| parent.origin + parent.x * p.x + parent.y * p.y;
            let n = plane.x.cross(plane.y);
            for p in [world(w[0]), world(w[1]), world(w[0]) + normal * 9.0] {
                assert!((p - plane.origin).dot(n).abs() < 1e-12, "the plane holds the segment and the normal");
            }
            let side = match arrows {
                ArrowSide::Left => (w[1] - w[0]).perp(),
                ArrowSide::Right => -(w[1] - w[0]).perp(),
            };
            assert!(n.dot(parent.x * side.x + parent.y * side.y) > 0.0, "{arrows:?}: the normal points to the arrows");
        }
    }
}

/// How much of a 40 × 40 box, sampled on a 1 mm grid of cell centres, a region holds.
fn kept_of_box(region: &Region2) -> usize {
    (0..40).flat_map(|i| (0..40).map(move |j| Vec2::new(f64::from(i) + 0.5, f64::from(j) + 0.5))).filter(|p| region.outer.contains(*p)).count()
}

const BOX: Aabb2 = Aabb2 { min: Vec2::ZERO, max: Vec2::new(40.0, 40.0) };

/// The kept region holds the arrows' side of the box: half for a full cut, three quarters for a
/// half section, the stepped side for an offset one, the V's side for an aligned one. Each is one
/// anticlockwise loop with no holes, whichever side the arrows are.
#[test]
fn the_kept_region_holds_the_arrows_side() {
    use ArrowSide::{Left, Right};
    use SectionKind::{Aligned, Full, Half, Offset};
    let cases: [(SectionKind, &[(f64, f64)], ArrowSide, usize); 9] = [
        (Full, &[(-5.0, 20.0), (45.0, 20.0)], Right, 800),
        (Full, &[(-5.0, 20.0), (45.0, 20.0)], Left, 800),
        // Inside the box: carried on past it.
        (Full, &[(10.0, 10.0), (12.0, 10.0)], Right, 400),
        // Through the box's corner, slanted (no cell's centre on it): the triangle below, 40 × 20 / 2.
        (Full, &[(0.0, 0.0), (40.0, 20.0)], Right, 400),
        // From the left to the middle, then down with its arrows on its left, or up with them on its right: all but
        // the quarter inside its corner.
        (Half, &[(-5.0, 20.0), (20.0, 20.0), (20.0, -5.0)], Left, 1200),
        (Half, &[(-5.0, 20.0), (20.0, 20.0), (20.0, 45.0)], Right, 1200),
        // Steps up at x = 15: below y = 10 left of it, below y = 30 right of it.
        (Offset, &[(-5.0, 10.0), (15.0, 10.0), (15.0, 30.0), (45.0, 30.0)], Right, 150 + 750),
        // A right-angled V about (20, 20): the quarter above right of it on its left.
        (Aligned, &[(20.0, 45.0), (20.0, 20.0), (45.0, 20.0)], Left, 400),
        // A line that misses the box: all of it or none.
        (Full, &[(-5.0, 60.0), (45.0, 60.0)], Right, 1600),
    ];
    for (kind, points, arrows, cells) in cases {
        let region = line(kind, points, arrows).unwrap().kept(BOX).unwrap();
        assert!(region.holes.is_empty() && region.outer.is_ccw(), "{kind:?} {arrows:?}");
        assert_eq!(kept_of_box(&region), cells, "{kind:?} {points:?} {arrows:?}");
    }
    assert_eq!(kept_of_box(&full((-5.0, 60.0), (45.0, 60.0), Left).kept(BOX).unwrap()), 0);
}

/// An aligned section's second arm turns onto the first carried on past the centre.
#[test]
fn an_aligned_sections_second_arm_turns_onto_the_first() {
    let quarter = line(SectionKind::Aligned, &[(-10.0, 0.0), (0.0, 0.0), (0.0, 10.0)], ArrowSide::Left).unwrap();
    assert!((quarter.turn().unwrap() + std::f64::consts::FRAC_PI_2).abs() < 1e-15);
    let (s, c) = 120f64.to_radians().det_sin_cos();
    let wide = line(SectionKind::Aligned, &[(-10.0, 0.0), (0.0, 0.0), (10.0 * c, 10.0 * s)], ArrowSide::Left).unwrap();
    let turn = wide.turn().unwrap();
    assert!((turn + 120f64.to_radians()).abs() < 1e-12, "{turn}");
    // Turned, the arm lies along the first arm's way.
    let arm = Vec2::new(10.0 * c, 10.0 * s);
    let laid = Vec2::new(arm.x * turn.det_cos() - arm.y * turn.det_sin(), arm.x * turn.det_sin() + arm.y * turn.det_cos());
    assert!((laid - Vec2::new(10.0, 0.0)).len() < 1e-12);
    assert_eq!(full((0.0, 0.0), (1.0, 0.0), ArrowSide::Left).turn(), None);
}

/// A flip turns a line's arrows to its other side (#32740). A full or offset line keeps its points;
/// a half line mirrors its last leg through its turn, so that it still turns away from its arrows.
/// Flipped twice, a line is as it was, and its section looks the other way.
#[test]
fn a_flip_turns_the_arrows_and_mirrors_a_half_lines_last_leg() {
    use ArrowSide::{Left, Right};
    let across = full((-10.0, 5.0), (50.0, 5.0), Right);
    let flipped = across.flipped().unwrap();
    assert_eq!((flipped.points(), flipped.arrows()), (across.points(), Left));
    assert_eq!(flipped.first_way().1, -across.first_way().1, "it looks the other way");
    let half = line(SectionKind::Half, &[(-10.0, 10.0), (50.0, 10.0), (50.0, -10.0)], Left).unwrap();
    let mirrored = half.flipped().unwrap();
    assert_eq!(mirrored, line(SectionKind::Half, &[(-10.0, 10.0), (50.0, 10.0), (50.0, 30.0)], Right).unwrap());
    let offset = line(SectionKind::Offset, &[(30.0, -10.0), (30.0, 10.0), (70.0, 10.0), (70.0, 30.0)], Right).unwrap();
    assert_eq!((offset.flipped().unwrap().points(), offset.flipped().unwrap().arrows()), (offset.points(), Left));
    for cut in [across, half, offset] {
        assert_eq!(cut.flipped().and_then(|once| once.flipped()), Ok(cut.clone()), "twice: {cut:?}");
    }
}

/// A full line switched to half turns at its middle, its second half turned a quarter turn away from
/// its arrows; switched back, its first leg goes on through the turn as far again (#32740, Q6). Its
/// first segment keeps its way, so its section looks the same way, and there and back gives the line
/// it started from. A line that would be too short is refused in the rule's words; an offset or
/// aligned line has no such switch.
#[test]
fn a_switch_between_full_and_half_turns_at_the_middle_and_back() {
    use ArrowSide::{Left, Right};
    use SectionKind::{Full, Half, Offset};
    // Arrows to the right of a line drawn left to right point down: the turn goes up, and the other way.
    for (arrows, end) in [(Right, (20.0, 20.0)), (Left, (20.0, -20.0))] {
        let cut = full((0.0, 0.0), (40.0, 0.0), arrows);
        let half = cut.switched(Half).unwrap();
        assert_eq!(half, line(Half, &[(0.0, 0.0), (20.0, 0.0), end], arrows).unwrap());
        assert_eq!(half.first_way(), cut.first_way(), "the section looks the same way");
        assert_eq!(half.switched(Full), Ok(cut.clone()), "there and back");
        assert_eq!(cut.switched(Full), Ok(cut.clone()), "the kind it is already");
    }
    let short = full((0.0, 0.0), (1.5e-6, 0.0), Right);
    assert_eq!(short.switched(Half).unwrap_err().to_string(), "a cutting line's points are at least 0.000001 mm apart");
    let offset = line(Offset, &[(30.0, -10.0), (30.0, 10.0), (70.0, 10.0), (70.0, 30.0)], Right).unwrap();
    assert_eq!(offset.switched(Full).unwrap_err().to_string(), "only a full or a half section's cutting line switches between the two");
}

/// Every rule refuses with its own message, at and past its bounds; at a tolerance's exact value
/// the line is kept ([`PARALLEL`] is 1e-9; the second vector of each is of length 1 exactly).
#[test]
fn hostile_lines_are_refused() {
    use ArrowSide::Left;
    use SectionKind::{Aligned, Full, Half, Offset};
    let refused = |kind, points: &[(f64, f64)]| line(kind, points, Left).unwrap_err().to_string();
    assert_eq!(refused(Full, &[]), "a cutting line has 2 to 32 points");
    assert_eq!(refused(Full, &[(0.0, 0.0)]), "a cutting line has 2 to 32 points");
    let many: Vec<(f64, f64)> = (0..33).map(|i| (f64::from(i), f64::from(i % 2))).collect();
    assert_eq!(refused(Offset, &many), "a cutting line has 2 to 32 points");
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300, 1.0000001e12] {
        assert_eq!(refused(Full, &[(0.0, 0.0), (bad, 1.0)]), "a cutting line's points are finite and within 1e12 mm");
    }
    assert!(line(Full, &[(0.0, 0.0), (1e12, -1e12)], Left).is_ok());
    assert_eq!(refused(Full, &[(1.0, 1.0), (1.0, 1.0)]), "a cutting line's points are at least 0.000001 mm apart");
    assert_eq!(refused(Full, &[(0.0, 0.0), (9e-7, 0.0)]), "a cutting line's points are at least 0.000001 mm apart");
    assert!(line(Full, &[(0.0, 0.0), (1e-6, 0.0)], Left).is_ok());
    assert_eq!(refused(Full, &[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)]), "a full section's cutting line has 2 points");
    assert_eq!(refused(Half, &[(0.0, 0.0), (1.0, 0.0)]), "a half section's cutting line has 3 points");
    // A square turn: cosine 1e-9 is kept, a little more refused; a turn of 89°, a turn back, refused.
    assert!(line(Half, &[(-1.0, 0.0), (0.0, 0.0), (1e-9, -1.0)], Left).is_ok());
    let square = "a half section's cutting line turns a square corner";
    assert_eq!(refused(Half, &[(-1.0, 0.0), (0.0, 0.0), (1.1e-9, -1.0)]), square);
    let (s, c) = 89f64.to_radians().det_sin_cos();
    assert_eq!(refused(Half, &[(0.0, 0.0), (1.0, 0.0), (1.0 + c, -s)]), square);
    assert_eq!(refused(Half, &[(0.0, 0.0), (1.0, 0.0), (0.5, 0.0)]), square);
    // It turns away from its arrows, so the quarter it takes is inside its corner: a right turn for arrows on its
    // left, a left turn for arrows on its right. Toward them, it would keep only that quarter.
    let away = "a half section's cutting line must turn away from its arrows";
    assert_eq!(refused(Half, &[(-5.0, 20.0), (20.0, 20.0), (20.0, 45.0)]), away);
    assert_eq!(line(Half, &[(-5.0, 20.0), (20.0, 20.0), (20.0, -5.0)], ArrowSide::Right).unwrap_err().to_string(), away);
    assert_eq!(refused(Offset, &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]), "an offset section's cutting line has an even number of points, 4 or more");
    assert_eq!(refused(Offset, &[(0.0, 0.0), (1.0, 0.0)]), "an offset section's cutting line has an even number of points, 4 or more");
    assert_eq!(refused(Offset, &[(0.0, 0.0), (1.0, 0.0), (1.1, 1.0), (2.0, 1.0)]), "an offset section's cutting line turns only square corners");
    // A leg back the other way, or one off parallel by more than the tolerance (its step square).
    let along = "every leg of an offset section must run the same way as its first one";
    assert_eq!(refused(Offset, &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]), along);
    assert!(line(Offset, &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (2.0, 1.0)], Left).is_ok());
    let aligned = "an aligned section's arms meet at an angle, not straight on or folded back";
    assert_eq!(refused(Aligned, &[(0.0, 0.0), (1.0, 0.0), (2.0, 0.0)]), aligned);
    assert_eq!(refused(Aligned, &[(0.0, 0.0), (1.0, 0.0), (0.0, 0.0)]), aligned);
    assert_eq!(refused(Aligned, &[(0.0, 0.0), (1.0, 0.0), (1.0, 0.0)]), "a cutting line's points are at least 0.000001 mm apart");
    assert_eq!(refused(Aligned, &[(0.0, 0.0), (1.0, 0.0), (0.5, 0.0)]), aligned);
    // Sine 1e-9 exactly is kept, a little less refused.
    assert!(line(Aligned, &[(0.0, 0.0), (1.0, 0.0), (2.0, 1e-9)], Left).is_ok());
    assert_eq!(refused(Aligned, &[(0.0, 0.0), (1.0, 0.0), (2.0, 0.9e-9)]), aligned);
    assert_eq!(refused(Aligned, &[(0.0, 0.0), (1.0, 0.0)]), "an aligned section's cutting line has 3 points, the centre in the middle");
    // A parent that isn't a basis, a box that is inside out or not finite.
    let cut = full((0.0, 0.0), (1.0, 0.0), Left);
    let skewed = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::X };
    assert!(cut.basis(&skewed).is_err() && cut.planes(&skewed).is_err());
    for around in [Aabb2::EMPTY, Aabb2 { min: Vec2::ZERO, max: Vec2::new(f64::NAN, 1.0) }, Aabb2 { min: Vec2::ZERO, max: Vec2::new(1e13, 1.0) }] {
        assert!(cut.kept(around).is_err());
    }
}

/// Seeded lines of every kind, in boxes of every size: nothing panics; every kept region is one
/// anticlockwise loop, with points just off each segment inside on the arrows' side and outside on
/// the other.
#[test]
fn seeded_lines_keep_their_arrows_side() {
    let mut rng = Lcg(0x5ec7);
    let mut made = [0usize; 4];
    for _ in 0..4000 {
        let scale = 10f64.det_powf(rng.unit() * 8.0 - 3.0);
        let mut at = Vec2::new(rng.unit() - 0.5, rng.unit() - 0.5) * scale;
        let first = Vec2::from_angle(rng.unit() * std::f64::consts::TAU);
        let arrows = if rng.unit() < 0.5 { ArrowSide::Left } else { ArrowSide::Right };
        let kinds = [SectionKind::Full, SectionKind::Half, SectionKind::Offset, SectionKind::Aligned];
        let pick = (rng.unit() * 4.0) as usize % 4;
        let kind = kinds[pick];
        let length = |rng: &mut Lcg| scale * (0.05 + rng.unit());
        let mut points = vec![at];
        let mut step = |way: Vec2, rng: &mut Lcg| {
            at += way * length(rng);
            points.push(at);
        };
        match kind {
            SectionKind::Full => step(first, &mut rng),
            SectionKind::Half => {
                step(first, &mut rng);
                // Away from its arrows: left (`perp`) for arrows on its right.
                step(if arrows == ArrowSide::Right { first.perp() } else { -first.perp() }, &mut rng);
            }
            SectionKind::Offset => {
                for _ in 0..1 + (rng.unit() * 4.0) as usize {
                    step(first, &mut rng);
                    let side = if rng.unit() < 0.5 { first.perp() } else { -first.perp() };
                    step(side, &mut rng);
                }
                step(first, &mut rng);
            }
            SectionKind::Aligned => {
                step(first, &mut rng);
                step(Vec2::from_angle(first.angle() + 0.2 + rng.unit() * 2.7), &mut rng);
            }
        }
        let Ok(cut) = CuttingLine::new(kind, points.clone(), arrows) else {
            continue;
        };
        made[pick] += 1;
        let around = Aabb2 { min: Vec2::new(-scale, -scale) * rng.unit(), max: Vec2::new(scale, scale) * rng.unit() + Vec2::new(1e-3, 1e-3) * scale };
        let region = cut.kept(around).unwrap();
        assert!(region.holes.is_empty() && region.outer.is_ccw(), "{kind:?} {points:?}");
        for w in points.windows(2) {
            let (mid, away) = ((w[0] + w[1]) * 0.5, (w[1] - w[0]).perp().normalized().unwrap() * scale * 1e-4);
            let left = region.outer.contains(mid + away);
            let right = region.outer.contains(mid - away);
            assert_eq!((left, right), (arrows == ArrowSide::Left, arrows == ArrowSide::Right), "{kind:?} {points:?} {arrows:?}");
        }
    }
    assert!(made.iter().all(|n| *n > 500), "{made:?}");
}

/// A line reads back as it was written, and a saved line that breaks a rule is refused on reading.
#[test]
fn a_line_round_trips_and_a_bad_one_is_refused_on_reading() {
    let cut = line(SectionKind::Half, &[(-5.0, 20.0), (20.0, 20.0), (20.0, 45.0)], ArrowSide::Right).unwrap();
    let text = serde_json::to_string(&cut).unwrap();
    assert!(text.starts_with(r#"{"kind":"half","points":"#) && text.ends_with(r#","arrows":"right"}"#), "{text}");
    assert_eq!(serde_json::from_str::<CuttingLine>(&text).unwrap(), cut);
    let bent = Stored { kind: SectionKind::Half, points: vec![Vec2::ZERO, Vec2::X, Vec2::new(2.0, 0.5)], arrows: ArrowSide::Right };
    let bent = serde_json::to_string(&bent).unwrap();
    assert!(serde_json::from_str::<CuttingLine>(&bent).unwrap_err().to_string().contains("turns a square corner"));
    let mut extra = serde_json::to_value(&cut).unwrap();
    extra["label"] = serde_json::json!("A");
    assert!(serde_json::from_value::<CuttingLine>(extra).is_err());
}

/// A section view sits where the projected view looking its way would sit: on the side of its
/// parent the drawing's projection gives (third angle: away from the arrows; first angle: towards
/// them), whose projected basis is the section's own. That holds for a line along either paper axis,
/// with its arrows either way and drawn either way. A slanted line goes by the paper axis nearest
/// its arrows.
#[test]
fn a_section_sits_where_a_projected_view_looking_its_way_sits() {
    use ArrowSide::{Left, Right};
    use ProjectedSide::{Above, Below};
    use solidcraft_geom::cell::Projection;
    use solidcraft_geom::drawing_view::{ProjectedSide, projected_basis};
    let front = NamedView::Front.basis();
    let cases = [
        // Horizontal, arrows down, then up; then drawn right to left, arrows down.
        (((-10.0, 5.0), (50.0, 5.0)), Right, Above, Below),
        (((-10.0, 5.0), (50.0, 5.0)), Left, Below, Above),
        (((50.0, 5.0), (-10.0, 5.0)), Left, Above, Below),
        // Upright, arrows right, then left.
        (((5.0, -10.0), (5.0, 50.0)), Right, ProjectedSide::Left, ProjectedSide::Right),
        (((5.0, -10.0), (5.0, 50.0)), Left, ProjectedSide::Right, ProjectedSide::Left),
    ];
    for ((a, b), arrows, third, first) in cases {
        let line = full(a, b, arrows);
        for (projection, side) in [(Projection::Third, third), (Projection::First, first)] {
            assert_eq!(line.side(projection), side, "{a:?}-{b:?} {arrows:?} {projection:?}");
            let projected = projected_basis(&front, side, projection).unwrap();
            assert_eq!(axes(projected), axes(line.basis(&front).unwrap()), "{a:?}-{b:?} {arrows:?} {projection:?}");
        }
    }
    // Slanted, its arrows nearer down than right.
    let slanted = full((0.0, 0.0), (10.0, 3.0), Right);
    assert_eq!((slanted.side(Projection::Third), slanted.side(Projection::First)), (Above, Below));
}

/// A step no longer than the tolerance is closed: the leg after it moves onto the line of the
/// leg before, which then run on as one, and a line closed to its two ends is a full section's.
/// A longer step, and every other point, stays where it is.
#[test]
fn a_step_no_longer_than_the_tolerance_is_closed() {
    use ArrowSide::Right;
    let stepped = |jog: f64| line(SectionKind::Offset, &[(0.0, 0.0), (5.0, 0.0), (5.0, jog), (9.0, jog)], Right).unwrap();
    let closed = stepped(1e-6).closed_within(2e-6).unwrap();
    assert_eq!(closed, full((0.0, 0.0), (9.0, 0.0), Right));
    assert_eq!(stepped(3e-6).closed_within(2e-6).unwrap(), stepped(3e-6));
    // Two steps: the first (1e-6) closes, moving the middle leg down 1e-6 onto y = 0; the second,
    // from there up to y = 4, takes the difference and stays.
    let two = line(SectionKind::Offset, &[(0.0, 0.0), (5.0, 0.0), (5.0, 1e-6), (7.0, 1e-6), (7.0, 4.0), (9.0, 4.0)], Right).unwrap();
    let want = line(SectionKind::Offset, &[(0.0, 0.0), (7.0, 0.0), (7.0, 4.0), (9.0, 4.0)], Right).unwrap();
    assert_eq!(two.closed_within(2e-6).unwrap(), want);
}

/// The upper leg's `y` for a step declared as `jog` above the leg at `y`, placed so that the step
/// the coordinates hold is on the declared side of `tol`: no longer than `tol` when `jog <= tol`,
/// longer when it is more. `y + jog` rounds (by half an ulp of `y`, 5e-13 mm at 2000 mm), so a
/// step declared as exactly `tol` is generally not exactly representable; it is placed one ulp
/// at a time down onto the closed side (never below [`MIN_LENGTH`]), which keeps the declared
/// class and is the nearest placeable step to `tol` from within it.
fn place_step(y: f64, jog: f64, tol: f64) -> f64 {
    let step = |y2: f64| y2 - y;
    let mut y2 = y + jog;
    let (down, up) = (|v: f64| f64::from_bits(v.to_bits() - 1), |v: f64| f64::from_bits(v.to_bits() + 1));
    if jog <= tol {
        while step(y2) > tol {
            y2 = down(y2);
        }
        while step(y2) < MIN_LENGTH {
            y2 = up(y2);
        }
    } else {
        while step(y2) <= tol {
            y2 = up(y2);
        }
    }
    y2
}

/// A step of an offset cutting line is closed by the body's tolerance, one rule at every part
/// size: the record tolerance `tol` is an absolute length (2e-5 mm for a box), the same for a
/// 1 micron part and a 10 m one, and two vertices closer than it are one vertex to the body.
///
/// Take a box `w x d x h` (x, y, z) and a Top view, with legs along `y = a` for `x < w / 2` and
/// `y = a + jog` after it, arrows to the right (towards -y), so a leg keeps `y` from 0 to the
/// leg, up to the box's depth `d`. The kept volume is `h * (w/2 * min(a, d) + w/2 * min(a +
/// jog, d))`:
/// - `jog <= tol`: the step is closed, the second leg moved onto the first, so `h * w * a`;
/// - `jog > tol`: the step is kept, and the cut is exact: `h * w/2 * (min(a, d) + min(a + jog, d))`.
///   No valid line here is refused: a leg is inside the box (`a` is a fifth of `d`), and the one
///   refusal the kernel forces needs a part 1e4 mm or more across with a leg on a body face
///   (`a_step_the_kernel_cannot_cut_on_a_large_part_is_refused_in_words`).
///
/// The steps include `tol` itself and `tol` less and more one part in a thousand (2e-8 mm, far
/// more than the rounding of a coordinate, 5e-13 mm at 2000 mm). Each case is judged by the
/// step DECLARED, never by a difference of the coordinates placed: [`place_step`] puts the
/// upper leg so the placed step is on the declared side of `tol`, so a step declared as `tol`
/// is placed no longer than `tol` and must be closed.
///
/// The sizes run 1e-3 to 1e4 mm (the tolerance is 0.02 of the smallest and 2e-9 of the
/// largest), the steps from [`MIN_LENGTH`] to ten tolerances; a thin wall (`d` 50 tolerances, 1 mm
/// across) and a thinner one (`d` 10 tolerances, 0.1 mm across) are cut the same way, `a` a fifth of `d`.
#[test]
fn an_offset_section_closes_a_step_within_the_tolerance_at_every_part_size() {
    let parent = NamedView::Top.basis();
    let mut failures = Vec::new();
    let mut boxes: Vec<(f64, f64, f64)> = [1e-3, 1e-2, 0.1, 1.0, 10.0, 100.0, 1e3, 1e4].iter().map(|&k| (k, 0.5 * k, 0.2 * k)).collect();
    let tol = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap().try_record().unwrap().tolerance;
    boxes.extend([(1.0, 50.0 * tol, 1.0), (0.1, 10.0 * tol, 0.1)]);
    for (w, d, h) in boxes {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(w, d, h)).unwrap_or_else(|e| panic!("box {w} x {d} x {h}: {e}"));
        assert_eq!(body.try_record().unwrap().tolerance, tol, "the record tolerance is one absolute length");
        let block = crate::ModelBody::new("Block".into(), body, 1);
        let a = 0.2 * d;
        for jog in [MIN_LENGTH, 3e-6, 0.5 * tol, tol * (1.0 - 1e-3), tol, tol * (1.0 + 1e-3), 3e-5, 1e-4, 2e-4, 1e-3] {
            let upper = place_step(a, jog, tol);
            // Every declared step is placeable (a is at most 1e3 mm, an ulp of 1.2e-13 mm).
            if upper - a < MIN_LENGTH || (jog <= tol) != (upper - a <= tol) {
                failures.push(format!("box {w} x {d} x {h}, jog {jog:e}: the step cannot be placed ({a} to {upper})"));
                continue;
            }
            let stepped = line(SectionKind::Offset, &[(-0.1 * w, a), (0.5 * w, a), (0.5 * w, upper), (1.1 * w, upper)], ArrowSide::Right).unwrap();
            let cut = block.offset_section(&stepped, &parent);
            let kept = |y: f64| y.min(d);
            let (closed, cut_exactly) = (h * w * kept(a), h * 0.5 * w * (kept(a) + kept(upper)));
            let want = if jog <= tol { closed } else { cut_exactly };
            match cut {
                Ok(Some(section)) => {
                    let volume = section.body.volume_at(1e-6).unwrap();
                    if (volume - want).abs() > 1e-9 * w * d * h {
                        failures.push(format!("box {w} x {d} x {h}, jog {jog:e}: kept {volume:e}, not {want:e}"));
                    }
                }
                Ok(None) => failures.push(format!("box {w} x {d} x {h}, jog {jog:e}: nothing kept")),
                Err(e) => failures.push(format!("box {w} x {d} x {h}, jog {jog:e} (tolerance {tol:e}): a valid line was refused: {e}")),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Whether a step of a cutting line is closed is a decision about the model, so it rests on the
/// body's exact size, never on a mesh. A mesh body has no exact faces to size: its cutting line
/// is refused in words rather than closed to a precision measured from its triangles.
#[test]
fn a_cutting_lines_steps_are_closed_by_the_exact_body_never_a_mesh() {
    let tetra = solidcraft_kernel::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z], &[[0, 1, 2], [0, 1, 3], [1, 2, 3], [0, 2, 3]]).unwrap();
    let mesh = crate::ModelBody::new("Mesh".into(), tetra, 1);
    let stepped = line(SectionKind::Offset, &[(-0.1, 0.2), (0.5, 0.2), (0.5, 0.2 + 1e-6), (1.1, 0.2 + 1e-6)], ArrowSide::Right).unwrap();
    let why = mesh.section_line(&stepped).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(why.contains("mesh"), "a mesh body's cutting line was closed: {why:?}");
    // A B-rep block's closing distance is its record tolerance, an absolute length: the same
    // at every part size.
    for k in [1e-3, 1.0, 1e4] {
        let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(k, 0.5 * k, 0.2 * k)).unwrap();
        let tol = block.try_record().unwrap().tolerance;
        let block = crate::ModelBody::new("Block".into(), block, 1);
        assert_eq!(block.section_closing().unwrap(), tol, "box {k}");
    }
}

/// A closed step is said, never silent: the note names the step and the body's tolerance, and a
/// step the line keeps (longer than the tolerance) or a line without one has none.
#[test]
fn a_closed_step_is_said_with_its_length_and_the_tolerance() {
    let block = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 5.0, 2.0)).unwrap();
    let tol = block.try_record().unwrap().tolerance;
    let block = crate::ModelBody::new("Block".into(), block, 1);
    let stepped = |jog: f64| line(SectionKind::Offset, &[(-1.0, 1.0), (5.0, 1.0), (5.0, 1.0 + jog), (11.0, 1.0 + jog)], ArrowSide::Right).unwrap();
    let note = block.section_note(&stepped(1e-5)).unwrap().unwrap();
    assert!(note.contains("step of 1.000e-5 mm") && note.contains(&format!("tolerance ({tol:.3e} mm)")) && note.contains("closed"), "{note}");
    assert_eq!(block.section_note(&stepped(1e-3)).unwrap(), None);
    assert_eq!(block.section_note(&full((-1.0, 1.0), (11.0, 1.0), ArrowSide::Right)).unwrap(), None);
}

/// A step the kernel cannot hold as two ends on a part this large may be refused in words naming
/// the step, the tolerance and the part's size, never with the kernel's own message. That is
/// allowed in exactly one case: a part 1e4 mm across with a leg on its face y = 0 (a 10 m box cut
/// along legs on y = 0 with a 1e-4 mm step, five tolerances, past what the body closes, fails in
/// the kernel's boolean, as it does on upstream main). The same step on a smaller part (1e3 mm),
/// or on the large part with its legs off the face, is cut exactly and never refused.
///
/// A box `s` cube, legs at `y = leg` then `y = leg + step`, arrows right (keep `y` from 0 to the
/// leg), the step at `x = s / 2`: the kept volume is `s * (s/2 * leg + s/2 * (leg + step))`
/// `= s * s * (leg + step / 2)`, which for `leg = 0` is `s * s/2 * step`.
#[test]
fn a_step_the_kernel_cannot_cut_on_a_large_part_is_refused_in_words() {
    let parent = NamedView::Top.basis();
    let step = 1e-4;
    // (size, leg, may the kernel's limit refuse it)
    for (size, leg, refusal_allowed) in [(1e4, 0.0, true), (1e3, 0.0, false), (1e4, 1e3, false)] {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(size, size, size)).unwrap();
        let tol = body.try_record().unwrap().tolerance;
        assert!(step > tol && step <= 10.0 * tol, "{tol}");
        assert_eq!(refusal_allowed, size >= 1e4 && leg == 0.0, "a refusal is for a 1e4 mm part with a leg on y = 0 only");
        let block = crate::ModelBody::new("Block".into(), body, 1);
        // The step is five tolerances, so a rounding of the coordinate cannot change its class.
        let upper = leg + step;
        let stepped =
            line(SectionKind::Offset, &[(-0.1 * size, leg), (0.5 * size, leg), (0.5 * size, upper), (1.1 * size, upper)], ArrowSide::Right).unwrap();
        // Cut exactly, or (where allowed) refused in words; never closed (the step is past the
        // tolerance), never an SMLib message.
        match block.offset_section(&stepped, &parent) {
            Ok(Some(section)) => {
                let volume = section.body.volume_at(1e-6).unwrap();
                let want = size * size * (leg + 0.5 * (upper - leg));
                assert!((volume - want).abs() <= 1e-9 * want, "size {size}, leg {leg}: {volume} not {want}");
            }
            Ok(None) => panic!("size {size}, leg {leg}: nothing kept"),
            Err(e) => {
                let why = e.to_string();
                assert!(refusal_allowed, "size {size}, leg {leg}: a valid line was refused: {why}");
                assert!(why.contains("step of 1.000e-4 mm") && why.contains("tolerance") && why.contains("across"), "{why}");
                assert!(!why.contains("SMLib") && !why.contains("imprint"), "{why}");
            }
        }
    }
}

/// Closing is per step, so steps that are each within the tolerance can add up to a longer one,
/// and the note says so. A box 1 x 0.5 x 0.2 mm (tolerance 2e-5 mm), legs at `y = 0.1` and then
/// 9, 18 and 27 millionths of a mm above it, at x = 0.25, 0.5 and 0.75, arrows to the right so a
/// leg keeps `y` from 0 to the leg: the first step (9e-6) closes, the second is then 18e-6 from
/// the first leg and closes, the third is 27e-6, past the tolerance, and is kept. The kept volume
/// is `h * (0.75 * 0.1 + 0.25 * (0.1 + 27e-6))`, and the note names the 9e-6 step it closed and
/// the 27e-6 step that is kept.
#[test]
fn a_staircase_of_short_steps_says_the_step_it_adds_up_to() {
    let parent = NamedView::Top.basis();
    let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1.0, 0.5, 0.2)).unwrap();
    let tol = body.try_record().unwrap().tolerance;
    assert!((18e-6..27e-6).contains(&tol), "9e-6 and 18e-6 close, 27e-6 stays: {tol:e}");
    let block = crate::ModelBody::new("Block".into(), body, 1);
    let a = 0.1;
    let stairs = line(
        SectionKind::Offset,
        &[(-0.1, a), (0.25, a), (0.25, a + 9e-6), (0.5, a + 9e-6), (0.5, a + 18e-6), (0.75, a + 18e-6), (0.75, a + 27e-6), (1.1, a + 27e-6)],
        ArrowSide::Right,
    )
    .unwrap();
    let note = block.section_note(&stairs).unwrap().unwrap();
    assert!(note.contains("step of 9.000e-6 mm") && note.contains("add up to a step of 2.700e-5 mm") && note.contains("kept"), "{note}");
    // One short step alone adds up to nothing.
    let one = line(SectionKind::Offset, &[(-0.1, a), (0.5, a), (0.5, a + 9e-6), (1.1, a + 9e-6)], ArrowSide::Right).unwrap();
    assert!(!block.section_note(&one).unwrap().unwrap().contains("add up"));
    let section = block.offset_section(&stairs, &parent).unwrap().unwrap();
    let want = 0.2 * (0.75 * a + 0.25 * (a + 27e-6));
    let volume = section.body.volume_at(1e-6).unwrap();
    assert!((volume - want).abs() <= 1e-9, "{volume:e} not {want:e}");
}

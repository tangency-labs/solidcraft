use super::*;
use crate::section::validate_plane;

const EPS: f64 = 1e-12;

fn close(a: Vec3, b: Vec3) -> bool {
    (a - b).len() < EPS
}

/// A 50 mm cube's corners, from the origin.
fn cube() -> Vec<Vec3> {
    let s = 50.0;
    (0..8).map(|i| Vec3::new(f64::from(i & 1) * s, f64::from((i >> 1) & 1) * s, f64::from((i >> 2) & 1) * s)).collect()
}

/// The paper extents (width, height) of points seen through a frame.
fn extents(frame: &ViewFrame, points: &[Vec3]) -> Vec2 {
    let paper: Vec<Vec2> = points.iter().map(|p| frame.to_paper(*p)).collect();
    let span = |f: fn(&Vec2) -> f64| {
        let values = paper.iter().map(f);
        values.clone().fold(f64::NEG_INFINITY, f64::max) - values.fold(f64::INFINITY, f64::min)
    };
    Vec2::new(span(|p| p.x), span(|p| p.y))
}

fn full_size(view: NamedView) -> ViewFrame {
    ViewFrame::new(view.basis(), Scale::new(1.0, 1.0).unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap()
}

/// Every named view is an exact, right-handed, orthonormal basis whose normal points back at the
/// viewer: the principal views from where their names say, the isometric views from their
/// upper corners with paper x horizontal.
#[test]
fn each_named_view_looks_from_where_its_name_says() {
    let viewer = [
        (NamedView::Front, Vec3::new(0.0, -1.0, 0.0)),
        (NamedView::Back, Vec3::Y),
        (NamedView::Top, Vec3::Z),
        (NamedView::Bottom, Vec3::new(0.0, 0.0, -1.0)),
        (NamedView::Left, Vec3::new(-1.0, 0.0, 0.0)),
        (NamedView::Right, Vec3::X),
        (NamedView::IsoFrontRight, Vec3::new(1.0, -1.0, 1.0) * (1.0 / 3f64.sqrt())),
        (NamedView::IsoFrontLeft, Vec3::new(-1.0, -1.0, 1.0) * (1.0 / 3f64.sqrt())),
        (NamedView::IsoBackRight, Vec3::new(1.0, 1.0, 1.0) * (1.0 / 3f64.sqrt())),
        (NamedView::IsoBackLeft, Vec3::new(-1.0, 1.0, 1.0) * (1.0 / 3f64.sqrt())),
    ];
    assert_eq!(viewer.len(), NamedView::ALL.len());
    for (view, toward_viewer) in viewer {
        let b = view.basis();
        validate_plane(&b).unwrap();
        assert!(close(b.normal(), toward_viewer), "{view:?}: normal {:?}", b.normal());
        assert_eq!(b.origin, Vec3::ZERO);
        assert!(b.y.z >= 0.0, "{view:?}: paper y never points down");
        if matches!(view, NamedView::IsoFrontRight | NamedView::IsoFrontLeft | NamedView::IsoBackRight | NamedView::IsoBackLeft) {
            assert!(b.x.z.abs() < EPS, "{view:?}: paper x is horizontal");
        }
    }
    // The principal views' axes are exact, no rounding from a camera, and each lies on its paper
    // as the front view folded about the edge they share: the top and bottom views keep x along
    // +X, the back and side views keep y along +Z.
    let minus = |v: Vec3| Vec3::ZERO - v;
    let principal = [
        (NamedView::Front, Vec3::X, Vec3::Z),
        (NamedView::Back, minus(Vec3::X), Vec3::Z),
        (NamedView::Top, Vec3::X, Vec3::Y),
        (NamedView::Bottom, Vec3::X, minus(Vec3::Y)),
        (NamedView::Left, minus(Vec3::Y), Vec3::Z),
        (NamedView::Right, Vec3::Y, Vec3::Z),
    ];
    for (view, x, y) in principal {
        assert_eq!((view.basis().x, view.basis().y), (x, y), "{view:?}");
    }
    // The sketch plane XZ is not the front view: its y is -Z, a front view's is +Z.
    assert_eq!(Plane::XZ.y, Vec3::new(0.0, 0.0, -1.0));
    assert_eq!(NamedView::Front.basis().y, Vec3::Z);
    // No axis has a -0, so a view writes out as `[-1.0, 0.0, 0.0]`, never `[-1.0, -0.0, -0.0]`.
    let negative_zero = |v: Vec3| [v.x, v.y, v.z].iter().any(|c| *c == 0.0 && c.is_sign_negative());
    assert!(NamedView::ALL.iter().all(|v| !negative_zero(v.basis().x) && !negative_zero(v.basis().y)));
}

/// A view from a direction and an up gives the named views' bases (the principal ones exactly),
/// keeps paper y in the plane of the up, and refuses a direction or up it can't make a view from.
#[test]
fn a_view_from_a_direction_and_up_matches_the_named_views() {
    for view in NamedView::ALL {
        let named = view.basis();
        // Looking down, up is +Y (the back at the top); looking up, -Y (the front at the top).
        let up = match view {
            NamedView::Top => Vec3::Y,
            NamedView::Bottom => Vec3::new(0.0, -1.0, 0.0),
            _ => Vec3::Z,
        };
        let built = basis_looking(-named.normal(), up, Vec3::ZERO).unwrap();
        assert!(close(built.x, named.x) && close(built.y, named.y), "{view:?}: {built:?}");
    }
    assert_eq!(basis_looking(Vec3::Y, Vec3::Z, Vec3::ZERO).unwrap(), NamedView::Front.basis(), "exact");
    let leaning = basis_looking(Vec3::Y, Vec3::new(0.0, 0.1, 1.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
    assert_eq!((leaning.x, leaning.y, leaning.origin), (Vec3::X, Vec3::Z, Vec3::new(1.0, 2.0, 3.0)));
    let refused = [
        (Vec3::ZERO, Vec3::Z, Vec3::ZERO),
        (Vec3::new(f64::NAN, 1.0, 0.0), Vec3::Z, Vec3::ZERO),
        (Vec3::Y, Vec3::ZERO, Vec3::ZERO),
        (Vec3::Y, Vec3::new(0.0, f64::INFINITY, 0.0), Vec3::ZERO),
        (Vec3::new(0.0, 0.0, -1.0), Vec3::Z, Vec3::ZERO),
        (Vec3::Z, Vec3::new(1e-12, 0.0, 1.0), Vec3::ZERO),
        (Vec3::Y, Vec3::Z, Vec3::new(f64::NAN, 0.0, 0.0)),
        (Vec3::Y, Vec3::Z, Vec3::new(0.0, 1e13, 0.0)),
    ];
    for (direction, up, origin) in refused {
        assert!(basis_looking(direction, up, origin).is_err(), "{direction:?} {up:?} {origin:?}");
    }
    // A bad origin is named as such, not as a bad basis.
    for origin in [Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(0.0, 1e13, 0.0)] {
        assert_eq!(basis_looking(Vec3::Y, Vec3::Z, origin), Err(Invalid("a view's origin is finite and within 1e12 mm of the world's")));
    }
    assert_eq!(serde_json::from_value::<NamedView>(serde_json::json!("iso")).unwrap(), NamedView::IsoFrontRight);
    assert_eq!(serde_json::to_value(NamedView::IsoFrontRight).unwrap(), serde_json::json!("iso_front_right"));
}

/// An up just off the view direction still gives a square basis: its normal is the direction back
/// at the viewer to rounding, where the cross product alone would tilt it by up to 9e-9 rad.
#[test]
fn an_up_just_off_the_direction_still_looks_along_it() {
    for (direction, off) in [(Vec3::new(0.3, -0.7, 0.2), 1.0001e-9), (Vec3::new(1.0, 2.0, 3.0), 1.2e-9), (Vec3::Y, 1.0001e-9)] {
        let d = direction.normalized().unwrap();
        let aside = d.cross(Vec3::Z).normalized().unwrap();
        let basis = basis_looking(direction, d + aside * off, Vec3::ZERO).unwrap();
        let tilt = (basis.normal() + d).len();
        assert!(tilt < 1e-14 && basis.x.dot(d).abs() < 1e-15, "{direction:?}: tilted {tilt:e}");
    }
}

/// A 50 mm cube is a 50 mm square in every principal view at 1:1, and half that at 1:2. In an
/// orthographic isometric view each edge reads 50·√(2/3), and the outline is 50·√2 wide.
#[test]
fn a_50_mm_cube_measures_as_the_views_say() {
    for view in [NamedView::Front, NamedView::Back, NamedView::Top, NamedView::Bottom, NamedView::Left, NamedView::Right] {
        let size = extents(&full_size(view), &cube());
        assert!((size - Vec2::new(50.0, 50.0)).len() < EPS, "{view:?}: {size:?}");
        let half = ViewFrame::new(view.basis(), "1:2".parse().unwrap(), Vec2::ZERO, Vec2::ZERO).unwrap();
        assert!((extents(&half, &cube()) - Vec2::new(25.0, 25.0)).len() < EPS, "{view:?} at 1:2");
    }
    // Orthographic isometric: a vertical edge reads 50·√(2/3), and the outline is 50·√2 wide.
    let iso = full_size(NamedView::IsoFrontRight);
    let edge = iso.to_paper(Vec3::new(0.0, 0.0, 50.0)) - iso.to_paper(Vec3::ZERO);
    assert!((edge.len() - 50.0 * (2.0f64 / 3.0).sqrt()).abs() < EPS, "{edge:?}");
    assert!(edge.x.abs() < EPS, "a vertical edge stays vertical on paper");
    let size = extents(&iso, &cube());
    assert!((size.x - 50.0 * 2f64.sqrt()).abs() < EPS, "{size:?}");
}

/// The view's centre lands on its position, and the map scales about it.
#[test]
fn the_views_centre_lands_on_its_position() {
    let front = NamedView::Front.basis();
    let frame = ViewFrame::new(front, "2:1".parse().unwrap(), Vec2::new(50.0, 10.0), Vec2::new(210.0, 148.5)).unwrap();
    assert!((frame.to_paper(Vec3::new(50.0, 0.0, 10.0)) - Vec2::new(210.0, 148.5)).len() < EPS);
    assert!((frame.to_paper(Vec3::new(0.0, 7.0, 0.0)) - Vec2::new(110.0, 128.5)).len() < EPS, "depth doesn't move a point");
    // W07's example: a 100 x 20 front view on A3 at 2:1, centred: boundary 110..310 x 128.5..168.5.
    assert!((frame.to_paper(Vec3::new(100.0, 0.0, 20.0)) - Vec2::new(310.0, 168.5)).len() < EPS);
    let boundary = frame.boundary(&Aabb2 { min: Vec2::ZERO, max: Vec2::new(100.0, 20.0) }).unwrap();
    assert!(boundary.min.dist(Vec2::new(110.0, 128.5)) < EPS && boundary.max.dist(Vec2::new(310.0, 168.5)) < EPS, "{boundary:?}");
    // A box that is inside out, or not finite on paper, has no boundary: never one that drops a
    // corner. 1e308 is finite in the plane, but not at 2:1.
    let box_of = |x0: f64, y0: f64, x1: f64, y1: f64| Aabb2 { min: Vec2::new(x0, y0), max: Vec2::new(x1, y1) };
    let refused = [
        Aabb2::EMPTY,
        box_of(10.0, 0.0, 0.0, 10.0),
        box_of(f64::NAN, 0.0, 10.0, 10.0),
        box_of(0.0, 0.0, f64::INFINITY, 10.0),
        box_of(0.0, 0.0, 1e308, 10.0),
    ];
    for model in refused {
        assert_eq!(frame.boundary(&model), Err(Invalid("a view's box is not inside out and is finite on paper")), "{model:?}");
    }
    assert!(frame.boundary(&box_of(5.0, 5.0, 5.0, 5.0)).is_ok_and(|b| b.min == b.max), "a point's box is a point");
    let line = Seg2::Line { a: Vec2::ZERO, b: Vec2::new(100.0, 20.0) };
    assert_eq!(frame.seg_to_paper(&line), Seg2::Line { a: Vec2::new(110.0, 128.5), b: Vec2::new(310.0, 168.5) });
}

/// A scale is read and written as paper:model, kept as written, within 1:100000 to 1000:1.
#[test]
fn a_scale_reads_and_writes_as_paper_to_model() {
    for (text, factor) in [("1:1", 1.0), ("1:2", 0.5), ("2:1", 2.0), ("1:2.5", 0.4), ("1:100000", 1e-5), ("1000:1", 1000.0), ("3:7", 3.0 / 7.0)] {
        let s: Scale = text.parse().unwrap();
        assert_eq!((s.to_string(), s.factor()), (text.to_string(), factor), "{text}");
        assert_eq!(serde_json::to_value(s).unwrap(), serde_json::json!(text));
        assert_eq!(serde_json::from_value::<Scale>(serde_json::json!(text)).unwrap(), s);
    }
    // A plain number and a fraction are scales too (#29971): see the next test.
    let not_scales =
        ["", "1:", ":2", "1:2:3", "0:1", "1:0", "-1:2", "1:-2", "1:100001", "1001:1", "1 0:1", "1e3:1", "NaN:1", "inf:1", "1..5:1", "1:2.", "١:٢"];
    for text in not_scales {
        assert!(text.parse::<Scale>().is_err(), "{text:?}");
    }
    assert!(serde_json::from_value::<Scale>(serde_json::json!(0.5)).is_err(), "a bare number is not a scale");
    for (paper, model) in [(0.0, 1.0), (1.0, 0.0), (f64::NAN, 1.0), (1.0, f64::INFINITY), (1.0, 1e300), (1e-300, 1.0)] {
        assert!(Scale::new(paper, model).is_err(), "{paper}:{model}");
    }
    // Each side is capped too, or 1e300:1e300 (1:1) would write 603 characters.
    for (paper, model) in [(1e300, 1e300), (1e-300, 1e-300), (1.000001e6, 1.000001e6), (0.9e-6, 0.9e-6)] {
        assert!(Scale::new(paper, model).is_err(), "{paper}:{model}");
    }
    assert!("1000001:1000001".parse::<Scale>().is_err() && "0.0000009:0.0000009".parse::<Scale>().is_err());
    // The longest a scale writes: its widest sides, about 50 characters.
    for (paper, model) in [(1e6, 1e6), (MIN_PART, MIN_PART), (1.2345678901234567e-6, 1.2345678901234567e-6), (999999.9999999999, 999999.9999999999)] {
        let text = Scale::new(paper, model).unwrap().to_string();
        assert!(text.len() <= 50, "{text}");
        assert_eq!(text.parse::<Scale>().unwrap(), Scale::new(paper, model).unwrap(), "{text}");
    }
}

/// A detail view's default scale is twice its parent's, kept as an exact pair: 2:3's is 4:3, not
/// 1.3333333333333333:1, and 3:4's is 3:2 (#33774). A parent of X:1 or 1:X doubles as before.
#[test]
fn a_doubled_scale_is_an_exact_pair() {
    for (parent, doubled) in [
        ("1:1", "2:1"),
        ("2:1", "4:1"),
        ("1.5:1", "3:1"),
        ("1:2", "1:1"),
        ("1:4", "1:2"),
        ("1:5", "1:2.5"),
        ("2:3", "4:3"),
        ("3:4", "3:2"),
        ("2:5", "4:5"),
        ("1.5:2", "3:2"),
    ] {
        let s: Scale = parent.parse().unwrap();
        assert_eq!(s.doubled().unwrap().to_string(), doubled, "{parent}");
        assert_eq!(s.doubled().unwrap().factor(), s.factor() * 2.0, "{parent}");
    }
    assert!("1000:1".parse::<Scale>().unwrap().doubled().is_err(), "past the largest scale");
    // A pair whose doubled paper side is past the largest side is written from the factor.
    let wide: Scale = "600000:600001".parse().unwrap();
    assert!((wide.doubled().unwrap().factor() - wide.factor() * 2.0).abs() < 1e-12);
}

/// A scale may also be typed as one number, paper millimetres per model millimetre, which reads as
/// the smallest whole numbers (3 is 3:1, 0.1 is 1:10, 2.5 is 5:2), or as a fraction, paper/model
/// (1/4 is 1:4). Either is the same scale as its paper:model text, and is saved as that text (#29971).
#[test]
fn a_scale_typed_as_a_number_or_a_fraction_reads_as_paper_to_model() {
    let typed = [
        ("3", "3:1"),
        ("1", "1:1"),
        ("0.1", "1:10"),
        ("0.25", "1:4"),
        ("0.5", "1:2"),
        ("0.50", "1:2"),
        ("2.5", "5:2"),
        ("1.5", "3:2"),
        ("0.75", "3:4"),
        ("007", "7:1"),
        (" 2 ", "2:1"),
        ("1000", "1000:1"),
        ("0.00001", "1:100000"),
        ("1/4", "1:4"),
        ("3/2", "3:2"),
        (" 1 / 2.5 ", "1:2.5"),
        ("1/100000", "1:100000"),
    ];
    for (typed, written) in typed {
        let s: Scale = typed.parse().unwrap_or_else(|e| panic!("{typed:?}: {e}"));
        assert_eq!((s.to_string(), s), (written.to_string(), written.parse().unwrap()), "{typed:?}");
        assert_eq!(serde_json::from_value::<Scale>(serde_json::json!(typed)).unwrap(), s, "{typed:?}");
        assert_eq!(serde_json::to_value(s).unwrap(), serde_json::json!(written), "{typed:?} is saved as paper:model");
    }
    // Zero, signs, past 1000:1 or 1:100000, more digits than a side holds, a number's other spellings,
    // a fraction of zero, two separators, and other scripts' digits.
    let refused = [
        "0",
        "0.0",
        "-3",
        "+3",
        "1001",
        "0.000009",
        "0.1234567",
        "1e3",
        "NaN",
        "inf",
        ".5",
        "5.",
        "3 0",
        "1/0",
        "0/1",
        "-1/4",
        "1/4/2",
        "1/2:3",
        "1:2/3",
        "/",
        "99999999999999999999999",
        "0.00000000000000000000001",
        "½",
        "３",
        "١",
    ];
    for text in refused {
        assert!(text.parse::<Scale>().is_err(), "{text:?}");
    }
    let message = "x".parse::<Scale>().unwrap_err().to_string();
    assert!(message.contains("1:2") && message.contains("1/4") && message.contains("3 is 3:1"), "{message}");
}

/// A scale may be typed as a length on paper for one of the model, inches to the foot as drawings in
/// feet and inches write it: `1/2" = 1'-0"` is 1:24. It is saved as paper:model, in the smallest
/// whole numbers.
#[test]
fn a_scale_typed_as_inches_to_the_foot_reads_as_paper_to_model() {
    let typed = [
        ("1/2\" = 1'-0\"", "1:24"),
        ("1/2\"=1'-0\"", "1:24"),
        ("1/2 = 1'", "1:24"),
        ("1/4\" = 1'-0\"", "1:48"),
        ("3/4\" = 1'-0\"", "1:16"),
        ("1\" = 1'-0\"", "1:12"),
        ("1-1/2\" = 1'-0\"", "1:8"),
        ("1 1/2\" = 1'", "1:8"),
        ("3\" = 1'-0\"", "1:4"),
        ("6\" = 1'-0\"", "1:2"),
        ("1/8\" = 12\"", "1:96"),
        ("0.75\" = 1'", "1:16"),
        ("1\" = 10'", "1:120"),
        ("3/16\" = 1' 0\"", "1:64"),
        ("1\" = 1'-6\"", "1:18"),
        ("12\" = 1'-0\"", "1:1"),
        ("2\" = 1\"", "2:1"),
    ];
    for (typed, written) in typed {
        let s: Scale = typed.parse().unwrap_or_else(|e| panic!("{typed:?}: {e}"));
        assert_eq!(s.to_string(), written, "{typed:?}");
        assert_eq!(serde_json::to_value(s).unwrap(), serde_json::json!(written), "{typed:?} is saved as paper:model");
    }
    // No length either side, a model length with no mark, zero, signs, two equals signs, and a
    // denominator of zero.
    let refused =
        ["=", "1/2\" =", "= 1'", "1/2\" = 1", "0\" = 1'", "1/2\" = 0'", "-1/2\" = 1'", "1/2\" = 1' = 2'", "1/0\" = 1'", "1/2\" = x'", "½\" = 1'"];
    for text in refused {
        assert!(text.parse::<Scale>().is_err(), "{text:?}");
    }
    let message = "x".parse::<Scale>().unwrap_err().to_string();
    assert!(message.contains("1'-0"), "{message}");
}

/// In the architectural notation a reduction of a whole number of 64ths of an inch to the foot is
/// written as inches to the foot; anything else, full size and enlargements among them, as a ratio.
#[test]
fn a_scale_writes_as_inches_to_the_foot_in_the_architectural_notation() {
    let written = [
        ("1:2", "6\" = 1'-0\""),
        ("1:4", "3\" = 1'-0\""),
        ("1:8", "1-1/2\" = 1'-0\""),
        ("1:12", "1\" = 1'-0\""),
        ("1:16", "3/4\" = 1'-0\""),
        ("1:24", "1/2\" = 1'-0\""),
        ("1:32", "3/8\" = 1'-0\""),
        ("1:48", "1/4\" = 1'-0\""),
        ("1:64", "3/16\" = 1'-0\""),
        ("1:96", "1/8\" = 1'-0\""),
        ("1:192", "1/16\" = 1'-0\""),
        ("1:768", "1/64\" = 1'-0\""),
        ("2:3", "8\" = 1'-0\""),
        // Not a whole number of 64ths, full size or larger: a ratio.
        ("1:5", "1:5"),
        ("1:10", "1:10"),
        ("1:1000", "1:1000"),
        ("1:1", "1:1"),
        ("2:1", "2:1"),
    ];
    for (scale, text) in written {
        let s: Scale = scale.parse().unwrap();
        assert_eq!(s.written(ScaleNotation::Architectural), text, "{scale}");
        assert_eq!(s.written(ScaleNotation::Ratio), scale, "{scale}");
        // What it writes reads back as the same scale.
        assert_eq!(text.parse::<Scale>().unwrap(), s, "{text}");
    }
    // The architectural presets each write as inches to the foot, largest first.
    assert!(ARCHITECTURAL.iter().all(|s| s.architectural().is_some()));
    assert!(ARCHITECTURAL.windows(2).all(|w| w[0].factor() > w[1].factor()));
    let fitted: Vec<String> = ScaleNotation::Architectural.presets().iter().map(ToString::to_string).collect();
    assert_eq!(fitted[..8], ["50:1", "20:1", "10:1", "5:1", "2:1", "1.5:1", "1:1", "1:2"]);
    assert_eq!(fitted.last().map(String::as_str), Some("1:192"));
    assert_eq!(ScaleNotation::Ratio.presets(), PRESETS);
    // A view too wide for 1:1 on A3 takes 6" = 1'-0", one too wide for 1:10 takes 1/16" = 1'-0" before nothing.
    let a3 = Vec2::new(400.0, 277.0);
    let architectural = ScaleNotation::Architectural.presets();
    assert_eq!(Scale::fit_among(Vec2::new(401.0, 10.0), a3, &architectural).map(|s| s.to_string()), Some("1:2".into()));
    assert_eq!(Scale::fit_among(Vec2::new(4000.0, 10.0), a3, &architectural).map(|s| s.to_string()), Some("1:12".into()));
    assert_eq!(Scale::fit_among(Vec2::new(400.0 * 192.0, 10.0), a3, &architectural).map(|s| s.to_string()), Some("1:192".into()));
    assert_eq!(Scale::fit_among(Vec2::new(400.0 * 193.0, 10.0), a3, &architectural), None);
}

/// The presets are ISO 5455's recommended scales with 1.5:1, 1:3, 1:4, 1:6 and 1:8 added: between 2:1 and 1:10
/// ISO 5455's steps halve or more, and a view would jump past the size that fits. Nothing else is added.
#[test]
fn the_presets_are_iso_5455s_with_steps_between_2_1_and_1_10() {
    let texts: Vec<String> = PRESETS.iter().map(ToString::to_string).collect();
    let expected = [
        "50:1", "20:1", "10:1", "5:1", "2:1", "1.5:1", "1:1", "1:2", "1:3", "1:4", "1:5", "1:6", "1:8", "1:10", "1:20", "1:50", "1:100", "1:200",
        "1:500", "1:1000", "1:2000", "1:5000", "1:10000",
    ];
    assert_eq!(texts, expected);
    // A view that fits at 1.5:1 but not 2:1 takes 1.5:1, no longer 1:1; one that just misses 1:5 takes 1:6.
    let a3 = Vec2::new(400.0, 277.0);
    assert_eq!(Scale::fit(Vec2::new(250.0, 10.0), a3).map(|s| s.to_string()), Some("1.5:1".into()));
    assert_eq!(Scale::fit(Vec2::new(2001.0, 10.0), a3).map(|s| s.to_string()), Some("1:6".into()));
}

/// The fitted scale is the largest preset at which the view fits: W07's 100 x 20 front
/// view fits an A3 drawing area at 2:1 (5:1 would be 500 mm wide), exactly fitting counts, and a
/// view too large for every preset gets none.
#[test]
fn the_fitted_scale_is_the_largest_preset_that_fits() {
    let a3 = Vec2::new(400.0, 277.0);
    assert_eq!(Scale::fit(Vec2::new(100.0, 20.0), a3).map(|s| s.to_string()), Some("2:1".into()));
    assert_eq!(Scale::fit(Vec2::new(400.0, 10.0), a3).map(|s| s.to_string()), Some("1:1".into()), "an exact fit counts");
    assert_eq!(Scale::fit(Vec2::new(400.1, 10.0), a3).map(|s| s.to_string()), Some("1:2".into()));
    assert_eq!(Scale::fit(Vec2::new(1.0, 1.0), a3).map(|s| s.to_string()), Some("50:1".into()));
    assert_eq!(Scale::fit(Vec2::new(4e6, 1.0), a3).map(|s| s.to_string()), Some("1:10000".into()), "ISO 5455's smallest");
    assert_eq!(Scale::fit(Vec2::new(5e6, 1.0), a3), None);
    // An exact fit at a reduction counts though its factor rounds: 1675.75 * 0.2 is 335.15000000000003.
    let room = Vec2::new(335.15, 1000.0);
    assert_eq!(Scale::fit(Vec2::new(1675.75, 1.0), room).map(|s| s.to_string()), Some("1:5".into()));
    // The presets run largest first.
    assert!(PRESETS.windows(2).all(|w| w[0].factor() > w[1].factor()));
    // A size of 0 sets no limit that way: a line fits by its length, a point at the largest preset.
    assert_eq!(Scale::fit(Vec2::new(0.0, 20.0), a3).map(|s| s.to_string()), Some("10:1".into()));
    assert_eq!(Scale::fit(Vec2::ZERO, a3).map(|s| s.to_string()), Some("50:1".into()));
    // A size or room that is negative or not finite fits nothing.
    for (size, room) in [
        (Vec2::new(-1.0, 1.0), a3),
        (Vec2::new(1.0, -0.0001), a3),
        (Vec2::new(f64::NAN, 1.0), a3),
        (Vec2::new(1.0, f64::INFINITY), a3),
        (Vec2::new(1.0, 1.0), Vec2::new(-400.0, 277.0)),
        (Vec2::new(1.0, 1.0), Vec2::new(f64::INFINITY, 277.0)),
        (Vec2::new(1.0, 1.0), Vec2::new(400.0, f64::NAN)),
    ] {
        assert_eq!(Scale::fit(size, room), None, "{size:?} in {room:?}");
    }
}

/// Whether any component of `v` is -0.
fn negative_zero(v: Vec3) -> bool {
    [v.x, v.y, v.z].iter().any(|c| *c == 0.0 && c.is_sign_negative())
}

/// Projected from the front view, each side is exactly a named view: in third angle the side the
/// view sits on (right of the front, the right view), in first angle the side away from it, as
/// ISO 5456-2 places them. Their axes are exact, with no -0, and the names read as written.
#[test]
fn projected_views_of_the_front_are_the_named_views_in_either_angle() {
    use ProjectedSide::{Above, Below, Left, Right};
    let front = NamedView::Front.basis();
    let sides = [
        (Right, NamedView::Right, NamedView::Left),
        (Left, NamedView::Left, NamedView::Right),
        (Above, NamedView::Top, NamedView::Bottom),
        (Below, NamedView::Bottom, NamedView::Top),
    ];
    for (side, third, first) in sides {
        for (projection, named) in [(Projection::Third, third), (Projection::First, first)] {
            let view = projected_basis(&front, side, projection).unwrap();
            assert_eq!(view, named.basis(), "{side:?} in {projection:?}");
            assert!(!negative_zero(view.x) && !negative_zero(view.y), "{side:?} in {projection:?}: {view:?}");
        }
    }
    let names: Vec<_> = ProjectedSide::ALL.iter().map(|s| serde_json::to_value(s).unwrap()).collect();
    assert_eq!(names, [serde_json::json!("left"), serde_json::json!("right"), serde_json::json!("above"), serde_json::json!("below")]);
    assert!(serde_json::from_value::<ProjectedSide>(serde_json::json!("top")).is_err());
}

/// From any view: the projected view looks from its side's paper axis (or the opposite one in
/// first angle), keeps the parent's other axis and origin, and is a basis; four quarter turns the
/// same way bring the parent back, and so does a turn and its opposite.
#[test]
fn a_projected_view_is_its_parent_turned_a_quarter_turn() {
    use ProjectedSide::{Above, Below, Left, Right};
    let leaning = basis_looking(Vec3::new(0.3, 1.0, -0.2), Vec3::new(0.1, 0.2, 1.0), Vec3::new(5.0, -7.0, 2.0)).unwrap();
    for parent in NamedView::ALL.map(NamedView::basis).into_iter().chain([leaning]) {
        for projection in [Projection::Third, Projection::First] {
            let from = if projection == Projection::Third { 1.0 } else { -1.0 };
            for side in ProjectedSide::ALL {
                let view = projected_basis(&parent, side, projection).unwrap();
                validate_plane(&view).unwrap();
                assert_eq!(view.origin, parent.origin);
                let (toward_viewer, kept, kept_by) = match side {
                    Right => (parent.x * from, view.y, parent.y),
                    Left => (parent.x * -from, view.y, parent.y),
                    Above => (parent.y * from, view.x, parent.x),
                    Below => (parent.y * -from, view.x, parent.x),
                };
                assert!(close(view.normal(), toward_viewer) && kept == kept_by, "{parent:?} {side:?} {projection:?}: {view:?}");
            }
            let turned = |mut b: Plane, side, n: usize| {
                for _ in 0..n {
                    b = projected_basis(&b, side, projection).unwrap();
                }
                b
            };
            for side in ProjectedSide::ALL {
                let back = turned(parent, side, 4);
                assert!(close(back.x, parent.x) && close(back.y, parent.y), "{parent:?}: four turns {side:?}");
            }
            for (side, opposite) in [(Right, Left), (Above, Below)] {
                let back = turned(turned(parent, side, 1), opposite, 1);
                assert!(close(back.x, parent.x) && close(back.y, parent.y), "{parent:?}: {side:?} then {opposite:?}");
            }
        }
        // The principal views' projections stay exact, with no -0.
        if parent.x.x.fract() == 0.0 && parent.x.y.fract() == 0.0 && parent.x.z.fract() == 0.0 {
            for (side, projection) in ProjectedSide::ALL.into_iter().flat_map(|s| [(s, Projection::Third), (s, Projection::First)]) {
                let view = projected_basis(&parent, side, projection).unwrap();
                assert!(!negative_zero(view.x) && !negative_zero(view.y), "{parent:?} {side:?} {projection:?}");
            }
        }
    }
    let skewed = Plane { x: Vec3::new(1.0, 0.1, 0.0), ..NamedView::Front.basis() };
    let not_finite = Plane { origin: Vec3::new(f64::NAN, 0.0, 0.0), ..NamedView::Front.basis() };
    for parent in [skewed, not_finite] {
        assert_eq!(projected_basis(&parent, Right, Projection::Third), Err(Invalid("a view's basis is finite and orthonormal")));
    }
}

/// An aligned projected view takes its parent's scale and lines up with it: every corner of a box
/// sits as high in the front view and the views to its left and right, and as far across in the
/// views above and below it; the projected view's centre lands at the position asked for along the
/// free axis. A position past the paper's limit is refused.
#[test]
fn an_aligned_view_lines_up_with_its_parent() {
    let corners: Vec<Vec3> =
        (0..8).map(|i| Vec3::new(f64::from(i & 1) * 100.0, f64::from((i >> 1) & 1) * 50.0, f64::from((i >> 2) & 1) * 20.0)).collect();
    let front = ViewFrame::new(NamedView::Front.basis(), "1:2".parse().unwrap(), Vec2::new(50.0, 10.0), Vec2::new(150.0, 150.0)).unwrap();
    for projection in [Projection::Third, Projection::First] {
        for side in ProjectedSide::ALL {
            let centre = Vec2::new(25.0, -10.0);
            let view = front.aligned(side, projection, centre, Vec2::new(300.0, 60.0)).unwrap();
            assert_eq!(view.scale(), front.scale());
            let across = matches!(side, ProjectedSide::Above | ProjectedSide::Below);
            for p in &corners {
                let (a, b) = (front.to_paper(*p), view.to_paper(*p));
                let lined_up = if across { (a.x - b.x).abs() } else { (a.y - b.y).abs() };
                assert!(lined_up < EPS, "{side:?} {projection:?}: {p:?} at {a:?} and {b:?}");
            }
            let at = view.paper_map().apply(centre);
            let free = if across { (at.y - 60.0).abs() } else { (at.x - 300.0).abs() };
            assert!(free < EPS, "{side:?} {projection:?}: centre at {at:?}");
        }
    }
    let right = front.aligned(ProjectedSide::Right, Projection::Third, Vec2::ZERO, Vec2::new(5000.001, 0.0));
    assert!(right.is_err(), "past the paper's limit");
    assert!(front.aligned(ProjectedSide::Above, Projection::Third, Vec2::new(f64::NAN, 0.0), Vec2::ZERO).is_err(), "a centre not finite");
}

/// What a frame refuses: a basis that isn't orthonormal or finite, a centre that isn't finite, and
/// a position past the paper's limit.
#[test]
fn a_frame_refuses_hostile_input() {
    let one = Scale::new(1.0, 1.0).unwrap();
    let front = NamedView::Front.basis();
    let bases = [
        Plane { x: Vec3::new(2.0, 0.0, 0.0), ..front },
        Plane { x: Vec3::Z, ..front },
        Plane { origin: Vec3::new(f64::NAN, 0.0, 0.0), ..front },
        Plane { y: Vec3::new(0.0, 0.0, f64::INFINITY), ..front },
    ];
    for basis in bases {
        assert!(ViewFrame::new(basis, one, Vec2::ZERO, Vec2::ZERO).is_err(), "{basis:?}");
    }
    for centre in [Vec2::new(f64::NAN, 0.0), Vec2::new(0.0, f64::INFINITY), Vec2::new(1e13, 0.0)] {
        assert!(ViewFrame::new(front, one, centre, Vec2::ZERO).is_err(), "{centre:?}");
    }
    for position in [Vec2::new(5000.001, 0.0), Vec2::new(0.0, -5000.001), Vec2::new(f64::NAN, 0.0)] {
        assert!(ViewFrame::new(front, one, Vec2::ZERO, position).is_err(), "{position:?}");
    }
    assert!(ViewFrame::new(front, one, Vec2::ZERO, Vec2::new(5000.0, -5000.0)).is_ok());
}

/// A side's free axis is x for a view to the left or right of its parent, y above or below it.
#[test]
fn a_sides_free_axis_is_x_beside_its_parent_and_y_above_or_below() {
    let p = Vec2::new(3.0, 4.0);
    for side in [ProjectedSide::Left, ProjectedSide::Right] {
        assert_eq!((side.along(p), side.on_free_axis(p, 9.0)), (3.0, Vec2::new(9.0, 4.0)), "{side:?}");
    }
    for side in [ProjectedSide::Above, ProjectedSide::Below] {
        assert_eq!((side.along(p), side.on_free_axis(p, 9.0)), (4.0, Vec2::new(3.0, 9.0)), "{side:?}");
    }
}

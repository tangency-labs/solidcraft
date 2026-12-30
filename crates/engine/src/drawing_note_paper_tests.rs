use solidcraft_doc::drawing::note::Anchor;
use solidcraft_geom::cell::{Content, HAlign, Part};
use solidcraft_geom::paper::text::TextRun;
use solidcraft_sketch::{TextMetrics, TextStyle, font_data};

use super::*;

const LINE_MM: f64 = 0.25;

fn note(at: [f64; 2], cap_mm: Option<f64>) -> Note {
    Note {
        id: 9,
        anchor: Anchor::Sheet(1),
        at,
        content: Content(vec![Part::Text("ROUND".into())]),
        cap_mm,
        wrap_mm: None,
        align: None,
        rotation: 0.0,
        branches: Vec::new(),
        leaders: Vec::new(),
        hardware: None,
        format: false,
    }
}

/// `tips` as the ends of a note's first leaders, in order.
fn numbered(tips: &[Vec2]) -> Vec<Tip> {
    tips.iter().enumerate().map(|(leader, at)| Tip { leader, at: *at }).collect()
}

/// `note` reading `text`, in the built-in font, in English.
fn drawn(note: &Note, text: &str, tip: Option<Vec2>) -> OnPaper {
    note_group(note, text, &numbered(tip.as_slice()), LINE_MM, EndStyle::default(), &PaperFonts::new("", "en", true))
}

fn runs(group: &Group) -> Vec<&TextRun> {
    group.items.iter().filter_map(|item| if let Item::Text(run) = item { Some(run) } else { None }).collect()
}

/// The leader's line point by point, and its arrowhead's tip.
fn leader_of(group: &Group) -> Option<(Vec<Vec2>, Vec2)> {
    let line = group.items.iter().find_map(|item| match item {
        Item::Stroke { path, .. } => Some(std::iter::once(path[0].start()).chain(path.iter().map(|seg| seg.end())).collect()),
        _ => None,
    })?;
    let tip = group.items.iter().find_map(|item| if let Item::Fill { region } = item { Some(region.outer.segs[0].start()) } else { None })?;
    Some((line, tip))
}

fn width(text: &str, cap_mm: f64) -> f64 {
    TextMetrics::new(&font_data(None).unwrap(), &TextStyle::default()).unwrap().line_width(text, cap_mm).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// A note's text is centred on its place, at its own capital height or a dimension's, in a group of
/// its own kind.
#[test]
fn a_notes_text_is_centred_on_its_place() {
    for (cap_mm, at) in [(None, [20.0, 10.0]), (Some(5.0), [120.0, 60.0])] {
        let on = drawn(&note(at, cap_mm), "ROUND", None);
        assert_eq!((on.group.object, on.group.kind, on.why.as_deref()), (9, ObjectKind::Note, None));
        let cap = cap_mm.unwrap_or(TEXT_MM);
        let texts = runs(&on.group);
        assert_eq!(texts.len(), 1);
        assert!(close(texts[0].origin.x + width("ROUND", cap) / 2.0, at[0]), "{:?}", texts[0].origin);
        assert!(leader_of(&on.group).is_none());
    }
}

/// `note` aligned as `align`.
fn aligned(at: [f64; 2], align: HAlign) -> Note {
    Note { align: Some(align), ..note(at, None) }
}

/// A note starts at its place, is centred on it, or ends at it, by its alignment, level with it either
/// way: the one line's first glyph is at the place for left, its last for right.
#[test]
fn a_note_starts_at_is_centred_on_or_ends_at_its_place() {
    let text = "2 x 8.5mm Holes - Smooth Bore";
    let w = width(text, TEXT_MM);
    for (align, start) in [(HAlign::Left, 15.0), (HAlign::Centre, 15.0 - w / 2.0), (HAlign::Right, 15.0 - w)] {
        let on = drawn(&aligned([15.0, 60.0], align), text, None);
        let texts = runs(&on.group);
        assert_eq!(texts.len(), 1, "{align:?}");
        assert!(close(texts[0].origin.x, start), "{align:?}: {:?} wants {start}", texts[0].origin);
    }
}

/// A note saved before alignments (no `align` in its file) has none and draws exactly as it did: its text centred on its place, however long, and what it saves again has no `align`.
#[test]
fn a_note_saved_before_alignments_is_still_centred() {
    let old = solidcraft_derive::json!({"id": "0000000000009", "anchor": {"sheet": "0000000000001"}, "at": [15.0, 60.0], "content": [{"text": "2 x 8.5mm Holes - Smooth Bore"}]});
    let note: Note = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(note.align, None);
    assert_eq!(serde_json::to_value(&note).unwrap(), old);
    let text = "2 x 8.5mm Holes - Smooth Bore";
    let on = drawn(&note, text, None);
    let texts = runs(&on.group);
    assert!(close(texts[0].origin.x + width(text, TEXT_MM) / 2.0, 15.0), "{:?}", texts[0].origin);
}

/// A multi-line note saved before alignments draws as it did on main: the block of lines centred on its
/// place, every line starting at the block's left edge. Derived from the old layout, not from this one:
/// the block is as wide as its longest line, and main set each line from the block's left edge.
#[test]
fn a_multi_line_note_saved_before_alignments_draws_as_it_did() {
    let (long, short) = ("TAPPED M8 THROUGH ALL", "M8");
    let old = solidcraft_derive::json!({"id": "0000000000009", "anchor": {"sheet": "0000000000001"}, "at": [100.0, 60.0], "content": [{"text": format!("{long}\n{short}")}]});
    let note: Note = serde_json::from_value(old).unwrap();
    let on = drawn(&note, &format!("{long}\n{short}"), None);
    let lines = runs(&on.group);
    assert_eq!(lines.len(), 2);
    let left_edge = 100.0 - width(long, TEXT_MM) / 2.0;
    for line in lines {
        assert!(close(line.origin.x, left_edge), "{:?} wants x {left_edge}", line.origin);
    }
}

/// Each line of a note with several starts at the place for left, is centred on it for centre and ends at it
/// for right.
#[test]
fn each_line_of_a_note_stands_as_the_note_does() {
    let (long, short) = ("TAPPED M8 THROUGH", "M8");
    let text = format!("{long}\n{short}");
    let (wl, ws) = (width(long, TEXT_MM), width(short, TEXT_MM));
    assert!(ws < wl);
    let line = |align: HAlign| {
        let on = drawn(&aligned([100.0, 60.0], align), &text, None);
        let mut lines: Vec<(f64, f64)> = runs(&on.group).iter().map(|run| (run.origin.y, run.origin.x)).collect();
        lines.sort_by(|a, b| b.0.total_cmp(&a.0));
        assert_eq!(lines.len(), 2, "{align:?}");
        (lines[0].1, lines[1].1)
    };
    let (l_long, l_short) = line(HAlign::Left);
    assert!(close(l_long, 100.0) && close(l_short, 100.0), "{l_long} {l_short}");
    let (c_long, c_short) = line(HAlign::Centre);
    assert!(close(c_long, 100.0 - wl / 2.0) && close(c_short, 100.0 - ws / 2.0), "{c_long} {c_short}");
    let (r_long, r_short) = line(HAlign::Right);
    assert!(close(r_long + wl, 100.0) && close(r_short + ws, 100.0), "{r_long} {r_short}");
}

/// A leader meets the text where it is, not where its place is: from the left of a note that starts at its
/// place it ends beside its first letter.
#[test]
fn a_leader_follows_an_aligned_notes_text() {
    let w = width("ROUND", TEXT_MM);
    let tip = Vec2::new(-40.0, 0.0);
    for (align, left_edge) in [(HAlign::Left, 0.0), (HAlign::Right, -w)] {
        let on = drawn(&aligned([0.0, 0.0], align), "ROUND", Some(tip));
        let (line, _) = leader_of(&on.group).unwrap();
        let end = line.last().unwrap();
        assert!(end.x < left_edge && end.x > tip.x, "{align:?}: {line:?}");
        assert!(left_edge - end.x < w, "{align:?}: {line:?}");
    }
}

/// From beside the text, a leader ends with a landing up to the text's gap, on the side it comes
/// from; its arrowhead's tip is where it points.
#[test]
fn a_leader_lands_on_the_side_it_comes_from() {
    let half = width("ROUND", TEXT_MM) / 2.0 + GAP_MM;
    let landing = LANDING_PER_LINE_WIDTH * LINE_MM;
    for (tip, side) in [(Vec2::new(-40.0, -30.0), -1.0), (Vec2::new(60.0, 25.0), 1.0)] {
        let on = drawn(&note([0.0, 0.0], None), "ROUND", Some(tip));
        let (line, end) = leader_of(&on.group).unwrap();
        assert_eq!(end, tip);
        let last = line.last().copied().unwrap();
        let before = line[line.len() - 2];
        assert!(close(last.x, side * half) && close(last.y, 0.0), "{line:?}");
        assert!(close(before.x, side * (half + landing)) && close(before.y, 0.0), "{line:?}");
    }
}

/// Each leader's line point by point, and the arrowheads' tips.
fn leaders_of(group: &Group) -> (Vec<Vec<Vec2>>, Vec<Vec2>) {
    let lines = group.items.iter().filter_map(|item| match item {
        Item::Stroke { path, .. } => Some(std::iter::once(path[0].start()).chain(path.iter().map(|seg| seg.end())).collect()),
        _ => None,
    });
    let tips = group.items.iter().filter_map(|item| if let Item::Fill { region } = item { Some(region.outer.segs[0].start()) } else { None });
    (lines.collect(), tips.collect())
}

/// A note with several leaders draws each, its arrowhead where it points. The landing on a side is
/// drawn once, by the first leader from that side; the next from that side ends where it starts, so
/// they meet there. A leader that can't be drawn leaves the landing to the next one.
#[test]
fn leaders_from_one_side_meet_at_its_landing() {
    let half = width("ROUND", TEXT_MM) / 2.0 + GAP_MM;
    let landing = LANDING_PER_LINE_WIDTH * LINE_MM;
    let tips = [Vec2::new(-40.0, -30.0), Vec2::new(-50.0, 10.0), Vec2::new(60.0, 25.0)];
    let on = note_group(&note([0.0, 0.0], None), "ROUND", &numbered(&tips), LINE_MM, EndStyle::default(), &PaperFonts::new("", "en", true));
    let (lines, ends) = leaders_of(&on.group);
    assert_eq!(ends, tips);
    let knee = |side: f64| Vec2::new(side * (half + landing), 0.0);
    let text = |side: f64| Vec2::new(side * half, 0.0);
    // Each line starts at its arrowhead's base, an arrowhead's length from the tip towards the knee.
    let solidcraft_geom::paper::annotate::Terminator::Arrow { length_mm: arrow, .. } = crate::drawing_dimension_paper::ARROW else {
        panic!("a dimension's arrowhead")
    };
    let base = |tip: Vec2, to: Vec2| tip + (to - tip) * (arrow / tip.dist(to));
    let expected = [
        vec![base(tips[0], knee(-1.0)), knee(-1.0), text(-1.0)],
        vec![base(tips[1], knee(-1.0)), knee(-1.0)],
        vec![base(tips[2], knee(1.0)), knee(1.0), text(1.0)],
    ];
    assert_eq!(lines.len(), 3, "{lines:?}");
    for (line, want) in lines.iter().zip(&expected) {
        assert!(line.len() == want.len() && line.iter().zip(want).all(|(a, b)| a.dist(*b) < 1e-9), "{line:?} != {want:?}");
    }
    // The first from the left is too short to draw: the second draws the landing.
    let short = Vec2::new(-(half + landing + 0.1), 0.0);
    let on =
        note_group(&note([0.0, 0.0], None), "ROUND", &numbered(&[short, tips[0]]), LINE_MM, EndStyle::default(), &PaperFonts::new("", "en", true));
    let (lines, ends) = leaders_of(&on.group);
    assert_eq!((ends, on.why.as_deref()), (vec![tips[0]], Some("its leader ends too near its text to draw")));
    assert!(lines.len() == 1 && lines[0].len() == 3 && lines[0][2].dist(text(-1.0)) < 1e-9, "{lines:?}");
}

/// From over or under the text, where a landing would run back through it, the leader runs straight
/// to the nearer side, with no landing.
#[test]
fn a_leader_from_above_runs_straight_to_the_nearer_side() {
    let half = width("ROUND", TEXT_MM) / 2.0 + GAP_MM;
    for (tip, side) in [(Vec2::new(-1.0, 30.0), -1.0), (Vec2::new(1.0, -30.0), 1.0)] {
        let on = drawn(&note([0.0, 0.0], None), "ROUND", Some(tip));
        let (line, _) = leader_of(&on.group).unwrap();
        assert_eq!(line.len(), 2, "{line:?}");
        assert!(close(line[1].x, side * half) && close(line[1].y, 0.0), "{line:?}");
    }
}

/// A leader too short for its arrowhead is left out and said why; the text stays.
#[test]
fn a_leader_too_short_for_its_arrowhead_is_left_out() {
    let half = width("ROUND", TEXT_MM) / 2.0 + GAP_MM;
    for tip in [Vec2::new(half, 0.0), Vec2::new(half + 0.5, 0.0)] {
        let on = drawn(&note([0.0, 0.0], None), "ROUND", Some(tip));
        assert!(leader_of(&on.group).is_none(), "{tip:?}");
        assert_eq!(on.why.as_deref(), Some("its leader ends too near its text to draw"));
        assert_eq!(runs(&on.group).len(), 1);
    }
}

/// `run`ning `note`'s leaders, by number.
fn running(note: &Note, leaders: &[LeaderRun]) -> Note {
    Note { leaders: leaders.to_vec(), ..note.clone() }
}

/// A leader runs from its arrow through its bends, each measured from the note's place, and comes to its
/// text from the last of them: here round to the right, though its arrow is on the left. Its arrowhead
/// points along the piece it is on. As a curve it runs through the same points, piece by piece, into
/// the same landing, with the same arrowhead. The text stays where it is.
#[test]
fn a_leader_runs_through_its_bends_straight_or_as_a_curve() {
    let half = width("ROUND", TEXT_MM) / 2.0 + GAP_MM;
    let landing = LANDING_PER_LINE_WIDTH * LINE_MM;
    let (place, tip) = ([20.0, 10.0], Vec2::new(-20.0, -30.0));
    let plain = note(place, None);
    let without = drawn(&plain, "ROUND", Some(tip));
    let bends = vec![[-40.0, 30.0], [40.0, 25.0]];
    let bent = |shape| drawn(&running(&plain, &[LeaderRun { bends: bends.clone(), shape }]), "ROUND", Some(tip));
    let straight = bent(LeaderShape::Straight);
    let want = [tip, Vec2::new(-20.0, 40.0), Vec2::new(60.0, 35.0), Vec2::new(20.0 + half + landing, 10.0), Vec2::new(20.0 + half, 10.0)];
    let [(LineRole::Leader, line)] = &straight.layout.lines[..] else { panic!("one leader: {:?}", straight.layout) };
    assert!(line.len() == want.len() && line.iter().zip(want).all(|(a, b)| a.dist(b) < 1e-9), "{line:?} != {want:?}");
    // Straight down from the bend over the tip, where without it the arrow pointed down to the left.
    assert_eq!(straight.layout.arrows, [(tip, Vec2::new(0.0, -1.0))]);
    assert!(without.layout.arrows[0].1.x < -0.4, "{:?}", without.layout.arrows);
    let curved = bent(LeaderShape::Curve);
    assert_eq!((&curved.layout.lines, &curved.layout.arrows), (&straight.layout.lines, &straight.layout.arrows));
    let texts = |on: &OnPaper| runs(&on.group).into_iter().cloned().collect::<Vec<_>>();
    assert_eq!([texts(&straight), texts(&curved)], [texts(&without), texts(&without)]);
    let paths = [&straight, &curved]
        .map(|on| on.group.items.iter().find_map(|item| if let Item::Stroke { path, .. } = item { Some(path.clone()) } else { None }).unwrap());
    assert!(paths[0].iter().all(|seg| matches!(seg, cad_values::Seg2::Line { .. })), "{:?}", paths[0]);
    let cubics = paths[1].iter().filter(|seg| matches!(seg, cad_values::Seg2::Cubic { .. })).count();
    assert_eq!((cubics, paths[1].len()), (3, 4), "a curve to each point, then the landing: {:?}", paths[1]);
    for pair in paths[1].windows(2) {
        assert!((pair[0].end_tangent() - pair[1].start_tangent()).len() < 1e-9, "a corner: {pair:?}");
    }
    // What its grips are given: the bends where they are, and each piece, with the number a bend
    // added there takes. Drawn again for other bends it is what the note draws once it saves them.
    for on in [&straight, &curved] {
        let [leader] = &on.layout.leaders[..] else { panic!("one leader: {:?}", on.layout) };
        assert_eq!((leader.leader, leader.tip, leader.bends().collect::<Vec<_>>()), (0, tip, want[1..3].to_vec()));
        assert_eq!(leader.pieces.iter().map(|(bend, _)| *bend).collect::<Vec<_>>(), [0, 1, 2]);
        let again = LeaderRun { bends: vec![[-35.0, 5.0]], shape: LeaderShape::Curve };
        let saved = drawn(&running(&plain, std::slice::from_ref(&again)), "ROUND", Some(tip));
        let lines = saved.group.items.iter().filter(|item| !matches!(item, Item::Text(_))).cloned().collect::<Vec<_>>();
        assert_eq!(leader.drawn_as(&again), Some(lines));
    }
    // So is one that ends at a landing another draws: it shows none of its own.
    let tips = [tip, Vec2::new(-30.0, -20.0)];
    let two = |leaders: &[LeaderRun]| {
        note_group(&running(&plain, leaders), "ROUND", &numbered(&tips), LINE_MM, EndStyle::default(), &PaperFonts::new("", "en", true))
    };
    let again = LeaderRun { bends: vec![[-35.0, 5.0]], shape: LeaderShape::Straight };
    let saved = two(&[LeaderRun::default(), again.clone()]);
    let [first, second] = &saved.layout.lines[..] else { panic!("two leaders: {:?}", saved.layout) };
    assert_eq!((first.1.len(), second.1.len()), (3, 3), "the first with the landing, the second with its bend: {:?}", saved.layout.lines);
    let shown = two(&[]).layout.leaders[1].drawn_as(&again).unwrap();
    assert_eq!(leader_points(tips[1], &shown), second.1);
    let middle = straight.layout.leaders[0].pieces[1].1.mid();
    assert!(middle.dist(Vec2::new(20.0, 37.5)) < 1e-9, "{middle:?}");
    // A bend added on a piece, as near as the band allows, goes between the two its piece runs between.
    let on = &straight.layout.leaders[0];
    let added = |x: f64, y: f64| on.bend_at(Vec2::new(x, y), 1.0).map(|(bend, _)| bend);
    assert_eq!([added(-20.0, 0.0), added(20.0, 38.2), added(20.0, 39.0), added(61.0, 10.0)], [Some(0), Some(1), None, None]);
    // 0.7 mm above the second piece, which falls by 5 mm over 80 mm.
    let off = 0.7 * 80.0 / (80.0f64 * 80.0 + 5.0 * 5.0).sqrt();
    assert!(on.bend_at(Vec2::new(20.0, 38.2), 1.0).is_some_and(|(_, far)| (far - off).abs() < 1e-9));
}

/// A run belongs to its leader's number, not to its place among those found: with the anchor's lost, the
/// branch keeps its own bend. A bend on the arrow's tip, or nearer to it than the arrowhead is long,
/// is passed by, and so is one on the bend before it: the leader is drawn without them, never lost.
#[test]
fn a_bend_in_the_way_is_passed_by_and_a_lost_leader_takes_only_its_own() {
    let far = Vec2::new(-60.0, -30.0);
    let bend = LeaderRun { bends: vec![[-30.0, 20.0]], shape: LeaderShape::Straight };
    let on = |leaders: &[LeaderRun], tips: &[Tip]| {
        note_group(&running(&note([0.0, 0.0], None), leaders), "ROUND", tips, LINE_MM, EndStyle::default(), &PaperFonts::new("", "en", true))
    };
    let branch = on(&[LeaderRun::default(), bend.clone()], &[Tip { leader: 1, at: far }]);
    assert_eq!(branch.layout.lines[0].1[1], Vec2::new(-30.0, 20.0));
    let anchor = on(&[LeaderRun::default(), bend.clone()], &[Tip { leader: 0, at: far }]);
    assert_eq!(anchor.layout.lines[0].1.len(), 3, "straight to its landing: {:?}", anchor.layout.lines);
    let good = [-30.0, 20.0];
    for (bends, drawn_to) in
        [(vec![[-60.0, -30.0], good], 1), (vec![[-59.0, -29.5], good], 1), (vec![[-59.0, -29.5], [-60.0, -29.0], good], 2), (vec![good, good], 0)]
    {
        for shape in [LeaderShape::Straight, LeaderShape::Curve] {
            let on = on(&[LeaderRun { bends: bends.clone(), shape }], &[Tip { leader: 0, at: far }]);
            assert_eq!((&on.layout.lines, on.why.as_deref()), (&branch.layout.lines, None), "{bends:?} {shape:?}");
            // A bend added on a piece goes next to the bend it is drawn to, never before one passed by.
            let numbers = on.layout.leaders[0].pieces.iter().map(|(bend, _)| *bend).collect::<Vec<_>>();
            assert_eq!(numbers, [drawn_to, bends.len()], "{bends:?} {shape:?}");
        }
    }
}

/// With its last bend passed by, a leader comes to its text from the points that are left. The text's right
/// end is at x = 11 here, and a landing there would start 5 further out. The bend is past that, within the
/// arrowhead of an arrow short of it: from the arrow there is no landing, and the leader is the one it is
/// without the bend.
#[test]
fn a_leader_whose_last_bend_is_passed_by_comes_to_its_text_from_what_is_left() {
    let place = [11.0 - GAP_MM - width("ROUND", TEXT_MM) / 2.0, 0.0];
    let plain = note(place, None);
    let starts = 11.0 + LANDING_PER_LINE_WIDTH * LINE_MM;
    let (tip, bend) = (Vec2::new(starts - 1.0, 30.0), Vec2::new(starts + 1.0, 30.0));
    let without = drawn(&plain, "ROUND", Some(tip));
    let [(LineRole::Leader, line)] = &without.layout.lines[..] else { panic!("one leader: {:?}", without.layout) };
    assert!(line.len() == 2 && line[0] == tip && line[1].dist(Vec2::new(11.0, 0.0)) < 1e-9, "straight to its text: {line:?}");
    let bends = vec![[bend.x - place[0], bend.y - place[1]]];
    for shape in [LeaderShape::Straight, LeaderShape::Curve] {
        let run = |bends: &[[f64; 2]]| drawn(&running(&plain, &[LeaderRun { bends: bends.to_vec(), shape }]), "ROUND", Some(tip));
        let (bent, none) = (run(&bends), run(&[]));
        assert_eq!((&bent.group, &bent.layout.lines), (&none.group, &without.layout.lines), "{shape:?}");
    }
}

/// A note's layout is its group's. Each leader's points are those it draws, the landing's end
/// included, from the arrowhead's tip where its line starts at the arrowhead's base; each arrow is at
/// its leader's tip, pointing there from the next point. Its text's box is as wide as the text
/// measures and as tall as its lines, a descender included, round its place, and starts where its
/// text starts. A text that isn't set has no box.
#[test]
fn a_notes_layout_is_its_groups() {
    let tips = [Vec2::new(-40.0, -30.0), Vec2::new(-50.0, 10.0), Vec2::new(60.0, 25.0)];
    let on = note_group(&note([0.0, 0.0], None), "ROUND", &numbered(&tips), LINE_MM, EndStyle::default(), &PaperFonts::new("", "en", true));
    let (lines, _) = leaders_of(&on.group);
    assert!(on.layout.lines.len() == 3 && on.layout.lines.iter().all(|(role, _)| *role == LineRole::Leader), "{:?}", on.layout);
    for (((_, leader), line), tip) in on.layout.lines.iter().zip(&lines).zip(tips) {
        assert!(leader[0] == tip && leader[1..] == line[1..], "{leader:?} {line:?}");
    }
    let arrows: Vec<(Vec2, Vec2)> = on.layout.lines.iter().map(|(_, leader)| (leader[0], (leader[0] - leader[1]).normalized().unwrap())).collect();
    assert_eq!(on.layout.arrows, arrows);

    let fonts = PaperFonts::new("", "en", true);
    let two = note_group(&note([20.0, 10.0], None), "ROUND\nedge", &[], LINE_MM, EndStyle::default(), &fonts);
    let text = Text::set(Some("ROUND\nedge"), TEXT_MM, &fonts, &TextStyle::default());
    assert!(text.half.y > TEXT_MM, "two lines and a descender: {:?}", text.half);
    let [[a, b, c, d]] = two.layout.text_boxes[..] else { panic!("one box: {:?}", two.layout) };
    assert!(close(b.x - a.x, 2.0 * text.half.x) && close(d.y - a.y, 2.0 * text.half.y) && c == Vec2::new(b.x, d.y), "{a:?} {b:?} {c:?} {d:?}");
    assert!(close((a.x + b.x) / 2.0, 20.0) && close((a.y + d.y) / 2.0, 10.0), "{a:?} {d:?}");
    assert!(close(runs(&two.group)[0].origin.x, a.x));
    assert!(drawn(&note([0.0, 0.0], None), "", None).layout.text_boxes.is_empty());
}

/// Hostile places and tips never panic: each is a group, with or without its leader.
#[test]
fn hostile_places_never_panic() {
    let odd = [f64::NAN, f64::INFINITY, -f64::INFINITY, 1e300, -1e300, 0.0, f64::MIN_POSITIVE];
    for x in odd {
        for y in odd {
            for align in [HAlign::Left, HAlign::Centre, HAlign::Right] {
                let on = drawn(&Note { align: Some(align), ..note([x, y], Some(x.abs())) }, "ROUND\nTWO", Some(Vec2::new(x, y)));
                assert_eq!(on.group.kind, ObjectKind::Note);
                for shape in [LeaderShape::Straight, LeaderShape::Curve] {
                    let run = LeaderRun { bends: vec![[x, y], [y, x], [5.0, x]], shape };
                    let on = drawn(&running(&note([0.0, 0.0], None), &[run]), "ROUND", Some(Vec2::new(y, 40.0)));
                    assert_eq!(on.group.kind, ObjectKind::Note);
                }
            }
        }
    }
    let empty = drawn(&note([0.0, 0.0], None), "", Some(Vec2::new(-50.0, 0.0)));
    assert!(runs(&empty.group).is_empty());
    let many: Vec<Vec2> = odd.iter().flat_map(|x| odd.map(|y| Vec2::new(*x, y))).collect();
    assert_eq!(drawn(&note([0.0, 0.0], None), "ROUND", None).group.kind, ObjectKind::Note);
    let all = note_group(&note([0.0, 0.0], None), "ROUND", &numbered(&many), LINE_MM, EndStyle::default(), &PaperFonts::new("", "en", true));
    assert_eq!(all.group.kind, ObjectKind::Note);
}

/// A hole table as one note: `lines` lines, each "H<i> X<x> Y<y> DIA 1 THRU".
fn hole_table(lines: usize) -> String {
    (0..lines).map(|i| format!("H{} X{} Y{} DIA 1 THRU", i + 1, 2 + 2 * (i % 20), 2 + 2 * (i / 20))).collect::<Vec<_>>().join("\n")
}

/// A long note is drawn, every line of it (B22): fifty lines, 1,078 characters, past a sketch text's
/// 1,000, are fifty runs reading the fifty lines, with its leader, and nothing said against it.
#[test]
fn a_long_note_is_drawn_every_line() {
    let text = hole_table(50);
    assert!(text.chars().count() > solidcraft_sketch::MAX_TEXT_CHARS);
    let on = drawn(&note([20.0, 260.0], Some(1.0)), &text, Some(Vec2::new(-40.0, 0.0)));
    assert_eq!(on.why, None);
    let read: Vec<&str> = runs(&on.group).iter().map(|run| run.text.as_str()).collect();
    assert_eq!(read, text.split('\n').collect::<Vec<_>>());
    assert!(leader_of(&on.group).is_some());
}

/// A note whose text can't be set draws nothing, not even its leader, and says why: the scene leaves
/// it out rather than drawing a blank note (B22). Past what text on paper holds is one such text.
#[test]
fn a_note_whose_text_cant_be_set_draws_nothing_and_says_why() {
    let text = "A".repeat(solidcraft_sketch::MAX_PAPER_TEXT_CHARS + 1);
    let on = drawn(&note([20.0, 260.0], None), &text, Some(Vec2::new(-40.0, 0.0)));
    assert!(on.group.items.is_empty(), "{:?}", on.group.items.len());
    assert!(on.why.as_deref().is_some_and(|why| why.contains("a text on paper is at most 4096 characters")), "{:?}", on.why);
}

/// View label capital height follows the drawing standard: 5.0 mm for ISO (ISO 3098-2) and
/// 6.0 mm for ASME (ASME Y14.2-2014 Table 1).
#[test]
fn view_label_cap_height_follows_drafting_standard() {
    use solidcraft_geom::gdt::Standard;
    let fonts = PaperFonts::new("", "en", true);
    for (standard, want) in [(Standard::Iso1101_2017Iso5459_2024, 5.0), (Standard::AsmeY14_5_2018, 6.0)] {
        let cap = label_cap_mm(standard);
        assert!(close(cap, want), "{standard:?}: {cap}");
        let (on, _) = label_group(4, "VIEW A", cap, &fonts);
        let texts = runs(&on.group);
        assert_eq!(texts.len(), 1);
        let font = on.fonts.iter().find(|f| f.id == texts[0].font).unwrap();
        let measured = f64::from(font.metrics.cap_height) * texts[0].scale;
        assert!(close(measured, want), "{standard:?}: measured {measured}, want {want}");
    }
}

/// The heights of `group`'s lines, top first, each with where its first run starts and how far its
/// runs reach.
fn lines_of(group: &Group) -> Vec<(f64, f64, f64)> {
    let mut lines: Vec<(f64, f64, f64)> = Vec::new();
    for run in runs(group) {
        let (start, end) = (run.origin.x, run.origin.x + run.reach());
        match lines.iter_mut().find(|line| close(line.0, run.origin.y)) {
            Some(line) => (line.1, line.2) = (line.1.min(start), line.2.max(end)),
            None => lines.push((run.origin.y, start, end)),
        }
    }
    lines.sort_by(|a, b| b.0.total_cmp(&a.0));
    lines
}

/// A note with a wrap width breaks its lines between words to stand within it, each starting at its
/// place for left, and its box is no wider than the width; without one, the same words stand on one
/// line. Its own line breaks stay, and a word wider than the width stands on a line of its own
/// (#25829).
#[test]
fn a_note_wraps_its_lines_to_its_width() {
    let words = "BREAK ALL SHARP EDGES AND REMOVE BURRS";
    let first = "BREAK ALL SHARP";
    let wrap = width(first, TEXT_MM) + 0.5;
    assert!(width(words, TEXT_MM) > 2.0 * wrap);
    let one = drawn(&aligned([100.0, 60.0], HAlign::Left), words, None);
    assert_eq!(lines_of(&one.group).len(), 1);
    let wrapped = Note { wrap_mm: Some(wrap), ..aligned([100.0, 60.0], HAlign::Left) };
    let on = drawn(&wrapped, words, None);
    assert_eq!(on.why, None);
    let lines = lines_of(&on.group);
    assert!(lines.len() >= 3, "{lines:?}");
    for (_, start, end) in &lines {
        assert!(close(*start, 100.0), "{lines:?}");
        assert!(end - start <= wrap + 1e-9, "{lines:?} wraps to {wrap}");
    }
    assert!(close(lines[0].2 - lines[0].1, width(first, TEXT_MM)), "{lines:?}: the first line is {first:?}");
    let [corner, far, ..] = on.layout.text_boxes[0][..] else { panic!("{:?}", on.layout) };
    assert!((far - corner).length() <= wrap + 1e-9, "{:?}", on.layout);
    // A line break stays a line break, and a word wider than the width stands alone.
    let narrow = Note { wrap_mm: Some(width("SHARP", TEXT_MM) + 0.5), ..aligned([100.0, 60.0], HAlign::Left) };
    let lines = lines_of(&drawn(&narrow, "A\nDEBURRED EDGES", None).group);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines[1].2 - lines[1].1 > width("SHARP", TEXT_MM) + 0.5, "{lines:?}: DEBURRED stands alone");
}

/// `a` and `b` are one point.
fn same(a: Vec2, b: Vec2) -> bool {
    a.dist(b) < 1e-9
}

/// A turned note is the level one turned about its place: its runs, its box and its two lines, for
/// every alignment, wrapped or not, by quarter turns and by others (#34834).
#[test]
fn a_turned_note_is_the_level_one_turned_about_its_place() {
    let at = Vec2::new(100.0, 60.0);
    for (align, wrap_mm) in [(HAlign::Left, None), (HAlign::Centre, Some(40.0)), (HAlign::Right, None)] {
        let level = Note { wrap_mm, ..aligned([at.x, at.y], align) };
        let text = "BREAK ALL SHARP EDGES\nAND DEBURR";
        let flat = drawn(&level, text, None);
        for degrees in [30.0, 90.0, 180.0, 270.0, 312.5] {
            let radians = f64::to_radians(degrees);
            let (x, y) = (Vec2::from_angle(radians), Vec2::from_angle(radians).perp());
            let turned = |p: Vec2| at + x * (p.x - at.x) + y * (p.y - at.y);
            let on = drawn(&Note { rotation: degrees, ..level.clone() }, text, None);
            assert_eq!(on.why, None);
            let (was, is) = (runs(&flat.group), runs(&on.group));
            assert!(was.len() >= 2 && was.len() == is.len(), "{align:?}, {degrees}");
            for (was, is) in was.iter().zip(is) {
                assert!(same(turned(was.origin), is.origin), "{align:?}, {degrees}: {:?} {:?}", was.origin, is.origin);
                assert!(same(Vec2::from_angle(is.angle), x), "{align:?}, {degrees}: runs along {}", is.angle);
            }
            for (was, is) in flat.layout.text_boxes[0].iter().zip(on.layout.text_boxes[0]) {
                assert!(same(turned(*was), is), "{align:?}, {degrees}");
            }
        }
    }
}

/// A turned note's leader is the level one's too, turned: with the tip turned about the place, every
/// point of the line, its landing's included, turns with it, whichever side it comes from, and the
/// landing ends in line with the text a gap from its box.
#[test]
fn a_turned_notes_leader_lands_along_its_text() {
    let at = Vec2::new(100.0, 60.0);
    let level = aligned([at.x, at.y], HAlign::Centre);
    let half = width("ROUND", TEXT_MM) / 2.0;
    // From its left, its right and from above it, where the leader has no landing.
    for tip in [Vec2::new(60.0, 35.0), Vec2::new(150.0, 75.0), Vec2::new(102.0, 90.0)] {
        let (flat, _) = leader_of(&drawn(&level, "ROUND", Some(tip)).group).unwrap();
        for degrees in [45.0, 90.0, 200.0] {
            let x = Vec2::from_angle(f64::to_radians(degrees));
            let turned = |p: Vec2| at + x * (p.x - at.x) + x.perp() * (p.y - at.y);
            let on = drawn(&Note { rotation: degrees, ..level.clone() }, "ROUND", Some(turned(tip)));
            let (line, end) = leader_of(&on.group).unwrap();
            assert!(same(end, turned(tip)), "{tip:?}, {degrees}: points at {end:?}");
            assert_eq!(line.len(), flat.len(), "{tip:?}, {degrees}: {line:?}");
            for (was, is) in flat.iter().zip(&line) {
                assert!(same(turned(*was), *is), "{tip:?}, {degrees}: {is:?} for {:?}", turned(*was));
            }
            let last = *line.last().unwrap() - at;
            assert!((last.length() - half - GAP_MM).abs() < 1e-9 && last.cross(x).abs() < 1e-9, "{tip:?}, {degrees}: {last:?}");
        }
    }
}

/// A turned note's leader runs through its bends as the level one's does, turned: with its tip and its
/// bends turned about the place, every point turns with them, straight or as a curve, into a landing along
/// the text. The pieces its grips lie on leave that landing out, and drawn again for other bends it is
/// what the note draws once it saves them.
#[test]
fn a_turned_notes_leader_runs_through_its_bends_and_lands_along_its_text() {
    let at = Vec2::new(100.0, 60.0);
    let level = aligned([at.x, at.y], HAlign::Centre);
    let strokes = |on: &OnPaper| on.group.items.iter().filter(|item| !matches!(item, Item::Text(_))).cloned().collect::<Vec<_>>();
    // From its last bend it comes to its text from the left, the right, and from above without a landing.
    for (bends, pieces) in [([[-60.0, 30.0], [-40.0, -5.0]], 3), ([[-20.0, 40.0], [45.0, 12.0]], 3), ([[-30.0, 30.0], [2.0, 25.0]], 3)] {
        let tip = Vec2::new(30.0, 40.0);
        for shape in [LeaderShape::Straight, LeaderShape::Curve] {
            let flat = drawn(&running(&level, &[LeaderRun { bends: bends.to_vec(), shape }]), "ROUND", Some(tip));
            for degrees in [45.0, 90.0, 200.0] {
                let x = Vec2::from_angle(f64::to_radians(degrees));
                let about = |p: Vec2| x * p.x + x.perp() * p.y;
                let turned = |p: Vec2| at + about(p - at);
                let run = |bends: &[[f64; 2]]| LeaderRun { bends: bends.iter().map(|b| about(Vec2::from(*b))).map(|b| [b.x, b.y]).collect(), shape };
                let note = Note { rotation: degrees, ..level.clone() };
                let on = drawn(&running(&note, &[run(&bends)]), "ROUND", Some(turned(tip)));
                let (was, is) = (&flat.layout.lines[0].1, &on.layout.lines[0].1);
                assert_eq!(was.len(), is.len(), "{bends:?}, {shape:?}, {degrees}: {is:?}");
                assert!(was.iter().zip(is).all(|(was, is)| same(turned(*was), *is)), "{bends:?}, {shape:?}, {degrees}: {is:?}");
                let path = |on: &OnPaper| {
                    on.group.items.iter().find_map(|item| if let Item::Stroke { path, .. } = item { Some(path.clone()) } else { None }).unwrap()
                };
                assert!(path(&flat).iter().zip(path(&on)).all(|(was, is)| same(turned(was.mid()), is.mid())), "{bends:?}, {shape:?}, {degrees}");
                let [leader] = &on.layout.leaders[..] else { panic!("one leader: {:?}", on.layout) };
                assert_eq!(leader.pieces.len(), pieces, "{bends:?}, {shape:?}, {degrees}: {:?}", leader.pieces);
                let again = run(&[[-35.0, 5.0]]);
                let saved = drawn(&running(&note, std::slice::from_ref(&again)), "ROUND", Some(turned(tip)));
                assert_eq!(leader.drawn_as(&again), Some(strokes(&saved)), "{bends:?}, {shape:?}, {degrees}");
            }
        }
    }
}

/// The upright box round a turned note, which tells whether it runs off the paper: at a quarter turn
/// the text's length stands up the sheet.
#[test]
fn a_turned_notes_box_holds_its_text() {
    let fonts = PaperFonts::new("", "en", true);
    let long = width("ROUND", TEXT_MM);
    let up = text_box(&Note { rotation: 90.0, ..aligned([100.0, 60.0], HAlign::Left) }, "ROUND", &fonts).unwrap();
    assert!(close(up.min.y, 60.0) && close(up.max.y, 60.0 + long), "{up:?}");
    assert!(close(up.min.x, 100.0 - TEXT_MM / 2.0) && close(up.max.x, 100.0 + TEXT_MM / 2.0), "{up:?}");
}

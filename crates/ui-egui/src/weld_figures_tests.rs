use super::*;
use crate::weld_panel::{WeldPanelState, WeldType};
use egui::{Context, RawInput, Rect};

fn paint(ctx: &Context, tokens: &Tokens, figure: SizeFigure, state: &FigureState, width: f32) -> (Rect, Vec<egui::epaint::ClippedShape>) {
    crate::i18n::install();
    let mut allocated = Rect::NOTHING;
    let mut output = ctx.run_ui(RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 500.))), ..Default::default() }, |ui| {
        // Leave room around the allocation so a label cannot pass by being screen-clipped.
        ui.add_space(20.);
        let response = paint_size_figure(ui, tokens, figure, state, width);
        assert_eq!(response.response.sense, Sense::hover());
        allocated = response.response.rect;
    });
    output.textures_delta.clear();
    (allocated, output.shapes)
}

fn labels(shapes: &[egui::epaint::ClippedShape]) -> Vec<String> {
    shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Text(text) => Some(text.galley.job.text.clone()),
            _ => None,
        })
        .collect()
}

/// Every corner of the parts and the welds drawn (their fills and outlines, not the dimension
/// lines), to a tenth of a point: two sketches with the same corners show the same weld.
fn corners(shapes: &[egui::epaint::ClippedShape]) -> Vec<(i32, i32)> {
    let mut all: Vec<Pos2> = Vec::new();
    for shape in shapes {
        match &shape.shape {
            Shape::Mesh(mesh) => all.extend(mesh.vertices.iter().map(|v| v.pos)),
            Shape::Path(path) => all.extend(path.points.iter().copied()),
            _ => {}
        }
    }
    all.into_iter().map(|p| ((p.x * 10.).round() as i32, (p.y * 10.).round() as i32)).collect()
}

fn figure_of(weld_type: WeldType) -> SizeFigure {
    match weld_type {
        WeldType::Fillet => SizeFigure::Fillet,
        WeldType::Butt => SizeFigure::Groove,
        WeldType::Edge => SizeFigure::Edge,
        WeldType::Plug => SizeFigure::Plug,
        WeldType::Spot => SizeFigure::Spot,
        WeldType::Seam => SizeFigure::Seam,
        WeldType::Stud => SizeFigure::Stud,
        WeldType::Surfacing | WeldType::Interface => SizeFigure::Overlay,
        WeldType::Tack => SizeFigure::Tack,
    }
}

/// The panel as it opens for a type.
fn panel(weld_type: WeldType) -> WeldPanelState {
    let mut panel = WeldPanelState::default();
    panel.pick_type(weld_type);
    panel
}

/// The sketch of the panel's weld: it stays inside its place, paints the same twice, and
/// dimensions exactly the sizes the panel has a box for, each with an italic letter.
fn check(panel: &WeldPanelState) -> Vec<(i32, i32)> {
    let figure = figure_of(panel.weld_type);
    let state = from_panel(panel);
    let mut shown: Vec<String> = state.shown.iter().map(|letter| (*letter).to_owned()).collect();
    // a floating groove's width and gap have their boxes under its own sizes, not in the list
    if panel.floating && panel.weld_type == WeldType::Butt {
        shown.extend(["W".to_owned(), "b".to_owned()]);
    }
    shown.sort();
    let mut drawn_corners = Vec::new();
    for tokens in [Tokens::light(), Tokens::dark()] {
        for width in [164., 352.] {
            let ctx = Context::default();
            let (rect, first) = paint(&ctx, &tokens, figure, &state, width);
            let (second_rect, second) = paint(&ctx, &tokens, figure, &state, width);
            assert_eq!(rect, second_rect);
            assert!((rect.size() - vec2(width, width * 120. / 176.)).length() < 0.51);
            assert!(!first.is_empty(), "{figure:?}");
            assert_eq!(first.len(), second.len(), "deterministic {figure:?}");
            let bounds = rect.expand(4. * width / 176.);
            for shape in &first {
                let drawn = shape.shape.visual_bounding_rect();
                if drawn.is_positive() {
                    assert!(bounds.contains_rect(drawn), "{figure:?}, width={width}: {drawn:?} outside {bounds:?}");
                    assert!(shape.clip_rect.contains_rect(drawn), "the test must observe the whole figure");
                }
                if let Shape::Text(text) = &shape.shape {
                    assert!(text.galley.job.sections.iter().all(|section| section.format.italics));
                    assert!(text.galley.job.sections.iter().all(|section| section.format.font_id.family == egui::FontFamily::Monospace));
                }
            }
            let mut letters = labels(&first);
            letters.sort();
            assert_eq!(letters, shown, "{figure:?}: the sizes with a box, and no others, are dimensioned");
            drawn_corners = corners(&first);
            // Bounds above inspect shapes; also exercise the actual tessellator.
            let primitives = ctx.tessellate(first, 1.);
            assert!(!primitives.is_empty());
            for primitive in primitives {
                if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                    assert!(mesh.is_valid());
                    assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
                }
            }
        }
    }
    drawn_corners
}

#[test]
fn every_type_opens_with_a_sketch_of_its_sizes() {
    // (a contact surface weld has no size, so no sketch)
    for info in crate::weld_panel::TYPES.iter().filter(|info| info.weld_type != WeldType::Interface) {
        check(&panel(info.weld_type));
    }
}

#[test]
fn fillet_sketch_follows_how_it_is_sized() {
    let throat = panel(WeldType::Fillet);
    assert_eq!(from_panel(&throat).shown.into_iter().collect::<Vec<_>>(), ["a"]);
    let by_leg = WeldPanelState { size_by_leg: true, ..panel(WeldType::Fillet) };
    assert_eq!(from_panel(&by_leg).shown.into_iter().collect::<Vec<_>>(), ["z"]);
    let mut legs = WeldPanelState { unequal_legs: true, ..panel(WeldType::Fillet) };
    legs.size.z1 = "3".into();
    legs.size.z2 = "6".into();
    assert_eq!(from_panel(&legs).shown.into_iter().collect::<Vec<_>>(), ["z1", "z2"]);
    let equal = check(&throat);
    assert_eq!(equal, check(&by_leg), "an equal fillet is one shape, sized by a or by z");
    assert_ne!(equal, check(&legs), "unequal legs are drawn in their proportion");
    // a leg left empty is drawn as the equal leg
    let one_leg = WeldPanelState { unequal_legs: true, ..panel(WeldType::Fillet) };
    let state = from_panel(&one_leg);
    assert_eq!(state.values.get("z1"), state.values.get("z2"));
    assert!(state.values.contains_key("z1"));
    check(&one_leg);
}

#[test]
fn fillet_sketch_shows_its_face_side_and_depth() {
    let plain = check(&panel(WeldType::Fillet));
    for face in [Face::Convex, Face::Concave] {
        let curved = WeldPanelState { face, ..panel(WeldType::Fillet) };
        assert!(from_panel(&curved).shown.contains("h"));
        assert_ne!(plain, check(&curved), "{face:?}");
    }
    assert!(!from_panel(&panel(WeldType::Fillet)).shown.contains("h"), "a straight face has no height to give");
    let other = WeldPanelState { side: 1, ..panel(WeldType::Fillet) };
    assert_ne!(plain, check(&other), "the other side is the standing part's other corner");
    let both = WeldPanelState { both_sides: true, ..panel(WeldType::Fillet) };
    assert!(check(&both).len() > plain.len(), "both sides: a second bead");
    // the penetration depth has its box under Advanced: dimensioned while that is open
    let deep = WeldPanelState { advanced_open: true, ..panel(WeldType::Fillet) };
    assert!(from_panel(&deep).shown.contains("s"));
    assert_ne!(plain, check(&deep));
}

#[test]
fn every_groove_shape_has_its_own_sketch() {
    let grooves = solidcraft_engine::doc::weld::ALL_GROOVES;
    let drawn: Vec<_> = (0..grooves.len()).map(|groove| check(&WeldPanelState { groove, ..panel(WeldType::Butt) })).collect();
    // on a sketch (T79) with its thickness dimensioned
    for (groove, name) in grooves.iter().enumerate() {
        let floating = WeldPanelState { groove, floating: true, ..panel(WeldType::Butt) };
        assert!(from_panel(&floating).shown.contains("t"), "{name}");
        check(&floating);
    }
    for (first, a) in drawn.iter().enumerate() {
        for (second, b) in drawn.iter().enumerate().skip(first + 1) {
            assert_ne!(a, b, "{} and {} are drawn alike", grooves[first], grooves[second]);
        }
    }
}

#[test]
fn groove_sketch_shows_depth_cap_root_and_sides() {
    let plain = check(&panel(WeldType::Butt));
    let partial = WeldPanelState { partial_penetration: true, ..panel(WeldType::Butt) };
    assert!(from_panel(&partial).shown.contains("s"));
    assert_ne!(plain, check(&partial));
    let blended = WeldPanelState { face: Face::Convex, blend_toes: true, ..panel(WeldType::Butt) };
    let shown = from_panel(&blended).shown;
    assert!(shown.contains("h") && shown.contains("o"), "{shown:?}");
    let convex = WeldPanelState { face: Face::Convex, ..panel(WeldType::Butt) };
    assert!(!from_panel(&convex).shown.contains("o"));
    assert_ne!(check(&convex), check(&blended), "blended toes run out over the plates");
    assert_ne!(plain, check(&WeldPanelState { face: Face::Concave, ..panel(WeldType::Butt) }));
    assert_ne!(plain, check(&WeldPanelState { side: 1, ..panel(WeldType::Butt) }), "the other side is the plates' other face");
    assert_ne!(plain, check(&WeldPanelState { both_sides: true, ..panel(WeldType::Butt) }), "both sides: a run from each face");
    // melt-through and backing run (no backing strip is offered: 8a)
    for root in 1..3 {
        assert_ne!(plain, check(&WeldPanelState { root, ..panel(WeldType::Butt) }), "root {root}");
    }
}

#[test]
fn surfacing_sketch_is_one_layer_or_rows() {
    // separate rows by default (pg2 group 5); one smooth layer when turned off
    assert!(panel(WeldType::Surfacing).surfacing_rows);
    let layer = WeldPanelState { surfacing_rows: false, ..panel(WeldType::Surfacing) };
    // the thickness and the number of layers
    assert_eq!(from_panel(&layer).shown.into_iter().collect::<Vec<_>>(), ["n", "t"]);
    // rounded with nothing chosen; square and run out are drawn so (W873)
    let [square, run_out] = [0, 1].map(|i| check(&WeldPanelState { smooth_edges: Some(i), ..layer.clone() }));
    assert!(square != run_out && square != check(&layer) && run_out != check(&layer));
    let mut rows = panel(WeldType::Surfacing);
    rows.size.w = "6".into();
    assert_eq!(from_panel(&rows).shown.into_iter().collect::<Vec<_>>(), ["n", "o", "t", "w"]);
    assert_ne!(check(&layer), check(&rows));
    // rows that lap further over each other lie closer together
    let lapped = WeldPanelState { overlap: "4".into(), ..rows.clone() };
    assert_ne!(check(&rows), check(&lapped));
}

#[test]
fn tack_sketch_dimensions_its_mode() {
    for (tack_mode, letters) in [(0, vec!["e", "l"]), (1, vec!["l", "n"]), (2, vec!["l"])] {
        let tack = WeldPanelState { tack_mode, ..panel(WeldType::Tack) };
        assert_eq!(from_panel(&tack).shown.into_iter().collect::<Vec<_>>(), letters, "mode {tack_mode}");
        check(&tack);
    }
}

/// pg2 task 6: a seam read as a stake weld (a skin over a web) has its own sketch, with the depth
/// into the web.
#[test]
fn a_stake_weld_has_its_own_sketch_and_its_depth() {
    let seam = panel(WeldType::Seam);
    let mut stake = panel(WeldType::Seam);
    stake.stake = true;
    assert_eq!(stake.size_letters(), ["w", "s"]);
    assert_ne!(check(&seam), check(&stake), "a stake is drawn across the skin and the web");
}

/// B18: a butt weld on a touching mitre asks for its toes' width and draws the corner, not two
/// plates; Standard and Flat have no size to give.
#[test]
fn a_touching_mitre_has_its_own_sketch_and_its_toe_width() {
    let groove = WeldPanelState { face: Face::Convex, ..panel(WeldType::Butt) };
    let convex = WeldPanelState { mitre_joint: true, ..groove.clone() };
    assert_eq!(convex.size_letters(), ["h", "w"]);
    let blended = WeldPanelState { blend_toes: true, ..convex.clone() };
    assert_eq!(blended.size_letters(), ["h", "w", "o"]);
    let mark = WeldPanelState { face: Face::Flat, ..convex.clone() };
    assert!(mark.size_letters().is_empty(), "a flush mark has no size");
    assert_ne!(check(&groove), check(&convex), "the corner, not two plates");
    check(&blended);
    check(&mark);
    // an edge weld there is the same bead (B4-U5, U7), its flush mark as wide as asked
    let edge = WeldPanelState { mitre_joint: true, face: Face::Convex, ..panel(WeldType::Edge) };
    // (with the thickness of its weld metal, the number on its symbol: W639)
    assert_eq!(edge.size_letters(), ["w", "h", "s"]);
    assert_eq!(check(&edge), check(&convex), "the butt's sketch");
    let blended = WeldPanelState { blend_toes: true, ..edge.clone() };
    assert_eq!(blended.size_letters(), ["w", "h", "o", "s"]);
    check(&blended);
    let mark = WeldPanelState { face: Face::Flat, ..edge };
    assert_eq!(mark.size_letters(), ["w", "s"]);
    check(&mark);
}

#[test]
fn plug_and_stud_sketches_follow_what_has_a_box() {
    assert!(from_panel(&panel(WeldType::Plug)).shown.is_empty(), "a plug's size comes from its hole");
    for face in [Face::Convex, Face::Concave] {
        let curved = WeldPanelState { face, ..panel(WeldType::Plug) };
        assert_eq!(from_panel(&curved).shown.into_iter().collect::<Vec<_>>(), ["h"]);
        check(&curved);
    }
    let picked = WeldPanelState { stud_picked: true, ..panel(WeldType::Stud) };
    assert!(from_panel(&picked).shown.is_empty(), "a picked stud has its own size");
    check(&picked);
}

#[test]
fn each_stud_process_has_its_own_collar_in_the_sketch() {
    let drawn = |process: &str| {
        let state = from_panel(&WeldPanelState { process: process.into(), ..panel(WeldType::Stud) });
        corners(&paint(&Context::default(), &Tokens::light(), SizeFigure::Stud, &state, 176.).1)
    };
    let [arc, short, tip] = ["78", "784", "786"].map(drawn);
    assert!(arc != short && short != tip && arc != tip);
}

#[test]
fn the_size_being_typed_is_drawn_stronger() {
    let state = from_panel(&panel(WeldType::Fillet));
    let strong = FigureState { highlight: Some("a"), ..state.clone() };
    let ctx = Context::default();
    let tokens = Tokens::light();
    let (_, plain) = paint(&ctx, &tokens, SizeFigure::Fillet, &state, 176.);
    let (_, lit) = paint(&ctx, &tokens, SizeFigure::Fillet, &strong, 176.);
    // the letter's chip is one shape more, and the letters are the same
    assert_eq!(lit.len(), plain.len() + 1);
    assert_eq!(labels(&lit), labels(&plain));
}

#[test]
fn a_click_on_a_letter_asks_for_its_box() {
    crate::i18n::install();
    let ctx = Context::default();
    let tokens = Tokens::light();
    let state = from_panel(&panel(WeldType::Fillet));
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(600., 500.));
    let mut focus = None;
    let run = |events: Vec<egui::Event>, focus: &mut Option<&'static str>| {
        let mut output = ctx.run_ui(RawInput { screen_rect: Some(screen), events, ..Default::default() }, |ui| {
            ui.add_space(20.);
            if let Some(letter) = paint_size_figure(ui, &tokens, SizeFigure::Fillet, &state, 176.).focus {
                *focus = Some(letter);
            }
        });
        output.textures_delta.clear();
    };
    run(Vec::new(), &mut focus);
    let at = solidcraft_ui_registry::rect_of("weld:dimension:a").expect("the throat's letter is a click target").center();
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    run(vec![egui::Event::PointerMoved(at)], &mut focus);
    run(vec![button(true)], &mut focus);
    run(vec![button(false)], &mut focus);
    assert_eq!(focus, Some("a"));
}

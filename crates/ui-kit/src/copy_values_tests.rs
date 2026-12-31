use super::*;
use crate::test_support as harness;
use solidcraft_ui_registry as registry;

/// One frame with the cell in a card `width` wide; what it copied.
fn frame(ctx: &egui::Context, values: &Values, width: f32, events: Vec<egui::Event>) -> (Vec<String>, bool) {
    registry::clear_handles();
    let mut reported = false;
    let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 600.0));
    let output = harness::raw_frame(ctx, egui::RawInput { screen_rect: Some(screen), events, focused: true, ..Default::default() }, |ui| {
        ui.set_width(width);
        reported = copy_values(ui, values, "Center of mass");
    });
    let commands = output.platform_output.commands.iter();
    let copied = commands.filter_map(|c| if let egui::OutputCommand::CopyText(text) = c { Some(text.clone()) } else { None }).collect();
    (copied, reported)
}

fn at(handle: &str) -> egui::Pos2 {
    registry::handle_at(handle).unwrap_or_else(|| panic!("no {handle}"))
}

fn click(ctx: &egui::Context, values: &Values, at: egui::Pos2) -> Vec<String> {
    let mut copied = frame(ctx, values, 300.0, harness::pointer(at, true)).0;
    let (more, reported) = frame(ctx, values, 300.0, harness::pointer(at, false));
    assert_eq!(reported, !more.is_empty());
    copied.extend(more);
    copied
}

fn point(numbers: [&str; 3]) -> Values {
    let names = ["Center of mass X", "Center of mass Y", "Center of mass Z"];
    let [x, y, z] = [0, 1, 2].map(|i| (numbers[i], names[i]));
    let values = Values::default().text("(").number(x.0, "mm", x.1).text(", ").number(y.0, "mm", y.1).text(", ").number(z.0, "mm", z.1);
    values.text(") mm")
}

/// Two equal numbers and a negative one: each copies itself, the brackets and the unit the lot.
#[test]
fn each_number_copies_alone_and_the_rest_of_the_cell_copies_all() {
    let ctx = harness::context();
    let values = point(["4.056", "-4.056", "4.056"]);
    frame(&ctx, &values, 300.0, vec![]);
    let targets = ["Center of mass X: 4.056 mm", "Center of mass Y: -4.056 mm", "Center of mass Z: 4.056 mm"];
    let places = targets.map(|t| at(&format!("dialog:value:{t}")));
    assert!(places[0].x < places[1].x && places[1].x < places[2].x, "{places:?}");
    for (place, want) in places.into_iter().zip(["4.056 mm", "-4.056 mm", "4.056 mm"]) {
        assert_eq!(click(&ctx, &values, place), [want]);
    }
    assert_eq!(click(&ctx, &values, pos2(280.0, places[0].y)), ["(4.056, -4.056, 4.056) mm"], "beside the numbers");
}

/// The press belongs to the number: let go somewhere else it copies nothing, on any of them.
#[test]
fn a_press_that_moves_copies_nothing() {
    let ctx = harness::context();
    let values = point(["1.5", "2.5", "3.5"]);
    frame(&ctx, &values, 300.0, vec![]);
    let [x, y] = ["X: 1.5", "Y: 2.5"].map(|n| at(&format!("dialog:value:Center of mass {n} mm")));
    for (to, want) in [(y, 0), (x + vec2(0.0, 40.0), 0), (x + vec2(2.0, 1.0), 1)] {
        let mut copied = frame(&ctx, &values, 300.0, harness::pointer(x, true)).0;
        copied.extend(frame(&ctx, &values, 300.0, vec![egui::Event::PointerMoved(to)]).0);
        copied.extend(frame(&ctx, &values, 300.0, harness::pointer(to, false)).0);
        assert_eq!(copied.len(), want, "released at {to:?}: {copied:?}");
    }
}

/// Every target shows what it copies: the cell's tooltip has an identity of its own, not one of
/// the numbers' (egui stops a debug build on two widgets with one id).
#[test]
fn each_target_has_its_tooltip() {
    let ctx = harness::context();
    ctx.all_styles_mut(|s| {
        s.interaction.tooltip_delay = 0.0;
        s.interaction.show_tooltips_only_when_still = false;
    });
    let values = point(["1.5", "2.5", "3.5"]);
    frame(&ctx, &values, 300.0, vec![]);
    let y = at("dialog:value:Center of mass Y: 2.5 mm");
    for place in [pos2(280.0, y.y), y] {
        frame(&ctx, &values, 300.0, vec![egui::Event::PointerMoved(place)]);
        frame(&ctx, &values, 300.0, vec![]);
        frame(&ctx, &values, 300.0, vec![]);
        let over = |l: &egui::LayerId| l.order == egui::Order::Tooltip;
        assert!(ctx.memory(|m| m.layer_ids().any(|l| over(&l) && m.areas().is_visible(&l))), "no tooltip at {place:?}");
    }
}

/// Tab walks the cell, then its numbers; Enter copies the one with the focus.
#[test]
fn the_keyboard_reaches_every_number() {
    let ctx = harness::context();
    let values = point(["1.5", "2.5", "3.5"]);
    frame(&ctx, &values, 300.0, vec![]);
    let mut copied = Vec::new();
    for _ in 0..4 {
        frame(&ctx, &values, 300.0, harness::key(egui::Key::Tab));
        frame(&ctx, &values, 300.0, vec![]);
        copied.extend(frame(&ctx, &values, 300.0, harness::key(egui::Key::Enter)).0);
    }
    assert_eq!(copied, ["(1.5, 2.5, 3.5) mm", "1.5 mm", "2.5 mm", "3.5 mm"]);
}

/// The menu of a number: with its unit, alone, alone with a decimal comma, and the whole text.
#[test]
fn a_number_is_copied_without_its_unit_from_the_menu() {
    let values = point(["1.5", "-2.5", "3"]);
    for (target, row, want) in [
        ("dialog:value:Center of mass Y: -2.5 mm", 0, "-2.5 mm"),
        ("dialog:value:Center of mass Y: -2.5 mm", 1, "-2.5"),
        ("dialog:value:Center of mass Y: -2.5 mm", 2, "-2,5"),
        ("dialog:value:Center of mass Y: -2.5 mm", 3, "(1.5, -2.5, 3) mm"),
        // No decimals, so no other way to write it.
        ("dialog:value:Center of mass Z: 3 mm", 2, "(1.5, -2.5, 3) mm"),
        // The cell's own menu has every number, also one the cell cuts off.
        ("dialog:cell:(1.5, -2.5, 3) mm", 3, "3 mm"),
    ] {
        let ctx = harness::context();
        frame(&ctx, &values, 300.0, vec![]);
        // The cell's middle is one of its numbers: ask at its far end.
        let place = if target.starts_with("dialog:cell") { pos2(280.0, at(target).y) } else { at(target) };
        let button =
            |pressed| egui::Event::PointerButton { pos: place, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() };
        frame(&ctx, &values, 300.0, vec![egui::Event::PointerMoved(place), button(true)]);
        frame(&ctx, &values, 300.0, vec![button(false)]);
        frame(&ctx, &values, 300.0, vec![]);
        let menus = registry::handles("menu:copy_value_0").into_iter().filter(|(name, _)| name == "menu:copy_value_0").count();
        assert_eq!(menus, 1, "{target}: one menu, not the cell's too");
        let place = at(&format!("menu:copy_value_{row}"));
        assert_eq!(click(&ctx, &values, place), [want], "{target}, row {row}");
        frame(&ctx, &values, 300.0, vec![]);
        frame(&ctx, &values, 300.0, vec![]);
        assert!(registry::handles("menu:copy_value_").is_empty(), "{target}: the menu is closed");
    }
}

/// What does not fit has no target under the ellipsis; the whole cell still copies all of it.
#[test]
fn a_narrow_cell_offers_the_numbers_it_shows() {
    let ctx = harness::context();
    let values = point(["1000.125", "2000.125", "3000.125"]);
    frame(&ctx, &values, 110.0, vec![]);
    frame(&ctx, &values, 110.0, vec![]);
    assert!(registry::handle_at("dialog:value:Center of mass X: 1000.125 mm").is_some());
    assert!(registry::handle_at("dialog:value:Center of mass Z: 3000.125 mm").is_none());
}

/// A reading that is not there is no number: it has no target and no row in the menu.
#[test]
fn a_missing_reading_is_not_offered() {
    let values = point(["1.5", "—", "NaN"]);
    assert_eq!(values.as_str(), "(1.5, —, NaN) mm");
    assert_eq!(values.targets().iter().map(Number::with_unit).collect::<Vec<_>>(), ["1.5 mm"]);
    let alone = Values::default().number("12.5", "g", "Mass").text(" g");
    assert!(alone.targets().is_empty(), "one number is the whole cell");
    assert_eq!(Values::default().number("90", "°", "Angle").numbers[0].with_unit(), "90°");
}

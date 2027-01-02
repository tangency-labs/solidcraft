use crate::test_support::*;
use crate::*;

use egui::Ui;
use solidcraft_ui_registry as registry;

#[test]
fn text_pair_stacks_named_endpoints_and_keeps_keyboard_focus_across_resize() {
    registry::isolated(|| {
        let ctx = context();
        let mut start = String::new();
        let mut end = String::new();
        let names = std::cell::Cell::new(["Segment 2 start", "Segment 2 end"]);
        let mut draw = |width: f32, events| {
            let mut bounds = egui::Rect::NOTHING;
            let output = raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                scope(ui, |ui| {
                    ui.set_width(width);
                    bounds = ui.max_rect();
                    text_pair(ui, "Range", [&mut start, &mut end], ["From", "To"], names.get(), ["0", "1"]);
                })
            });
            let rects = names.get().map(|name| registry::rect_of(&format!("dialog:widget:{name}")).unwrap());
            for rect in rects {
                assert!(rect.is_positive() && bounds.contains_rect(rect), "{rect:?} outside {bounds:?}");
            }
            (rects, output)
        };
        let (wide, _) = draw(198.0, vec![]);
        assert_eq!(wide[0].top(), wide[1].top());
        assert!(wide[0].right() < wide[1].left());
        draw(198.0, pointer(wide[0].center(), true));
        draw(198.0, pointer(wide[0].center(), false));
        let first = ctx.memory(|m| m.focused()).unwrap();
        names.set(["Segment 1 start", "Segment 1 end"]);
        let (compact, output) = draw(180.0, vec![egui::Event::Text("0.25".into())]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(first));
        assert!(compact[0].bottom() <= compact[1].top());
        assert_eq!(compact[0].left(), compact[1].left());
        for caption in ["From", "To"] {
            let mut shown = false;
            for clipped in &output.shapes {
                each_shape(&clipped.shape, &mut |shape| {
                    if let egui::Shape::Text(t) = shape
                        && t.galley.text() == solidcraft_ui_text::tr_label(caption)
                    {
                        shown |= clipped.clip_rect.contains_rect(t.galley.rect.translate(t.pos.to_vec2()));
                    }
                });
            }
            assert!(shown, "missing visible endpoint caption {caption}");
        }
        draw(180.0, pointer(compact[1].center(), true));
        draw(180.0, pointer(compact[1].center(), false));
        let second = ctx.memory(|m| m.focused()).unwrap();
        assert_ne!(first, second);
        draw(198.0, vec![egui::Event::Text("0.75".into())]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(second));
        assert_eq!((start.as_str(), end.as_str()), ("0.25", "0.75"));
    });
}

#[test]
fn table_cell_borders_are_single_inside_rings_for_hover_focus_and_errors() {
    for dark in [false, true] {
        let t = solidcraft_theme::Tokens::themed(dark, solidcraft_theme::ColorVision::default());
        let _tokens = solidcraft_theme::scoped_tokens(t);
        for (focused, invalid) in [(false, false), (true, false), (true, true)] {
            let ctx = context();
            let id = egui::Id::unique("single_cell_ring");
            let mut value = "10 mm".to_owned();
            let rect = std::cell::Cell::new(egui::Rect::NOTHING);
            let mut draw = |ui: &mut Ui| {
                ui.set_width(280.0);
                scope(ui, |ui| {
                    rect.set(cell_editor(ui, id, &mut value, "", invalid).rect);
                });
            };
            raw_frame(&ctx, egui::RawInput::default(), &mut draw);
            if focused {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            let output =
                raw_frame(&ctx, egui::RawInput { events: vec![egui::Event::PointerMoved(rect.get().center())], ..Default::default() }, &mut draw);
            let mut rings = Vec::new();
            for s in &output.shapes {
                each_shape(&s.shape, &mut |shape| {
                    if let egui::Shape::Rect(r) = shape
                        && r.stroke.width > 0.0
                    {
                        rings.push(r.clone());
                    }
                });
            }
            assert_eq!(rings.len(), 1, "dark {dark}, focus {focused}, invalid {invalid}: {rings:?}");
            assert_eq!(rings[0].rect, rect.get());
            assert_eq!(rings[0].stroke_kind, egui::StrokeKind::Inside);
            assert_eq!(rings[0].corner_radius, egui::CornerRadius::same(t.control_radius));
            assert_eq!(rings[0].stroke.width, if focused && !invalid { 1.5 } else { 1.0 });
            assert_eq!(
                rings[0].stroke.color,
                if invalid {
                    t.form_error
                } else if focused {
                    crate::selection_ink(&t)
                } else {
                    t.control_border.lerp_to_gamma(t.form_dim, 0.35)
                }
            );
        }
    }
}

#[test]
fn wide_cell_editor_has_one_inside_ring_around_the_editor_and_note() {
    let t = solidcraft_theme::Tokens::get();
    for invalid in [false, true] {
        let ctx = context();
        let id = egui::Id::unique("wide_ring");
        let mut value = "a long expression that wraps over the neighbouring cells".to_owned();
        ctx.memory_mut(|m| m.request_focus(id));
        let mut last = egui::FullOutput::default();
        for _ in 0..4 {
            last = raw_frame(&ctx, egui::RawInput::default(), |ui| {
                scope(ui, |ui| {
                    ui.set_width(100.0);
                    wide_cell_editor(ui, id, &mut value, "", invalid, 460.0, ("Live value", false));
                });
            });
        }
        let mut rings = Vec::new();
        for s in &last.shapes {
            each_shape(&s.shape, &mut |shape| {
                if let egui::Shape::Rect(r) = shape
                    && r.stroke.width > 0.0
                {
                    assert!(s.clip_rect.contains_rect(r.rect));
                    rings.push(r.clone());
                }
            });
        }
        assert_eq!(rings.len(), 1, "invalid {invalid}: {rings:?}");
        assert_eq!(rings[0].stroke_kind, egui::StrokeKind::Inside);
        assert_eq!(rings[0].corner_radius, egui::CornerRadius::same(t.control_radius));
        assert_eq!(rings[0].stroke.width, if invalid { 1.0 } else { 1.5 });
        assert!(rings[0].rect.width() > 300.0);
        assert!(text_shapes(&last).any(|text| text.galley.job.text == "Live value" && rings[0].rect.contains(text.pos)));
    }
}

/// #30991: a translucent error fill lets its background through, so error text is measured over the
/// dialog body in a cell and over the popup's `control_fill` in the larger editor. The built-in
/// themes' error fills are opaque; an imported theme's need not be.
///
/// The fill is red at alpha 51 of 255, a fifth:
/// - over the white dialog body (255, 0.8 * 255, 0.8 * 255) = (255, 204, 204), of luminance
///   0.2126 + 0.7874 * 0.6038 = 0.6881;
/// - over the black popup (0.2 * 255, 0, 0) = (51, 0, 0), of luminance 0.2126 * 0.0331 = 0.0070.
///
/// The error red (128, 0, 0), of luminance 0.2126 * 0.2159 = 0.0459, reads in the cell at
/// 0.7381 / 0.0959 = 7.70:1 but in the popup only at 0.0959 / 0.0570 = 1.68:1. There it moves
/// toward the white ink in steps of 1/64: step 26 is (180, 104, 104), of luminance 0.2060 and at
/// 0.2560 / 0.0570 = 4.49:1; step 27 is (182, 108, 108), of luminance 0.2175 and at
/// 0.2675 / 0.0570 = 4.69:1, the first to reach 4.5:1.
#[test]
fn cell_editor_error_text_reads_over_the_background_its_fill_is_painted_on() {
    use egui::Color32;
    let t = solidcraft_theme::Tokens {
        form_ink: Color32::WHITE,
        form_error: Color32::from_rgb(128, 0, 0),
        form_error_fill: Color32::from_rgba_unmultiplied(255, 0, 0, 51),
        dialog_body: Color32::WHITE,
        control_fill: Color32::BLACK,
        ..solidcraft_theme::Tokens::light()
    };
    let _tokens = solidcraft_theme::scoped_panel_tokens(t);
    let ratio = |ink, ground| solidcraft_theme::contrast_ratio(ink, solidcraft_theme::composite(t.form_error_fill, ground));
    assert!((ratio(t.form_error, t.control_fill) - 1.68).abs() < 0.01, "the red alone does not read in the popup");
    for (wide, ground, ink, contrast) in [(false, t.dialog_body, t.form_error, 7.70), (true, t.control_fill, Color32::from_rgb(182, 108, 108), 4.69)]
    {
        let ctx = context();
        let id = egui::Id::unique("error_ink");
        let mut value = "a long expression that wraps over the neighbouring cells".to_owned();
        ctx.memory_mut(|m| m.request_focus(id));
        let mut last = egui::FullOutput::default();
        for _ in 0..4 {
            last = raw_frame(&ctx, egui::RawInput::default(), |ui| {
                scope(ui, |ui| {
                    ui.set_width(100.0);
                    if wide {
                        wide_cell_editor(ui, id, &mut value, "", true, 460.0, ("", false));
                    } else {
                        cell_editor(ui, id, &mut value, "", true);
                    }
                });
            });
        }
        let inks: Vec<_> =
            text_shapes(&last).filter(|text| text.galley.job.text == value).map(|text| text.galley.job.sections[0].format.color).collect();
        assert_eq!(inks, [ink], "wide {wide}");
        assert!((ratio(ink, ground) - contrast).abs() < 0.01, "wide {wide}: {:.2}", ratio(ink, ground));
    }
}

/// #30991: an error value in a table and the error note in the larger editor have no box of their
/// own, so they are measured on the dialog body and on the popup's `control_fill`.
///
/// In Nord's colours the red (191, 97, 106), of luminance 0.2067, moves toward the ink
/// (236, 239, 244) in steps of 1/64 until it reads at 4.5:1:
/// - on the dialog body (46, 52, 64), of luminance 0.0341, the red is at 0.2567 / 0.0841 = 3.05:1;
///   step 18 is (204, 137, 145), of luminance 0.3277 and at 0.3777 / 0.0841 = 4.49:1; step 19 is
///   (204, 139, 147), of luminance 0.3341 and at 0.3841 / 0.0841 = 4.57:1;
/// - on the popup (59, 66, 82), of luminance 0.0544, the red is at 0.2567 / 0.1044 = 2.46:1;
///   step 28 is (211, 159, 166), of luminance 0.4140 and at 0.4640 / 0.1044 = 4.45:1; step 29 is
///   (211, 161, 169), of luminance 0.4220 and at 0.4720 / 0.1044 = 4.52:1.
#[test]
fn error_values_and_the_larger_editors_error_note_read_without_a_box() {
    use egui::Color32;
    let t = solidcraft_theme::Tokens {
        form_ink: Color32::from_rgb(236, 239, 244),
        form_error: Color32::from_rgb(191, 97, 106),
        dialog_body: Color32::from_rgb(46, 52, 64),
        control_fill: Color32::from_rgb(59, 66, 82),
        ..solidcraft_theme::Tokens::dark()
    };
    let _tokens = solidcraft_theme::scoped_panel_tokens(t);
    let ctx = context();
    let id = egui::Id::unique("error_note");
    let mut value = "a long expression that wraps over the neighbouring cells".to_owned();
    ctx.memory_mut(|m| m.request_focus(id));
    let mut last = egui::FullOutput::default();
    for _ in 0..4 {
        last = raw_frame(&ctx, egui::RawInput::default(), |ui| {
            scope(ui, |ui| {
                ui.set_width(100.0);
                wide_cell_editor(ui, id, &mut value, "", true, 460.0, ("Error note", true));
                text(ui, "Error value", Text::Value("error_value", true));
            });
        });
    }
    for (shown, ground, ink, before, after) in [
        ("Error value", t.dialog_body, Color32::from_rgb(204, 139, 147), 3.05, 4.57),
        ("Error note", t.control_fill, Color32::from_rgb(211, 161, 169), 2.46, 4.52),
    ] {
        let inks: Vec<_> =
            text_shapes(&last).filter(|text| text.galley.job.text == shown).map(|text| text.galley.job.sections[0].format.color).collect();
        assert_eq!(inks, [ink], "{shown}");
        for (ink, contrast) in [(t.form_error, before), (ink, after)] {
            let ratio = solidcraft_theme::contrast_ratio(ink, ground);
            assert!((ratio - contrast).abs() < 0.01, "{shown}: {ink:?} is {ratio:.2}");
        }
    }
}

#[test]
fn combo_backing_zero_preserves_stock_shapes_and_semantics() {
    let fixture = |stock: bool| {
        let ctx = crate::test_support::context();
        let mut id = egui::Id::NULL;
        let mut semantics = String::new();
        let mut output = egui::FullOutput::default();
        for pass in 0..4 {
            if pass > 0 {
                egui::Popup::open_id(&ctx, id.with("popup"));
            }
            output = crate::test_support::raw_frame(&ctx, egui::RawInput::default(), |ui| {
                let salt = egui::IdSalt::new("stock combo");
                let widget = ui.make_persistent_id(salt);
                let combo = egui::ComboBox::from_id_salt("stock combo").selected_text("One");
                let mut body = |ui: &mut Ui| {
                    let response = ui.button("Two");
                    semantics = format!("{:?}", (ui.scope_id(), ui.max_rect(), ui.clip_rect(), response.id, response.rect));
                };
                let response = if stock { combo.show_ui(ui, &mut body) } else { container::show_combo(ui, widget, combo, &mut body) };
                id = response.response.id;
                assert_eq!(widget, id);
                semantics.push_str(&format!("{:?}", (id, response.response.rect, response.inner)));
            });
        }
        let mut shapes = Vec::new();
        for clipped in &output.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| shapes.push(format!("{:?} {shape:?}", clipped.clip_rect)));
        }
        (semantics, shapes)
    };
    assert_eq!(fixture(true), fixture(false), "zero adds no shapes or slots and keeps native IDs, geometry and clip");
}

#[test]
fn every_text_input_centres_its_galley_for_mono_and_proportional_fonts() {
    for case in ["expression", "plain", "cell", "invalid", "library", "placement", "password", "multiline", "area", "message", "search"] {
        let ctx = crate::test_support::context();
        let mut value = "Centred".to_owned();
        let mut rect = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(280.0);
            scope(ui, |ui| {
                let id = ui.scope_id().with(case);
                rect = match case {
                    "expression" | "plain" => super::editor(ui, &mut value, "", case == "expression").2.rect,
                    "search" => search_field(ui, id, &mut value, "Search").rect,
                    "cell" | "invalid" => cell_editor(ui, id, &mut value, "", case == "invalid").rect,
                    "library" => library_cell(ui, id, &mut value, "", |_| {}).rect,
                    "placement" => placement_field(ui, id, &mut value, "").rect,
                    "password" => password_field(ui, id, &mut value, "").rect,
                    "multiline" => multiline_text_field(ui, "Text", id, &mut value).rect,
                    "area" => text_area(ui, "Text", id, &mut value, 3, 100).rect,
                    _ => message_field(ui, id, &mut value, "").rect,
                };
            });
        });
        output.textures_delta.clear();
        let galley = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == value || (case == "password" && !text.galley.is_empty()) => Some(text),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{case}: missing text"));
        if galley.galley.rows.len() == 1 {
            // #23381: what must read centred in the frame is the capitals' ink, not the row box
            // around it: the font's capitals sit low in the row box (ascent exceeds cap height,
            // a descent hangs under the baseline), so the row box is placed high by the measured
            // offset and the ink lands in the middle. egui pixel-snaps glyph positions, so the
            // limit is the issue's: half a point, which is half a device pixel at this DPR.
            let ink = galley.pos.y + galley.galley.mesh_bounds.center().y;
            assert!(
                (ink - rect.center().y).abs() <= 0.5,
                "{case}: capital ink centre {ink} is {} pt off the field centre {}",
                ink - rect.center().y,
                rect.center().y
            );
        } else {
            let center = galley.pos.y + galley.galley.rect.center().y;
            assert!((center - rect.center().y).abs() < 0.01, "{case}: galley centre {center} differs from field {rect:?}");
        }
        if case == "search" {
            assert!(galley.pos.x >= rect.left() + solidcraft_theme::Tokens::get().space_24, "search text leaves room for its icon");
        }
        if case == "placement" {
            let font = egui::FontId::proportional(solidcraft_theme::Tokens::get().font_body);
            let native = ctx.fonts_mut(|fonts| fonts.row_height(&font))
                + ctx.style_of(egui::Theme::Light).spacing.extra_text_line_spacing
                + solidcraft_theme::Tokens::get().space_4;
            assert_eq!(rect.height(), native, "canvas editor retains its native hit target");
        } else if !matches!(case, "multiline" | "area" | "message") {
            assert_eq!(rect.height(), solidcraft_theme::Tokens::get().control_height, "{case}");
        }
    }
}

#[test]
fn tab_visits_expression_fields_in_row_order() {
    let ctx = crate::test_support::context();
    let mut first = "1".to_string();
    let mut second = String::new();
    let mut draw = |ui: &mut Ui| {
        row(ui, "First value", |ui| {
            field(ui, &mut first);
        });
        row(ui, "Second value", |ui| {
            field(ui, &mut second);
        });
    };
    frame(&ctx, vec![], &mut draw);
    let first_pos = registry::handle_at("dialog:First value").unwrap();
    frame(&ctx, pointer(first_pos, true), &mut draw);
    frame(&ctx, pointer(first_pos, false), &mut draw);
    frame(&ctx, key(egui::Key::Tab), &mut draw);
    frame(&ctx, vec![egui::Event::Text("2".to_string())], &mut draw);
    assert_eq!(first, "1");
    assert_eq!(second, "2");
}

struct UnitExpressions;

impl Expressions for UnitExpressions {
    fn is_literal(&self, text: &str) -> bool {
        self.parse_length_mm(text, 1.0).is_some()
    }

    fn is_unit(&self, unit: &str) -> bool {
        ["", "m", "mm", "mil", "in", "inch", "rad", "µm"].contains(&unit.trim())
    }

    fn unit_is_prefix(&self, unit: &str) -> bool {
        let unit = if unit == "μ" { "µ" } else { unit };
        !unit.is_empty() && ["m", "mm", "mil", "in", "inch", "rad", "µm"].iter().any(|name| *name != unit && name.starts_with(unit))
    }

    fn complete(&self, _: &mut Ui, _: &egui::Response, _: &mut String) -> bool {
        false
    }

    fn unit_scale(&self, _: &str) -> (f64, &'static str) {
        (1.0, "mm")
    }

    fn length_number(&self, mm: f64, _: &str, _: u8) -> String {
        mm.to_string()
    }

    fn parse_length_mm(&self, text: &str, _: f64) -> Option<f64> {
        if let Some(number) = text.strip_suffix("mm") {
            parse_number(number)
        } else if let Some(number) = text.strip_suffix('m') {
            parse_number(number).map(|n| n * 1000.0)
        } else {
            parse_number(text)
        }
    }
}

#[test]
fn numeric_fields_publish_ambiguous_units_after_pause_or_commit() {
    for kind in ["expression", "length", "bounded_length"] {
        for finish in ["completion", "pause", "enter", "blur"] {
            let ctx = context();
            install_expressions(&ctx, std::sync::Arc::new(UnitExpressions));
            let mut text = String::new();
            let mut number = 1.0;
            let mut draw = |time, events| {
                let mut result = None;
                let output = raw_frame(&ctx, egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
                    let (enter, response) = match kind {
                        "expression" => checked_field(ui, &mut text, "", false),
                        "length" => (false, length_field(ui, &mut number, "mm", 2)),
                        _ => (false, bounded_length_field(ui, &mut number, "mm", 2, 0.0..=5000.0, 0.5)),
                    };
                    result = Some((response.id, enter, numeric_preview_ready(ui.ctx())));
                });
                (if kind == "expression" { text.clone() } else { number.to_string() }, result.unwrap(), output)
            };
            let (_, (id, _, _), _) = draw(0.0, vec![]);
            ctx.memory_mut(|m| m.request_focus(id));
            draw(0.01, vec![]);
            select(&ctx, id, 0, usize::from(kind != "expression"));
            assert_eq!(draw(0.02, vec![egui::Event::Text("2".into())]).0, "2", "{kind}: a bare number is immediate");
            let (draft, (_, _, ready), output) = draw(0.03, vec![egui::Event::Text("m".into())]);
            assert_eq!(draft, if kind == "expression" { "2m" } else { "2000" }, "{kind}: keep the editing contract");
            assert!(!ready, "{kind}/{finish}: do not preview a unit prefix");
            assert!(text_shapes(&output).any(|s| s.galley.text() == "2m"), "{kind}: preserve the visible draft");
            assert!(!draw(0.1, vec![]).1.2, "{kind}: do not preview before the pause expires");
            let (time, events) = match finish {
                "completion" => (0.11, vec![egui::Event::Text("m".into())]),
                "pause" => (0.5, vec![]),
                "enter" => (0.11, key(egui::Key::Enter)),
                _ => {
                    ctx.memory_mut(|m| m.surrender_focus(id));
                    (0.11, vec![])
                }
            };
            let (draft, (_, enter, ready), _) = draw(time, events);
            let expected = if kind == "expression" {
                if finish == "completion" { "2mm" } else { "2m" }
            } else if finish == "completion" {
                "2"
            } else {
                "2000"
            };
            assert_eq!(draft, expected, "{kind}/{finish}");
            assert!(ready, "{kind}/{finish}: the preview is ready");
            assert_eq!(enter, kind == "expression" && finish == "enter");
        }
    }
}

#[test]
fn numeric_unit_prefix_parsing_preserves_complete_values_and_identifiers() {
    for text in ["2m", "2 m", "2mi", "2in", "2 i", "2r", "2 r", "2µ", "2 μ", "2e3m", "-2,5m", "pi m", "(2) m"] {
        assert!(crate::value_focus::pending_unit(&UnitExpressions, text), "{text}");
    }
    for text in ["", "2", "2mm", "2 mm", "2m ", "2inch", "2 rad", "width2m", "width_m", "r", "2 m + 1", "2 m)"] {
        assert!(!crate::value_focus::pending_unit(&UnitExpressions, text), "{text}");
    }
}

#[test]
fn numeric_preview_pause_restarts_after_each_edit() {
    let ctx = context();
    install_expressions(&ctx, std::sync::Arc::new(UnitExpressions));
    let mut value = "2m".to_owned();
    let mut draw = |time, typed: &str| {
        let mut result = None;
        let events = if typed.is_empty() { vec![] } else { vec![egui::Event::Text(typed.into())] };
        raw_frame(&ctx, egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
            let ready_before = numeric_preview_ready(ui.ctx());
            let response = checked_field(ui, &mut value, "", false).1;
            result = Some((response.id, numeric_preview_ready(ui.ctx()), ready_before));
        });
        result.unwrap()
    };
    let (id, _, _) = draw(0.0, "");
    ctx.memory_mut(|m| m.request_focus(id));
    assert!(draw(0.005, "").1, "focusing an existing value does not delay its preview");
    select(&ctx, id, 0, 2);
    assert!(draw(0.01, "2").1, "a complete value is immediate");
    assert!(!draw(0.1, "m").1);
    let (_, after, before) = draw(0.45, "i");
    assert!(!before && !after, "a queued keystroke reaches the field before an expired timer previews its old text");
    let (_, after, before) = draw(0.6, "");
    assert!(!before && !after, "the second keystroke restarted the pause, including when preview runs before the fields draw");
    let (_, after, before) = draw(0.76, "");
    assert!(before && after);
}

/// (#34244 review) Two windows each keep a field's focus: the main window's field, holding a
/// complete value, is drawn again while `2m` waits in the dialog's own window. The wait stays, so
/// the preview does not take 2 m for the 2 mm being typed, and it ends at its own time.
#[test]
fn numeric_preview_waits_for_the_unit_typed_in_another_window() {
    let ctx = context();
    // Without this egui draws the window inside the main one, which has a single keyboard focus.
    ctx.set_embed_viewports(false);
    install_expressions(&ctx, std::sync::Arc::new(UnitExpressions));
    let (mut main, mut dialog) = ("25".to_owned(), String::new());
    let window = egui::ViewportId::from_hash_of("dialog");
    // The dialog's window is drawn inside the main window's pass, as its host draws it.
    let mut draw = |time: f64, typed: &str| {
        let typed: Vec<_> = (!typed.is_empty()).then(|| egui::Event::Text(typed.into())).into_iter().collect();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let viewports = std::iter::once((id, egui::ViewportInfo::default())).collect();
            let raw = egui::RawInput { viewport_id: id, viewports, time: Some(time), events: typed.clone(), ..Default::default() };
            ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
        });
        let mut result = None;
        // The platform lists the dialog's window while it is open.
        let mut raw = egui::RawInput { time: Some(time), ..Default::default() };
        raw.viewports.insert(window, egui::ViewportInfo::default());
        raw_frame(&ctx, raw, |ui| {
            let ctx = ui.ctx().clone();
            let in_window = ctx.show_viewport_immediate(window, egui::ViewportBuilder::default(), |ui, _| {
                assert_eq!(ui.ctx().viewport_id(), window, "drawn in its own window");
                let response = checked_field(ui, &mut dialog, "", false).1;
                response.request_focus();
                response.has_focus()
            });
            let response = checked_field(ui, &mut main, "", false).1;
            response.request_focus();
            result = Some((in_window && response.has_focus(), numeric_preview_ready(&ctx)));
        });
        (result.unwrap(), dialog.clone())
    };
    draw(0.0, "");
    assert!(draw(0.01, "").0.0, "each window's field has its window's keyboard");
    let ((_, ready), text) = draw(0.02, "2");
    assert_eq!((ready, text.as_str()), (true, "2"), "a complete value is immediate");
    let ((both, ready), text) = draw(0.03, "m");
    assert_eq!((both, ready, text.as_str()), (true, false, "2m"), "the main window's field does not end the wait");
    assert!(!draw(0.1, "").0.1, "nor in the frames after");
    assert!(draw(0.6, "").0.1, "the pause ends it");
}

/// (#34244 review) A unit typed in the main window while one in the dialog's window is unfinished: each
/// window's field holds the preview for itself. Finishing the main window's does not let the
/// dialog's `2m` go while `2mm` is being typed. Fails when both share one record: the main window's
/// replaced the dialog's, and took it along when it ended.
#[test]
fn numeric_preview_keeps_the_unfinished_unit_of_each_window() {
    let ctx = context();
    ctx.set_embed_viewports(false);
    install_expressions(&ctx, std::sync::Arc::new(UnitExpressions));
    let (mut main, mut dialog) = (String::new(), String::new());
    let window = egui::ViewportId::from_hash_of("dialog");
    let typed = |text: &str| -> Vec<egui::Event> { (!text.is_empty()).then(|| egui::Event::Text(text.into())).into_iter().collect() };
    let mut draw = |time: f64, in_main: &str, in_dialog: &str| {
        let events = typed(in_dialog);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let viewports = std::iter::once((id, egui::ViewportInfo::default())).collect();
            let raw = egui::RawInput { viewport_id: id, viewports, time: Some(time), events: events.clone(), ..Default::default() };
            ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
        });
        let mut ready = None;
        let mut raw = egui::RawInput { time: Some(time), events: typed(in_main), ..Default::default() };
        raw.viewports.insert(window, egui::ViewportInfo::default());
        raw_frame(&ctx, raw, |ui| {
            let ctx = ui.ctx().clone();
            ctx.show_viewport_immediate(window, egui::ViewportBuilder::default(), |ui, _| {
                checked_field(ui, &mut dialog, "", false).1.request_focus();
            });
            checked_field(ui, &mut main, "", false).1.request_focus();
            ready = Some(numeric_preview_ready(&ctx));
        });
        (ready.unwrap(), main.clone(), dialog.clone())
    };
    draw(0.0, "", "");
    draw(0.01, "", "");
    draw(0.02, "3", "2");
    assert_eq!(draw(0.03, "", "m"), (false, "3".into(), "2m".into()));
    assert!(!draw(0.04, "m", "").0, "both are unfinished");
    assert_eq!(draw(0.05, "m", ""), (false, "3mm".into(), "2m".into()), "the main window's is finished, the dialog's is not");
    assert!(!draw(0.06, "", "").0, "nor in the frame after");
    assert!(draw(0.07, "", "m").0, "2mm is complete");
}

/// (#34244 review) A slow frame: the main window's next pass comes long after the pause, and the
/// second `m` typed in the dialog's window is still queued there. While the platform lists that
/// window the preview waits for it, so the field reaches `2mm` first; a window it no longer lists
/// has closed and holds nothing up. Fails when elapsed time alone ends the wait: `2m` was taken.
#[test]
fn numeric_preview_waits_for_an_open_window_after_a_slow_frame() {
    for open in [true, false] {
        let ctx = context();
        ctx.set_embed_viewports(false);
        install_expressions(&ctx, std::sync::Arc::new(UnitExpressions));
        let mut dialog = String::new();
        let window = egui::ViewportId::from_hash_of("dialog");
        // Each pass asks for the preview before the dialog is drawn, as the app does.
        let mut draw = |time: f64, typed: &str| {
            let typed: Vec<_> = (!typed.is_empty()).then(|| egui::Event::Text(typed.into())).into_iter().collect();
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                let id = viewport.ids.this;
                let viewports = std::iter::once((id, egui::ViewportInfo::default())).collect();
                let raw = egui::RawInput { viewport_id: id, viewports, time: Some(time), events: typed.clone(), ..Default::default() };
                ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
            });
            let mut ready = None;
            let mut raw = egui::RawInput { time: Some(time), ..Default::default() };
            if open {
                raw.viewports.insert(window, egui::ViewportInfo::default());
            }
            raw_frame(&ctx, raw, |ui| {
                let ctx = ui.ctx().clone();
                ready = Some(numeric_preview_ready(&ctx));
                ctx.show_viewport_immediate(window, egui::ViewportBuilder::default(), |ui, _| {
                    checked_field(ui, &mut dialog, "", false).1.request_focus();
                });
            });
            (ready.unwrap(), dialog.clone())
        };
        draw(0.0, "");
        draw(0.01, "");
        draw(0.02, "2");
        assert_eq!(draw(0.03, "m").1, "2m");
        assert_eq!(draw(0.65, "m"), (!open, "2mm".to_owned()), "open {open}: the old text is let go only with its window gone");
        assert!(draw(0.66, "").0, "open {open}: 2mm is complete");
    }
}

/// #34244 review: a key typed in the field's window after its last pass, which came past the end of
/// the pause, holds the preview until that window reads it: `2m` is not let go with an `m` on its
/// way. Fails when the pass's time alone counts.
#[test]
fn numeric_preview_waits_for_typing_its_window_has_not_read() {
    use solidcraft_window_gpu::waiting::{Waiting, set_waiting};
    let ctx = context();
    ctx.set_embed_viewports(false);
    install_expressions(&ctx, std::sync::Arc::new(UnitExpressions));
    let mut dialog = String::new();
    let window = egui::ViewportId::from_hash_of("dialog");
    let mut draw = |time: f64, typed: &str| {
        let typed: Vec<_> = (!typed.is_empty()).then(|| egui::Event::Text(typed.into())).into_iter().collect();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            let viewports = std::iter::once((id, egui::ViewportInfo::default())).collect();
            let raw = egui::RawInput { viewport_id: id, viewports, time: Some(time), events: typed.clone(), ..Default::default() };
            ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui)).textures_delta.clear();
        });
        let mut ready = None;
        let mut raw = egui::RawInput { time: Some(time), ..Default::default() };
        raw.viewports.insert(window, egui::ViewportInfo::default());
        raw_frame(&ctx, raw, |ui| {
            let ctx = ui.ctx().clone();
            ready = Some(numeric_preview_ready(&ctx));
            ctx.show_viewport_immediate(window, egui::ViewportBuilder::default(), |ui, _| {
                checked_field(ui, &mut dialog, "", false).1.request_focus();
            });
        });
        ready.unwrap()
    };
    draw(0.0, "");
    draw(0.01, "");
    draw(0.02, "2");
    draw(0.03, "m");
    // The window's last pass is past the pause's end, and the next `m` comes after it.
    draw(0.65, "");
    set_waiting(&ctx, window, Waiting { typing: true, ..Default::default() });
    assert!(!draw(0.66, ""), "the typing is still to be read");
    set_waiting(&ctx, window, Waiting::default());
    assert!(draw(0.67, ""), "nothing waits");
}

#[test]
fn numeric_preview_enter_waits_for_a_queued_edit_in_the_same_frame() {
    let ctx = context();
    install_expressions(&ctx, std::sync::Arc::new(UnitExpressions));
    let mut value = "2m".to_owned();
    let mut draw = |time, events: Vec<egui::Event>| {
        let mut result = None;
        raw_frame(&ctx, egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
            let ready_before = numeric_preview_ready(ui.ctx());
            let response = checked_field(ui, &mut value, "", false).1;
            result = Some((response.id, ready_before));
        });
        result.unwrap()
    };
    let enter = || egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: Some(egui::Key::Enter),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let (id, _) = draw(0.0, vec![]);
    ctx.memory_mut(|m| m.request_focus(id));
    draw(0.005, vec![]);
    select(&ctx, id, 0, 2);
    draw(0.01, vec![egui::Event::Text("2".into())]);
    draw(0.1, vec![egui::Event::Text("m".into())]);
    let (_, before) = draw(0.12, vec![egui::Event::Text("m".into()), enter()]);
    assert!(!before, "Enter in the frame of the completing keystroke must not release the earlier `2m`");
    assert!(draw(0.13, vec![]).1, "after the Enter the finished value previews immediately");
}

#[test]
fn multiline_text_retains_focus_id_and_three_line_geometry() {
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("multiline_test");
    let mut value = "First\nSecond".to_string();
    let mut draw = |ui: &mut Ui| {
        multiline_text_field(ui, "Text", id, &mut value);
    };
    frame(&ctx, vec![], &mut draw);
    let row = registry::rect_of("dialog:row:Text").unwrap();
    assert_eq!(row.height(), 3.0 * solidcraft_theme::Tokens::get().control_height);
    let at = registry::handle_at("dialog:Text").unwrap();
    frame(&ctx, pointer(at, true), &mut draw);
    frame(&ctx, pointer(at, false), &mut draw);
    assert!(ctx.memory(|m| m.has_focus(id)));
}

/// The scroll area of a note's text took all the room there was, so the frame around the text box
/// was much wider than the box and covered the model and the browser (#39424).
#[test]
fn a_note_field_is_as_wide_as_asked_and_scrolls_a_long_note() {
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, RawInput, Rect, TouchPhase, vec2};

    const WIDTH: f32 = 240.0;
    const HEIGHT: f32 = 100.0;
    const MARGIN: f32 = 4.0;
    for text in ["", "Ream after plating", &"Ream after plating. ".repeat(60)] {
        let ctx = context();
        let id = egui::Id::unique("note_width");
        let mut value = text.to_string();
        let mut time = 0.0;
        let mut draw = |events| {
            time += 1.0 / 30.0;
            let (mut frame, mut field) = (Rect::NOTHING, Rect::NOTHING);
            raw_frame(&ctx, RawInput { time: Some(time), events, ..Default::default() }, |ui| {
                assert!(ui.available_width() > 2.0 * WIDTH, "there is room for a frame that is too wide");
                let shown = egui::Frame::NONE.inner_margin(MARGIN).show(ui, |ui| note_field(ui, id, &mut value, "", None, WIDTH, HEIGHT).0.rect);
                (frame, field) = (shown.response.rect, shown.inner);
            });
            (frame, field)
        };
        draw(vec![]);
        let (frame, field) = draw(vec![]);
        assert!((frame.width() - (WIDTH + 2.0 * MARGIN)).abs() < 0.5, "{} letters: the frame is {} wide", text.len(), frame.width());
        assert!(frame.height() <= HEIGHT + 2.0 * MARGIN + 0.5, "{frame:?}");
        if text.len() < 100 {
            assert!(frame.contains_rect(field), "a short note is in sight: {field:?} in {frame:?}");
            continue;
        }
        assert!(field.height() > HEIGHT, "the long note is taller than its box: {field:?}");
        let wheel = Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, -60.0),
            modifiers: Modifiers::NONE,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
        };
        draw(vec![Event::PointerMoved(frame.center())]);
        draw(vec![wheel]);
        let (still, scrolled) = draw(vec![]);
        assert_eq!(still, frame);
        assert!(scrolled.top() < field.top(), "the wheel scrolls the note inside its box: {scrolled:?}");
    }
}

#[test]
fn text_overflow_scrolls_without_moving_the_form_or_losing_keyboard_focus() {
    use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, RawInput, Rect, TouchPhase, vec2};

    for multiline in [false, true] {
        let ctx = context();
        // On macOS egui reads Ctrl as Emacs keys, which ignore End; pin the OS so every host checks scrolling.
        ctx.set_os(egui::os::OperatingSystem::Nix);
        let id = egui::Id::unique("text_overflow");
        let original = if multiline {
            (1..=20).map(|i| format!("Line {i:02}")).collect::<Vec<_>>().join("\n")
        } else {
            format!("Start {} End", "0123456789 ".repeat(12))
        };
        let mut value = original.clone();
        let mut time = 0.0;
        let mut draw = |events| {
            time += 1.0 / 30.0;
            let mut field = Rect::NOTHING;
            let mut next = Rect::NOTHING;
            let output = raw_frame(&ctx, RawInput { time: Some(time), events, ..Default::default() }, |ui| {
                let at = Rect::from_min_size(ui.cursor().min + vec2(600.0, 0.0), vec2(280.0, 300.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
                    scope(ui, |ui| {
                        if multiline {
                            field = multiline_text_field(ui, "Text", id, &mut value).rect;
                        } else {
                            row(ui, "Text", |ui| {
                                // Finish is drawn right-to-left to leave space for its picker.
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.add_space(row_height());
                                    scrollable_text_field(ui, &mut value, "");
                                });
                            });
                            field = registry::rect_of("dialog:widget:Text").unwrap();
                        }
                        row(ui, "Next", |_| {});
                        next = registry::rect_of("dialog:row:Next").unwrap();
                    })
                });
            });
            let text = text_shapes(&output).find(|text| text.galley.text() == original).unwrap();
            (field, next, text.pos, text.galley.rect.size())
        };
        let wheel = |delta| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta,
            modifiers: Modifiers::NONE,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
        };
        let (field, _, first, _) = draw(vec![]);
        assert!(first.x >= field.left() && first.x - field.left() < row_height(), "the first text starts at the left of the field");
        let at = field.center();
        draw(pointer(at, true));
        draw(pointer(at, false));
        let (field, next, start, _) = draw(vec![]);
        let axis = usize::from(multiline);
        assert_eq!(field.height(), row_height() * if multiline { 3.0 } else { 1.0 });
        assert!(next.top() >= field.bottom() && next.top() - field.bottom() < row_height(), "the next row follows the viewport, not the text");
        let (along, across) = if multiline { (vec2(0.0, -60.0), vec2(-60.0, 0.0)) } else { (vec2(-60.0, 0.0), vec2(0.0, -60.0)) };
        draw(vec![wheel(across)]);
        assert_eq!(draw(vec![]).2, start, "the other axis must not scroll the field");
        draw(vec![wheel(along)]);
        let (scrolled_field, scrolled_next, scrolled, _) = draw(vec![]);
        assert_eq!((scrolled_field, scrolled_next), (field, next));
        assert!(scrolled[axis] < start[axis], "wheel moves the text inside its fixed viewport, multiline={multiline}");

        let modifiers = if multiline { Modifiers::CTRL | Modifiers::COMMAND } else { Modifiers::NONE };
        let boundary = |key| vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }];
        draw(boundary(Key::End));
        for _ in 0..15 {
            draw(vec![]);
        }
        let (_, _, end, text_size) = draw(vec![]);
        assert!(end[axis] < scrolled[axis], "End scrolls to the caret, multiline={multiline}");
        let last = end[axis] + text_size[axis];
        assert!(last > field.min[axis] && last <= field.max[axis] + 1.0, "the end of the text is visible, multiline={multiline}");

        for (key, away, wanted) in [(Key::End, -along, end), (Key::Home, along, start)] {
            draw(boundary(key));
            draw(vec![wheel(away * 10.0)]);
            for _ in 0..15 {
                draw(vec![]);
            }
            let hidden = draw(vec![]).2;
            assert!((hidden[axis] - wanted[axis]).abs() > field.size()[axis]);
            draw(boundary(key));
            let revealed = draw(vec![]).2;
            assert!((revealed[axis] - wanted[axis]).abs() < row_height(), "{key:?} reveals the unchanged caret, multiline={multiline}");
        }
        assert_eq!(value, original, "scrolling and caret motion do not edit the text");
    }
}

#[test]
fn searchable_dropdown_filters_selects_and_accepts_custom_values() {
    for custom in [false, true] {
        let ctx = crate::test_support::context();
        let mut filter = if custom { "/fonts/face.ttf".into() } else { "tw".into() };
        let mut chosen = None;
        let options = [
            SearchOption { value: "one", label: "One", handle: Some("search:one") },
            SearchOption { value: "two", label: "Two", handle: Some("search:two") },
        ];
        let mut draw = |ui: &mut Ui| {
            row(ui, "Font", |ui| {
                if let Some(value) =
                    searchable_dropdown(ui, "search_test", "One", &mut filter, &options, custom.then_some("Use this font file"), None)
                {
                    chosen = Some(value);
                }
            });
        };
        frame(&ctx, vec![], &mut draw);
        let at = registry::handle_at("dialog:Font").unwrap();
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        frame(&ctx, vec![], &mut draw);
        assert!(registry::handle_at("dialog:Font search").is_some());
        assert!(registry::handle_at("search:one").is_none(), "filter hides unmatched entries");
        let pick = registry::handle_at(if custom { "dialog:Font file" } else { "search:two" }).unwrap();
        frame(&ctx, pointer(pick, true), &mut draw);
        frame(&ctx, pointer(pick, false), &mut draw);
        assert_eq!(chosen.as_deref(), Some(if custom { "/fonts/face.ttf" } else { "two" }));
    }
}

#[test]
fn searchable_dropdown_default_keys_keep_enter_and_close_on_escape_without_focus() {
    for kind in ["text", "custom", "icon", "fitting"] {
        for focused in [true, false] {
            let ctx = crate::test_support::context();
            let mut filter = "tw".to_owned();
            let picked = std::cell::RefCell::new(None);
            let widget = std::cell::Cell::new(egui::Id::NULL);
            let enter_reaches_host = std::cell::Cell::new(false);
            let options = [SearchOption { value: "two", label: "Two", handle: None }];
            let mut draw = |ui: &mut Ui| {
                row(ui, "Font", |ui| {
                    let id = if kind == "icon" { "icon_search_menu" } else { "default_keys" };
                    widget.set(ui.make_persistent_id(egui::IdSalt::new(id)));
                    let value = match kind {
                        "icon" => searchable_icon_dropdown(ui, "settings", "Two", &mut filter, &options),
                        "fitting" => searchable_dropdown_fitting(ui, id, "Two", &mut filter, &options, None, false),
                        _ => searchable_dropdown(ui, id, "Two", &mut filter, &options, (kind == "custom").then_some("Use typed value"), None),
                    };
                    if value.is_some() {
                        *picked.borrow_mut() = value;
                    }
                });
                enter_reaches_host.set(ui.input(|input| input.key_pressed(egui::Key::Enter)));
            };
            frame(&ctx, vec![], &mut draw);
            let at = registry::handle_at("dialog:Font").unwrap();
            frame(&ctx, pointer(at, true), &mut draw);
            frame(&ctx, pointer(at, false), &mut draw);
            frame(&ctx, vec![], &mut draw);
            frame(&ctx, key(egui::Key::ArrowDown), &mut draw);
            frame(&ctx, key(egui::Key::Enter), &mut draw);
            assert!(picked.borrow().is_none(), "{kind}: Enter must not choose a value without opting in");
            assert!(enter_reaches_host.get(), "{kind}: Enter remains available to the enclosing dialog");
            assert!(egui::ComboBox::is_open(&ctx, widget.get()), "{kind}: Enter leaves the popup open");
            let focus = if focused { widget.get().with("search_keyboard").with("editor") } else { egui::Id::unique("elsewhere") };
            ctx.memory_mut(|memory| memory.request_focus(focus));
            frame(&ctx, key(egui::Key::Escape), &mut draw);
            assert!(!egui::ComboBox::is_open(&ctx, widget.get()), "{kind}: Escape closes the popup with editor focus={focused}");
        }
    }
}

#[test]
fn searchable_dropdown_fits_rows_and_keeps_loading_status_inside_popup() {
    let ctx = crate::test_support::context();
    let count = std::cell::Cell::new(3);
    let pending = std::cell::Cell::new(true);
    let widget = std::cell::Cell::new(egui::Id::NULL);
    let names: Vec<_> = (0..40).map(|i| format!("Family {i}")).collect();
    let mut filter = String::new();
    let mut draw = |ui: &mut Ui| {
        ui.set_width(300.0);
        row(ui, "Font", |ui| {
            widget.set(ui.make_persistent_id(egui::IdSalt::new("fitting_fonts")));
            let options: Vec<_> = names.iter().take(count.get()).map(|name| SearchOption { value: name, label: name, handle: None }).collect();
            searchable_dropdown_fitting(
                ui,
                "fitting_fonts",
                "Family 0",
                &mut filter,
                &options,
                pending.get().then_some("Looking for installed fonts…"),
                false,
            );
        });
    };
    let mut render = |events| {
        raw_frame(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| scope(ui, &mut draw),
        )
    };
    render(vec![]);
    let at = registry::handle_at("dialog:Font").unwrap();
    render(pointer(at, true));
    render(pointer(at, false));
    let mut measure = |rows, loading| {
        count.set(rows);
        pending.set(loading);
        let mut output = egui::FullOutput::default();
        for _ in 0..4 {
            output = render(vec![]);
        }
        let popup = ctx.read_response(widget.get().with("popup")).unwrap().rect;
        let mut status = None;
        let mut painted_text = Vec::new();
        for clipped in &output.shapes {
            each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Text(text) = shape {
                    painted_text.push(text.galley.job.text.clone());
                    if text.galley.job.text == "Looking for installed fonts…" {
                        let rect = text.galley.rect.translate(text.pos.to_vec2());
                        assert!(popup.expand(1.0).contains_rect(rect), "status {rect:?} outside popup {popup:?}");
                        assert!(clipped.clip_rect.contains_rect(rect), "status must not be clipped");
                        status = Some(rect);
                    }
                }
            });
        }
        assert_eq!(status.is_some(), loading, "{rows} rows in {popup:?}: {painted_text:?}");
        popup.height()
    };
    let three = measure(3, true);
    let one = measure(1, true);
    assert!(one < three - 20.0, "one row ({one}) must shrink from three ({three})");
    assert!(one < 140.0, "one match and status must not reserve an empty list: {one}");
    let loaded = measure(1, false);
    assert!(loaded < one - 5.0, "loaded list drops the status row");
    let many = measure(40, true);
    assert!(many > three + 20.0, "more rows grow the popup again");
    assert!(many < solidcraft_theme::Tokens::get().space_24 * 15.0, "long lists stay bounded and scroll: {many}");
}

#[test]
fn searchable_dropdown_keyboard_picks_the_filtered_full_value() {
    let ctx = crate::test_support::context();
    let mut filter = String::new();
    let mut picked = None;
    let options = [
        SearchOption { value: "Celtic Gaelige", label: "Celtic Gaelige", handle: Some("font:gaelige") },
        SearchOption { value: "CelticHand", label: "CelticHand", handle: Some("font:hand") },
        SearchOption { value: "Liberation Sans", label: "Liberation Sans", handle: Some("font:liberation") },
    ];
    let mut draw = |ui: &mut Ui| {
        row(ui, "Font", |ui| {
            if let Some(value) = searchable_dropdown_fitting(ui, "keyboard_fonts", "", &mut filter, &options, None, true) {
                picked = Some(value);
            }
        });
    };
    frame(&ctx, vec![], &mut draw);
    let at = registry::handle_at("dialog:Font").unwrap();
    frame(&ctx, pointer(at, true), &mut draw);
    frame(&ctx, pointer(at, false), &mut draw);
    frame(&ctx, vec![], &mut draw);
    frame(&ctx, vec![egui::Event::Text("cElTiC".into())], &mut draw);
    frame(&ctx, vec![], &mut draw);
    assert!(registry::handle_at("font:liberation").is_none());
    for key in [egui::Key::ArrowDown, egui::Key::ArrowDown, egui::Key::ArrowUp, egui::Key::ArrowDown, egui::Key::Enter] {
        frame(&ctx, vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }], &mut draw);
        frame(&ctx, vec![], &mut draw);
    }
    assert_eq!(picked.as_deref(), Some("CelticHand"));
}

#[test]
fn searchable_dropdown_keyboard_starts_at_the_current_family() {
    let ctx = crate::test_support::context();
    let mut filter = String::new();
    let picked = std::cell::RefCell::new(Vec::new());
    let options = [SearchOption { value: "one", label: "One", handle: None }, SearchOption { value: "two", label: "Two", handle: None }];
    let mut draw = |ui: &mut Ui| {
        row(ui, "Font", |ui| {
            if let Some(value) = searchable_dropdown_fitting(ui, "current_font", "Two", &mut filter, &options, None, true) {
                picked.borrow_mut().push(value);
            }
        });
    };
    frame(&ctx, vec![], &mut draw);
    for keys in [vec![egui::Key::Enter], vec![egui::Key::ArrowUp, egui::Key::Enter]] {
        let at = registry::handle_at("dialog:Font").unwrap();
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        frame(&ctx, vec![], &mut draw);
        for pressed in keys {
            frame(&ctx, key(pressed), &mut draw);
            frame(&ctx, vec![], &mut draw);
        }
    }
    assert_eq!(*picked.borrow(), ["two", "one"], "Enter picks the highlighted current family; Up moves from that family");
}

#[test]
fn searchable_dropdown_discovery_refreshes_current_family_until_arrow_navigation() {
    for navigated in [false, true] {
        let ctx = crate::test_support::context();
        let mut filter = String::new();
        let picked = std::cell::RefCell::new(None);
        let loaded = std::cell::Cell::new(false);
        let mut draw = |ui: &mut Ui| {
            row(ui, "Font", |ui| {
                let names = if !loaded.get() {
                    vec!["Liberation Sans"]
                } else if navigated {
                    vec!["Arial", "Liberation Sans"]
                } else {
                    vec!["Liberation Sans", "Arial"]
                };
                let options: Vec<_> = names.iter().map(|name| SearchOption { value: name, label: name, handle: None }).collect();
                if let Some(value) = searchable_dropdown_fitting(ui, "discovered_fonts", "Arial", &mut filter, &options, None, true) {
                    *picked.borrow_mut() = Some(value);
                }
            });
        };
        frame(&ctx, vec![], &mut draw);
        let at = registry::handle_at("dialog:Font").unwrap();
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        frame(&ctx, vec![], &mut draw);
        if navigated {
            frame(&ctx, key(egui::Key::ArrowDown), &mut draw);
            frame(&ctx, vec![], &mut draw);
        }
        loaded.set(true);
        for _ in 0..4 {
            frame(&ctx, vec![], &mut draw);
        }
        frame(&ctx, key(egui::Key::Enter), &mut draw);
        assert_eq!(
            picked.borrow().as_deref(),
            Some(if navigated { "Liberation Sans" } else { "Arial" }),
            "discovery updates the automatic highlight and preserves an arrow choice even when rows move"
        );
    }
}

#[test]
fn searchable_dropdown_empty_match_keeps_enter_and_escape_in_the_popup() {
    let ctx = crate::test_support::context();
    let mut filter = String::new();
    let mut picked = None;
    let options = [SearchOption { value: "Liberation Sans", label: "Liberation Sans", handle: None }];
    let escaped = std::cell::Cell::new(false);
    let mut draw = |ui: &mut Ui| {
        row(ui, "Font", |ui| {
            if let Some(value) = searchable_dropdown_fitting(ui, "empty_fonts", "", &mut filter, &options, None, true) {
                picked = Some(value);
            }
        });
        escaped.set(ui.input(|input| input.key_pressed(egui::Key::Escape)));
    };
    frame(&ctx, vec![], &mut draw);
    let at = registry::handle_at("dialog:Font").unwrap();
    frame(&ctx, pointer(at, true), &mut draw);
    frame(&ctx, pointer(at, false), &mut draw);
    frame(&ctx, vec![], &mut draw);
    frame(&ctx, vec![egui::Event::Text("no such family".into())], &mut draw);
    frame(&ctx, key(egui::Key::ArrowDown), &mut draw);
    frame(&ctx, key(egui::Key::Enter), &mut draw);
    frame(&ctx, vec![], &mut draw);
    assert!(registry::handle_at("dialog:Font search").is_some());
    frame(&ctx, key(egui::Key::Escape), &mut draw);
    assert!(!escaped.get(), "Esc must not also cancel the containing dialog");
    frame(&ctx, vec![], &mut draw);
    assert!(registry::handle_at("dialog:Font search").is_none());
    assert!(picked.is_none());
}

#[test]
fn searchable_dropdown_keeps_the_current_of_two_options_shown_by_one_name() {
    /// Knows the option in use by its value.
    struct InUse;
    impl SearchRowPainter for InUse {
        fn is_current(&self, option: &SearchOption<'_>) -> Option<bool> {
            Some(option.value == "second")
        }
        fn paint_row(&mut self, _ui: &mut Ui, _rect: egui::Rect, _option: &SearchOption<'_>, _ink: egui::Color32) -> SearchRowPaint {
            SearchRowPaint::Fallback
        }
    }
    let options = ["first", "second"].map(|value| SearchOption { value, label: "Same", handle: None });
    for (known, wanted) in [(true, "second"), (false, "first")] {
        let ctx = crate::test_support::context();
        let mut filter = String::new();
        let picked = std::cell::RefCell::new(None);
        let mut draw = |ui: &mut Ui| {
            row(ui, "Font", |ui| {
                let value = if known {
                    searchable_dropdown_fitting_with_painter(ui, "same_names", "Same", &mut filter, &options, None, true, &mut InUse)
                } else {
                    searchable_dropdown_fitting(ui, "same_names", "Same", &mut filter, &options, None, true)
                };
                if value.is_some() {
                    *picked.borrow_mut() = value;
                }
            });
        };
        frame(&ctx, vec![], &mut draw);
        let at = registry::handle_at("dialog:Font").unwrap();
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        frame(&ctx, vec![], &mut draw);
        frame(&ctx, key(egui::Key::Enter), &mut draw);
        assert_eq!(picked.borrow().as_deref(), Some(wanted), "Enter keeps the option in use, known by value: {known}");
    }
}

#[test]
fn searchable_dropdown_finds_an_option_by_what_its_painter_knows_it_as() {
    /// Knows the option by its value as well, as the font lists know a family's other names.
    struct Known;
    impl SearchRowPainter for Known {
        fn also_found(&self, option: &SearchOption<'_>, query: &str) -> bool {
            option.value.to_lowercase().contains(query)
        }
        fn paint_row(&mut self, _ui: &mut Ui, _rect: egui::Rect, _option: &SearchOption<'_>, _ink: egui::Color32) -> SearchRowPaint {
            SearchRowPaint::Fallback
        }
    }
    let options = [
        SearchOption { value: "Arial", label: "Arial", handle: Some("other:arial") },
        SearchOption { value: "SimSun", label: "宋体", handle: Some("other:simsun") },
    ];
    for (fitting, query, known, listed) in [
        (false, "simsun", true, [false, true]),
        (true, "SimSun", true, [false, true]),
        (true, "宋", true, [false, true]),
        (true, "arial", true, [true, false]),
        // Without a painter an option is known by its label alone.
        (true, "simsun", false, [false, false]),
    ] {
        let ctx = crate::test_support::context();
        let mut filter = String::new();
        let mut draw = |ui: &mut Ui| {
            row(ui, "Font", |ui| match (fitting, known) {
                (_, false) => searchable_dropdown_fitting(ui, "other_names", "", &mut filter, &options, None, true),
                (true, true) => searchable_dropdown_fitting_with_painter(ui, "other_names", "", &mut filter, &options, None, true, &mut Known),
                (false, true) => searchable_dropdown_with_painter(ui, "other_names", "", &mut filter, &options, None, None, &mut Known),
            });
        };
        frame(&ctx, vec![], &mut draw);
        let at = registry::handle_at("dialog:Font").unwrap();
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        frame(&ctx, vec![], &mut draw);
        frame(&ctx, vec![egui::Event::Text(query.into())], &mut draw);
        for _ in 0..3 {
            frame(&ctx, vec![], &mut draw);
        }
        let shown = ["other:arial", "other:simsun"].map(|handle| registry::handle_at(handle).is_some());
        assert_eq!(shown, listed, "{query}, fitting {fitting}, painter {known}");
    }
}

#[test]
fn searchable_dropdown_with_painter_visits_only_visible_and_overscan_rows_and_falls_back_on_false() {
    struct CountingPainter {
        painted: Vec<String>,
        prefetched: Vec<String>,
        accept_even: bool,
    }
    impl SearchRowPainter for CountingPainter {
        fn paint_row(&mut self, _ui: &mut Ui, _rect: egui::Rect, option: &SearchOption<'_>, _ink: egui::Color32) -> SearchRowPaint {
            self.painted.push(option.value.to_owned());
            if self.accept_even && option.value.ends_with('0') { SearchRowPaint::Painted } else { SearchRowPaint::Fallback }
        }
        fn prefetch(&mut self, option: &SearchOption<'_>) {
            self.prefetched.push(option.value.to_owned());
        }
    }

    let ctx = crate::test_support::context();
    let names: Vec<String> = (0..200).map(|i| format!("Family {i:03}")).collect();
    let options: Vec<_> = names.iter().map(|name| SearchOption { value: name, label: name, handle: None }).collect();
    let mut filter = String::new();
    let widget = std::cell::Cell::new(egui::Id::NULL);
    let painter = std::cell::RefCell::new(CountingPainter { painted: Vec::new(), prefetched: Vec::new(), accept_even: true });
    let mut draw = |ui: &mut Ui| {
        ui.set_width(300.0);
        row(ui, "Font", |ui| {
            widget.set(ui.make_persistent_id(egui::IdSalt::new("lazy_fonts")));
            let mut p = painter.borrow_mut();
            searchable_dropdown_with_painter(ui, "lazy_fonts", "Family 000", &mut filter, &options, None, None, &mut *p);
        });
    };
    frame(&ctx, vec![], &mut draw);
    assert!(painter.borrow().painted.is_empty(), "closed popup must never invoke the row painter");

    let at = registry::handle_at("dialog:Font").unwrap();
    frame(&ctx, pointer(at, true), &mut draw);
    frame(&ctx, pointer(at, false), &mut draw);
    painter.borrow_mut().painted.clear();
    painter.borrow_mut().prefetched.clear();
    let mut output = egui::FullOutput::default();
    for _ in 0..3 {
        painter.borrow_mut().painted.clear();
        painter.borrow_mut().prefetched.clear();
        output = raw_frame(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0))),
                focused: true,
                ..Default::default()
            },
            |ui| scope(ui, &mut draw),
        );
    }
    let painter = painter.borrow();
    assert!(
        !painter.painted.is_empty() && painter.painted.len() < 25,
        "only visible rows should be painted out of 200 options, got {}",
        painter.painted.len()
    );
    assert!(painter.prefetched.len() <= 8, "overscan prefetch should be bounded, got {}", painter.prefetched.len());
    let mut fallback_texts = Vec::new();
    for clipped in &output.shapes {
        each_shape(&clipped.shape, &mut |shape| {
            if let egui::Shape::Text(text) = shape {
                fallback_texts.push(text.galley.job.text.clone());
            }
        });
    }
    assert!(fallback_texts.iter().any(|t| t == "Family 001"), "rows where paint_row returns false must fall back to UI text");
    assert!(!fallback_texts.iter().any(|t| t == "Family 010"), "rows where paint_row returns true must not double-paint UI text");
    // A painted dropdown widens its popup to `form_card_width` even inside a narrow control column.
    let popup = ctx.read_response(widget.get().with("popup")).expect("font dropdown popup rect").rect;
    assert!(
        popup.width() >= solidcraft_theme::Tokens::get().form_card_width - 1.0,
        "font dropdown popup should widen to readable width: {}",
        popup.width()
    );
}

#[test]
fn plain_searchable_dropdown_widens_popup_for_long_option_labels() {
    let ctx = crate::test_support::context();
    let mut filter = String::new();
    let options = [
        SearchOption { value: "short", label: "Short", handle: Some("plain:short") },
        SearchOption { value: "long", label: "A much wider command label than the narrow combo control", handle: Some("plain:long") },
    ];
    let mut draw = |ui: &mut Ui| {
        ui.set_width(180.0);
        row(ui, "Action", |ui| {
            searchable_dropdown(ui, "plain_wide_options", "Short", &mut filter, &options, None, None);
        });
    };
    frame(&ctx, vec![], &mut draw);
    let combo = registry::handle_at("dialog:Action").unwrap();
    frame(&ctx, pointer(combo, true), &mut draw);
    frame(&ctx, pointer(combo, false), &mut draw);
    frame(&ctx, vec![], &mut draw);
    let item = registry::handle_at("plain:short").unwrap();
    assert!(
        (item.x - combo.x).abs() > 1.0,
        "plain searchable_dropdown should expand to fit wider option labels instead of pinning rows to the combo centre (item x={}, combo x={})",
        item.x,
        combo.x
    );
}

#[test]
fn search_picker_filters_focuses_picks_and_takes_custom_values() {
    let ctx = crate::test_support::context();
    let picked = std::cell::RefCell::new(Vec::new());
    let custom = std::cell::Cell::new(true);
    let enabled = std::cell::Cell::new(true);
    let choices = [
        SearchChoice { value: "a/one", label: "One", tip: "The first model", group: None, ..Default::default() },
        SearchChoice { value: "b/two", label: "Two", tip: "The second model", group: Some("Group"), ..Default::default() },
        SearchChoice { value: "b/three", label: "Three", tip: "", group: Some("Group"), ..Default::default() },
    ];
    let draw = |ui: &mut Ui| {
        row(ui, "Model", |ui| {
            let shown = search_picker(
                ui,
                SearchPicker {
                    id: "search_picker_test",
                    handles: "test:model",
                    current: "One",
                    current_value: "a/one",
                    hint: "Search models…",
                    choices: &choices,
                    custom: custom.get(),
                    note: Some("Listing models…"),
                    open_group: None,
                    enabled: enabled.get(),
                    ..Default::default()
                },
            );
            picked.borrow_mut().extend(shown.inner);
        });
    };
    let open = || {
        let at = registry::handle_at("test:model").unwrap();
        frame(&ctx, pointer(at, true), draw);
        frame(&ctx, pointer(at, false), draw);
        frame(&ctx, vec![], draw);
    };
    let click = |name: &str| {
        let at = registry::handle_at(name).unwrap_or_else(|| panic!("no {name}"));
        frame(&ctx, pointer(at, true), draw);
        frame(&ctx, pointer(at, false), draw);
        frame(&ctx, vec![], draw);
    };
    let typing = |text: &str| {
        frame(&ctx, vec![egui::Event::Text(text.into())], draw);
        frame(&ctx, vec![], draw);
    };
    let is_open = || registry::handle_at("test:model:search").is_some();
    frame(&ctx, vec![], draw);
    assert!(!is_open() && registry::handle_at("test:model:a/one").is_none(), "closed: only the control");

    // Opening focuses the box: what is typed filters over labels, tips and values.
    open();
    assert!(is_open());
    assert!(ctx.memory(|m| m.has_focus(egui::Id::unique("search_picker_test").with("search"))), "the box has the focus");
    for row in ["a/one", "b/two", "b/three"] {
        assert!(registry::handle_at(&format!("test:model:{row}")).is_some(), "{row}");
    }
    assert!(registry::handle_at("test:model:custom").is_none(), "nothing typed, nothing to use");
    typing("SECOND");
    assert!(registry::handle_at("test:model:b/two").is_some(), "a tip is searched, whatever the case");
    assert!(registry::handle_at("test:model:a/one").is_none() && registry::handle_at("test:model:b/three").is_none());
    assert!(registry::handle_at("test:model:custom").is_some(), "a substring is no listed value");

    // A click picks the row, closes the popup and forgets the text.
    click("test:model:b/two");
    assert_eq!(picked.take(), [Picked::Listed("b/two".into())]);
    assert!(!is_open());
    open();
    assert!(registry::handle_at("test:model:a/one").is_some(), "the next opening starts unfiltered");

    // A value exactly as listed needs no custom row; a text nothing matches gets one.
    typing("b/three");
    assert!(registry::handle_at("test:model:custom").is_none());
    assert!(registry::handle_at("test:model:b/three").is_some());
    frame(&ctx, key(egui::Key::Escape), draw);
    frame(&ctx, vec![], draw);
    assert!(!is_open() && picked.borrow().is_empty(), "Esc closes without a pick");
    open();
    typing("  vendor/model:free ");
    assert!(registry::handle_at("test:model:a/one").is_none());
    click("test:model:custom");
    assert_eq!(picked.take(), [Picked::Custom("vendor/model:free".into())], "trimmed");
    assert!(!is_open());

    // Enter picks the first row shown; with no match, the typed text.
    open();
    typing("t");
    frame(&ctx, key(egui::Key::Enter), draw);
    frame(&ctx, vec![], draw);
    assert_eq!(picked.take(), [Picked::Listed("a/one".into())], "the first row with a t");
    assert!(!is_open());
    open();
    typing("b/");
    typing("three");
    frame(&ctx, key(egui::Key::Enter), draw);
    frame(&ctx, vec![], draw);
    assert_eq!(picked.take(), [Picked::Listed("b/three".into())]);
    open();
    typing("nothing");
    frame(&ctx, key(egui::Key::Enter), draw);
    frame(&ctx, vec![], draw);
    assert_eq!(picked.take(), [Picked::Custom("nothing".into())]);

    // Enter on an empty box leaves the choice as it is.
    open();
    frame(&ctx, key(egui::Key::Enter), draw);
    frame(&ctx, vec![], draw);
    assert!(picked.borrow().is_empty() && !is_open());

    // Without custom values, a miss offers nothing and Enter keeps the box.
    custom.set(false);
    open();
    typing("nothing");
    assert!(registry::handle_at("test:model:custom").is_none());
    frame(&ctx, key(egui::Key::Enter), draw);
    frame(&ctx, vec![], draw);
    assert!(picked.borrow().is_empty() && is_open());
    typing("!");
    frame(&ctx, key(egui::Key::Escape), draw);
    frame(&ctx, vec![], draw);
    assert!(!is_open());

    // A disabled control does not open.
    enabled.set(false);
    open();
    assert!(!is_open());
}

/// Rows are found by their aliases too; a greyed row stays listed with its reason but neither a
/// click nor Enter takes it; symbols are drawn before the labels and on the closed control; the
/// heading over the list is the caller's.
#[test]
fn search_picker_finds_aliases_greys_rows_and_draws_symbols() {
    let ctx = crate::test_support::context();
    let picked = std::cell::RefCell::new(Vec::new());
    let painted = std::cell::RefCell::new(Vec::new());
    let mark = |painter: &egui::Painter, rect: egui::Rect, ink: egui::Color32| {
        painted.borrow_mut().push(rect);
        painter.circle_stroke(rect.center(), rect.width() / 2.0, egui::Stroke::new(1.0, ink));
    };
    let choices = [
        SearchChoice { value: "position", label: "Position", aliases: &["pos", "true position"], icon: Some(&mark), ..Default::default() },
        SearchChoice {
            value: "flatness",
            label: "Flatness",
            aliases: &["flat"],
            icon: Some(&mark),
            disabled: Some("Needs a surface"),
            ..Default::default()
        },
        SearchChoice { value: "profile", label: "Profile of a Surface", aliases: &["flat profile"], icon: Some(&mark), ..Default::default() },
    ];
    let draw = |ui: &mut Ui| {
        row(ui, "Type", |ui| {
            let shown = search_picker(
                ui,
                SearchPicker {
                    id: "search_picker_symbols",
                    handles: "sym",
                    current: "Position",
                    current_value: "position",
                    choices: &choices,
                    heading: Some("Characteristics"),
                    current_icon: Some(&mark),
                    ..Default::default()
                },
            );
            picked.borrow_mut().extend(shown.inner);
        });
    };
    let click = |name: &str| {
        let at = registry::handle_at(name).unwrap_or_else(|| panic!("no {name}"));
        frame(&ctx, pointer(at, true), draw);
        frame(&ctx, pointer(at, false), draw);
        frame(&ctx, vec![], draw);
    };
    let typing = |text: &str| {
        frame(&ctx, vec![egui::Event::Text(text.into())], draw);
        frame(&ctx, vec![], draw);
    };
    let has = |name: &str| registry::handle_at(name).is_some();
    frame(&ctx, vec![], draw);
    let control = registry::rect_of("sym").unwrap();
    assert!(painted.borrow().iter().any(|square| control.contains_rect(*square)), "the closed control draws the current symbol");

    click("sym");
    let output = frame_output(&ctx, vec![], draw);
    assert!(text_shapes(&output).any(|text| text.galley.text() == "Characteristics"), "the caller's heading");
    assert!(!text_shapes(&output).any(|text| text.galley.text() == solidcraft_ui_text::tr_by_id("ui.agent_chat_models_heading")));
    let row = registry::rect_of("sym:position").unwrap();
    painted.borrow_mut().clear();
    frame(&ctx, vec![], draw);
    assert!(painted.borrow().iter().any(|square| row.contains_rect(*square) && square.left() < row.left() + row.height()), "a row's symbol leads it");

    // An alias finds a row its label doesn't name.
    typing("pos");
    assert!(has("sym:position") && !has("sym:flatness") && !has("sym:profile"));
    click("sym:position");
    assert_eq!(picked.take(), [Picked::Listed("position".into())]);

    // A greyed row is listed but a click doesn't take it; Enter takes the first row it can.
    click("sym");
    typing("flat");
    assert!(has("sym:flatness") && has("sym:profile"), "the greyed row stays listed");
    click("sym:flatness");
    assert!(picked.borrow().is_empty() && has("sym:search"), "a click on a greyed row picks nothing and keeps the list");
    frame(&ctx, key(egui::Key::Enter), draw);
    frame(&ctx, vec![], draw);
    assert_eq!(picked.take(), [Picked::Listed("profile".into())], "Enter skips the greyed row");

    // Its exact value doesn't make Enter take it either.
    click("sym");
    typing("flatness");
    frame(&ctx, key(egui::Key::Enter), draw);
    frame(&ctx, vec![], draw);
    assert!(picked.borrow().is_empty() && has("sym:search"));
}

/// A long list costs only the rows in view, and a long label neither widens the popup past the
/// window nor reaches past its edge.
/// A popup can't grow once it is open, so what appears in it later must fit in the room it opened
/// with: a custom row above a short list, a list that was empty, a note, and a list again after a
/// search that matched nothing.
#[test]
fn search_picker_keeps_every_row_reachable_as_its_contents_change() {
    use std::cell::{Cell, RefCell};
    let ctx = crate::test_support::context();
    let values = RefCell::new(vec!["a/one", "b/two"]);
    let note: Cell<Option<&str>> = Cell::new(None);
    let picked = RefCell::new(Vec::new());
    let frame = |events: Vec<egui::Event>| {
        registry::clear_handles();
        let raw =
            egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))), ..Default::default() };
        ctx.run_ui(raw, |ui| {
            ui.allocate_ui(egui::vec2(160.0, 40.0), |ui| {
                crate::scope(ui, |ui| {
                    let values = values.borrow();
                    let choices: Vec<SearchChoice<'_>> =
                        values.iter().map(|value| SearchChoice { value, label: value, tip: "", group: None, ..Default::default() }).collect();
                    let result = search_picker(
                        ui,
                        SearchPicker {
                            id: "search_picker_room",
                            handles: "room",
                            current: "b/two",
                            current_value: "b/two",
                            hint: "Search",
                            choices: &choices,
                            custom: true,
                            note: note.get(),
                            open_group: None,
                            enabled: true,
                            ..Default::default()
                        },
                    );
                    if let Some(pick) = result.inner {
                        picked.borrow_mut().push(pick);
                    }
                });
            });
        })
        .textures_delta
        .clear();
    };
    let pointer = |at: egui::Pos2, pressed: bool| {
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
        ]
    };
    let click = |name: &str| {
        let at = registry::handle_at(name).unwrap_or_else(|| panic!("no {name}"));
        frame(pointer(at, true));
        frame(pointer(at, false));
        frame(vec![]);
        frame(vec![]);
    };
    let typing = |text: &str| {
        frame(vec![egui::Event::Text(text.into())]);
        frame(vec![]);
        frame(vec![]);
    };
    let erase = |times: usize| {
        for _ in 0..times {
            frame(vec![egui::Event::Key {
                key: egui::Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            frame(vec![]);
        }
        frame(vec![]);
    };
    frame(vec![]);
    frame(vec![]);

    // The custom row appears above the two rows: the row under it can still be clicked.
    click("room");
    typing("two");
    assert!(registry::handle_at("room:custom").is_some());
    click("room:b/two");
    assert_eq!(picked.take(), [Picked::Listed("b/two".into())]);

    // A search that matches nothing leaves no list; taking it back brings the rows, in reach.
    click("room");
    typing("zzz");
    assert!(registry::handle_at("room:a/one").is_none());
    frame(vec![]);
    frame(vec![]);
    erase(3);
    click("room:b/two");
    assert_eq!(picked.take(), [Picked::Listed("b/two".into())]);

    // A list that arrives while it is open, with a long note, stays in reach; the custom row too.
    values.borrow_mut().clear();
    note.set(Some("Listing models…"));
    frame(vec![]);
    click("room");
    frame(vec![]);
    values.borrow_mut().extend(["a/one", "b/two", "c/three", "d/four"]);
    note.set(Some("A long reason, repeated until it wraps over a few lines of the popup, repeated until it wraps over a few lines of the popup."));
    frame(vec![]);
    frame(vec![]);
    typing("four");
    click("room:d/four");
    assert_eq!(picked.take(), [Picked::Listed("d/four".into())]);
    click("room");
    typing("nothing");
    click("room:custom");
    assert_eq!(picked.take(), [Picked::Custom("nothing".into())]);
}

#[test]
fn search_picker_lays_out_the_rows_in_view_inside_a_narrow_window() {
    let ctx = crate::test_support::context();
    let values: Vec<String> = (0..2000).map(|n| format!("vendor/a-model-with-a-rather-long-name-{n:04}-and-then-some-more-of-it-and-more")).collect();
    let choices: Vec<SearchChoice<'_>> =
        values.iter().map(|v| SearchChoice { value: v, label: v, tip: "", group: None, ..Default::default() }).collect();
    let draw = |ui: &mut Ui| {
        ui.allocate_ui(egui::vec2(120.0, 28.0), |ui| {
            search_picker(
                ui,
                SearchPicker {
                    id: "search_picker_long",
                    handles: "test:long",
                    current: "One",
                    current_value: "",
                    hint: "",
                    choices: &choices,
                    custom: false,
                    note: None,
                    open_group: None,
                    enabled: true,
                    ..Default::default()
                },
            );
        });
    };
    frame(&ctx, vec![], draw);
    let at = registry::handle_at("test:long").unwrap();
    frame(&ctx, pointer(at, true), draw);
    frame(&ctx, pointer(at, false), draw);
    frame(&ctx, vec![], draw);
    frame(&ctx, vec![], draw);
    let rows = registry::handles("test:long:vendor/");
    assert!(!rows.is_empty() && rows.len() < 30, "{} rows laid out", rows.len());
    let row = registry::rect_of("test:long:vendor/a-model-with-a-rather-long-name-0000-and-then-some-more-of-it-and-more").unwrap();
    assert!(row.left() >= 0.0 && row.right() <= 320.0, "{row:?} reaches past the window");
    let search = registry::rect_of("test:long:search").unwrap();
    assert!(search.left() >= 0.0 && search.right() <= 320.0, "{search:?} reaches past the window");
}

/// Several groups fold under their headers: at first only the current value's group and the one
/// asked for are open; a header opens or folds its group; a typed search opens the groups with a
/// match but one folded by hand; Enter takes the first row shown; a fresh opening forgets the folds.
#[test]
fn search_picker_folds_groups_under_their_headers() {
    let ctx = crate::test_support::context();
    let picked = std::cell::RefCell::new(Vec::new());
    let open_group = std::cell::Cell::new(None::<&'static str>);
    let current = std::cell::Cell::new("b1");
    let choices = [
        SearchChoice { value: "a1", label: "Alpha one", tip: "", group: Some("A"), ..Default::default() },
        SearchChoice { value: "b1", label: "Beta one", tip: "", group: Some("B"), ..Default::default() },
        SearchChoice { value: "a2", label: "Alpha two", tip: "", group: Some("A"), ..Default::default() },
        SearchChoice { value: "c1", label: "Gamma one", tip: "", group: Some("C"), ..Default::default() },
    ];
    let draw = |ui: &mut Ui| {
        row(ui, "Model", |ui| {
            let shown = search_picker(
                ui,
                SearchPicker {
                    id: "search_picker_groups",
                    handles: "grp",
                    current: "Beta one",
                    current_value: current.get(),
                    hint: "",
                    choices: &choices,
                    custom: false,
                    note: None,
                    open_group: open_group.get(),
                    enabled: true,
                    ..Default::default()
                },
            );
            picked.borrow_mut().extend(shown.inner);
        });
    };
    let click = |name: &str| {
        let at = registry::handle_at(name).unwrap_or_else(|| panic!("no {name}"));
        frame(&ctx, pointer(at, true), draw);
        frame(&ctx, pointer(at, false), draw);
        frame(&ctx, vec![], draw);
    };
    let typing = |text: &str| {
        frame(&ctx, vec![egui::Event::Text(text.into())], draw);
        frame(&ctx, vec![], draw);
    };
    let has = |name: &str| registry::handle_at(name).is_some();
    frame(&ctx, vec![], draw);
    click("grp");
    assert!(has("grp:group:A") && has("grp:group:B") && has("grp:group:C"), "a header per group");
    assert!(has("grp:b1") && !has("grp:a1") && !has("grp:c1"), "only the current value's group is open");
    click("grp:group:A");
    assert!(has("grp:a1") && has("grp:a2"), "a header opens its group");
    click("grp:group:A");
    assert!(!has("grp:a1"), "and folds it again");
    typing("one");
    assert!(!has("grp:a1"), "a fold made by hand stays while searching");
    assert!(has("grp:b1") && has("grp:c1"), "groups with a match open");
    frame(&ctx, key(egui::Key::Enter), draw);
    frame(&ctx, vec![], draw);
    assert_eq!(picked.take(), [Picked::Listed("b1".into())], "Enter takes the first row shown, not one folded away");
    assert!(!has("grp:search"));

    open_group.set(Some("C"));
    click("grp");
    assert!(!has("grp:a1") && has("grp:b1") && has("grp:c1"), "C opens as asked, B as the current value's, A folds");
    frame(&ctx, key(egui::Key::Escape), draw);
    frame(&ctx, vec![], draw);

    open_group.set(None);
    current.set("");
    click("grp");
    assert!(has("grp:a1") && has("grp:b1") && has("grp:c1"), "nothing to prefer: every group starts open");
    frame(&ctx, key(egui::Key::Escape), draw);
    frame(&ctx, vec![], draw);
}

#[test]
fn preference_dropdown_keeps_disabled_choices_inert_and_closes_after_selection() {
    let ctx = crate::test_support::context();
    let picked = std::cell::Cell::new(1);
    let mut draw = |ui: &mut Ui| {
        row(ui, "Samples", |ui| {
            dropdown_menu(ui, "samples", &picked.get().to_string(), |ui| {
                for (value, enabled) in [(1, true), (4, false), (8, true)] {
                    let response =
                        ui.add_enabled_ui(enabled, |ui| list_picker(ui, &value.to_string(), &format!("{value}×"), picked.get() == value)).inner;
                    if response.clicked() {
                        picked.set(value);
                    }
                }
            });
        });
    };
    frame(&ctx, vec![], &mut draw);
    let at = registry::handle_at("dialog:Samples").unwrap();
    frame(&ctx, pointer(at, true), &mut draw);
    frame(&ctx, pointer(at, false), &mut draw);
    let disabled = registry::handle_at("dialog:list:4").unwrap();
    frame(&ctx, pointer(disabled, true), &mut draw);
    frame(&ctx, pointer(disabled, false), &mut draw);
    frame(&ctx, vec![], &mut draw);
    assert_eq!(picked.get(), 1, "a disabled choice must not change the value");
    // Reopen if the native popup closed on the inside click.
    if registry::handle_at("dialog:list:8").is_none() {
        let at = registry::handle_at("dialog:Samples").unwrap();
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        frame(&ctx, vec![], &mut draw);
    }
    let enabled = registry::handle_at("dialog:list:8").unwrap();
    frame(&ctx, pointer(enabled, true), &mut draw);
    frame(&ctx, pointer(enabled, false), &mut draw);
    frame(&ctx, vec![], &mut draw);
    assert!(registry::handle_at("dialog:list:8").is_none());
    assert_eq!(picked.get(), 8);
}

#[test]
fn secret_field_retains_focus_and_masks_paint_and_accessibility_events() {
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("secret_test");
    let mut secret = String::new();
    let mut draw = |ui: &mut Ui| {
        row(ui, "API key", |ui| {
            password_field(ui, id, &mut secret, "Key").request_focus();
        });
    };
    frame(&ctx, vec![], &mut draw);
    assert!(ctx.memory(|m| m.has_focus(id)));
    let mut output = ctx
        .run_ui(egui::RawInput { events: vec![egui::Event::Text("opaque-secret".into())], focused: true, ..Default::default() }, |ui| {
            scope(ui, &mut draw)
        });
    assert!(!format!("{:?}", output.platform_output.events).contains("opaque-secret"));
    assert!(!format!("{:?}", output.shapes).contains("opaque-secret"));
    output.textures_delta.clear();
    assert_eq!(secret, "opaque-secret");
}

#[test]
fn growing_message_field_retains_its_id_and_does_not_consume_enter() {
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("message_test");
    let mut message = String::new();
    let mut enter = false;
    let mut draw = |ui: &mut Ui| {
        let response = message_field(ui, id, &mut message, "Message");
        response.request_focus();
        enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
    };
    frame(&ctx, vec![], &mut draw);
    frame(&ctx, vec![egui::Event::Text("First\nSecond".into())], &mut draw);
    frame(&ctx, key(egui::Key::Enter), &mut draw);
    assert!(enter && ctx.memory(|m| m.has_focus(id)));
    assert_eq!(message, "First\nSecond\n");
}

/// The value fields on the canvas keep their width for a number and grow with an expression typed
/// into them (parameter names, a formula), up to three times that width, also in the area they
/// float in on the canvas, whose space is last frame's size.
#[test]
fn canvas_value_fields_grow_with_an_expression_up_to_three_times_their_width() {
    for case in ["canvas", "placement"] {
        let ctx = crate::test_support::context();
        let width = |value: &str| {
            let mut value = value.to_owned();
            let mut rect = egui::Rect::NOTHING;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::Area::new(egui::Id::unique("grow")).fixed_pos(egui::pos2(10.0, 10.0)).show(ui.ctx(), |ui| {
                    ui.horizontal(|ui| {
                        let id = ui.scope_id().with(case);
                        rect = match case {
                            "canvas" => canvas_value_field(ui, id, &mut value, false, "").rect,
                            _ => placement_field(ui, id, &mut value, "").rect,
                        };
                    });
                });
            });
            output.textures_delta.clear();
            rect.width()
        };
        let number = width("12.5 mm");
        assert!((width("4") - number).abs() < 0.5, "{case}: a number keeps the field's width");
        let formula = width("CellWidth * X + 2 * Wall");
        assert!(formula > number * 1.5, "{case}: {formula} for a formula, {number} for a number");
        let long = width("CellWidth * X + 2 * WallThickness - Clearance / 2 + LipHeight * Y");
        assert!(long > formula && long <= number * 3.0 + 1.0, "{case}: {long} capped at three times {number}");
        assert!((width("4") - number).abs() < 0.5, "{case}: and back to a number's width");
    }
}

/// #21922: a value on the canvas is shown whole while it is edited, not slid left by a few
/// pixels so its first digit is cut in half. The field is as wide as its text plus its own side
/// margins and the cursor's room; a field too narrow for that slides its text left to keep the
/// cursor at the end in view.
#[test]
fn a_canvas_value_being_edited_is_not_cut_off_at_its_left_edge() {
    for case in ["canvas", "placement"] {
        // Around the field's narrowest width, where the text first needs more than it, and a
        // formula well past it.
        for value in ["41.00 mm", "1234.5678 mm", "123456.789 mm", "Width / 2 + Wall"] {
            let ctx = crate::test_support::context();
            let id = egui::Id::unique(("cut_off", case));
            let mut text = value.to_owned();
            let mut draw = |ui: &mut Ui| {
                egui::Area::new(egui::Id::unique("cut_off_area")).fixed_pos(egui::pos2(10.0, 10.0)).show(ui.ctx(), |ui| {
                    match case {
                        "canvas" => canvas_value_field(ui, id, &mut text, false, ""),
                        _ => placement_field(ui, id, &mut text, ""),
                    };
                });
            };
            let text_x = |output: &egui::FullOutput| {
                let mut x = None;
                for s in &output.shapes {
                    each_shape(&s.shape, &mut |shape| {
                        if let egui::Shape::Text(t) = shape
                            && t.galley.text() == value
                        {
                            x = Some(t.pos.x);
                        }
                    });
                }
                x.unwrap_or_else(|| panic!("{case} {value:?}: the value is painted"))
            };
            // An area's first frame only measures it.
            raw_frame(&ctx, egui::RawInput::default(), &mut draw);
            let resting = text_x(&raw_frame(&ctx, egui::RawInput::default(), &mut draw));
            ctx.memory_mut(|m| m.request_focus(id));
            let end = value.chars().count();
            let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(end))));
            state.store(&ctx, id);
            raw_frame(&ctx, egui::RawInput::default(), &mut draw);
            let editing = text_x(&raw_frame(&ctx, egui::RawInput::default(), &mut draw));
            assert!(ctx.memory(|m| m.has_focus(id)), "{case} {value:?}: the field is being edited");
            assert!((editing - resting).abs() < 0.5, "{case} {value:?}: the text slid from x {resting} to {editing} while edited");
        }
    }
}

/// A canvas value field's hint is shown in the field while it is empty, and not beside a value.
#[test]
fn a_canvas_value_field_shows_its_hint_only_while_it_is_empty() {
    fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let ctx = crate::test_support::context();
    let painted = |value: &str, hint: &str| {
        let mut value = value.to_owned();
        let mut texts = Vec::new();
        // An area paints nothing in the frame it is first sized in.
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::Area::new(egui::Id::unique("hinted")).fixed_pos(egui::pos2(10.0, 10.0)).show(ui.ctx(), |ui| {
                    canvas_value_field(ui, ui.scope_id().with("canvas"), &mut value, false, hint);
                });
            });
            output.textures_delta.clear();
            texts.clear();
            output.shapes.iter().for_each(|s| walk(&s.shape, &mut texts));
        }
        texts
    };
    assert!(painted("", "All").iter().any(|t| t == "All"), "an empty field shows its hint");
    assert!(!painted("12 mm", "All").iter().any(|t| t == "All"), "a value takes the hint's place");
    assert!(!painted("", "").iter().any(|t| t == "All"), "no hint, no text");
}

#[test]
fn placement_field_keeps_focus_for_owner_validation_on_enter() {
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("placement_enter");
    let mut value = String::from("invalid expression");
    let mut draw = |ui: &mut Ui| {
        row(ui, "Distance", |ui| {
            placement_field(ui, id, &mut value, "Distance");
        });
    };
    frame(&ctx, vec![], &mut draw);
    let at = registry::handle_at("dialog:Distance").unwrap();
    frame(&ctx, pointer(at, true), &mut draw);
    frame(&ctx, pointer(at, false), &mut draw);
    frame(&ctx, key(egui::Key::Enter), &mut draw);
    assert!(ctx.memory(|m| m.has_focus(id)), "owner can reject Enter without losing the editor");
    frame(&ctx, vec![egui::Event::Text("x".into())], &mut draw);
    assert!(value.contains('x'));
}

/// #10582: an angle typed a key at a time keeps its decimal point when its owner keeps it in
/// radians, as Edit Canvas does, and so gives back a hair off the value the field set.
#[test]
fn an_angle_kept_in_radians_takes_a_typed_decimal_point() {
    let ctx = crate::test_support::context();
    let mut radians = 0.0_f64;
    let mut draw = |ui: &mut Ui| {
        row(ui, "Angle", |ui| {
            let mut degrees = radians.to_degrees();
            if angle_field(ui, &mut degrees).changed() {
                radians = degrees.to_radians();
            }
        });
    };
    frame(&ctx, vec![], &mut draw);
    let at = registry::rect_of("dialog:angle:Angle").expect("the angle field").center();
    frame(&ctx, pointer(at, true), &mut draw);
    frame(&ctx, pointer(at, false), &mut draw);
    for typed in ["-", "3", ".", "7"] {
        frame(&ctx, vec![egui::Event::Text(typed.into())], &mut draw);
    }
    assert!((radians.to_degrees() + 3.7).abs() < 1e-9, "typed -3.7, the angle is {}", radians.to_degrees());
}

#[test]
fn bounded_name_editor_keeps_unicode_character_cap() {
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("bounded_name");
    let mut value = String::new();
    let mut draw = |ui: &mut Ui| {
        row(ui, "Name", |ui| {
            bounded_cell_editor(ui, id, &mut value, "", false, 3);
        });
    };
    frame(&ctx, vec![], &mut draw);
    let at = registry::handle_at("dialog:Name").unwrap();
    frame(&ctx, pointer(at, true), &mut draw);
    frame(&ctx, pointer(at, false), &mut draw);
    frame(&ctx, vec![egui::Event::Text("åβ界d".into())], &mut draw);
    assert_eq!(value, "åβ界");
}

#[test]
fn count_steps_stay_within_limits_and_keep_expressions() {
    let eval = |text: &str| -> Option<f64> {
        let text = text.trim();
        match text {
            "n" => Some(4.0),
            "n + 2" => Some(6.0),
            "n + 3" => Some(7.0),
            "n + 1" => Some(5.0),
            "n - 1" => Some(3.0),
            "half" => Some(2.5),
            _ => text.parse().ok(),
        }
    };
    let limits = Count { min: 2, max: 10, eval: &eval };
    let step = |text: &str, delta| super::step_count(text, delta, &limits);
    assert_eq!(step("6", 1).as_deref(), Some("7"));
    assert_eq!(step(" 6 ", -1).as_deref(), Some("5"));
    assert_eq!(step("2", -1), None, "the minimum holds");
    assert_eq!(step("10", 1), None, "the maximum holds");
    assert_eq!(step("40", -1).as_deref(), Some("10"), "a typed count past the limit steps back inside it");
    assert_eq!(step("0", 1).as_deref(), Some("2"));
    assert_eq!(step("3.5", 1).as_deref(), Some("4"), "between whole numbers: the next one up");
    assert_eq!(step("3.5", -1).as_deref(), Some("3"));
    assert_eq!(step("n", 1).as_deref(), Some("n + 1"));
    assert_eq!(step("n", -1).as_deref(), Some("n - 1"));
    assert_eq!(step("n + 2", 1).as_deref(), Some("n + 3"));
    assert_eq!(step("n + 1", -1).as_deref(), Some("n"));
    assert_eq!(step("half", 1), None, "an expression between whole numbers is left alone");
    for junk in ["", "abc", "1e400", "-1e300", "NaN"] {
        assert_eq!(step(junk, 1), None, "{junk}");
    }
    let wide = Count { min: i64::MIN, max: i64::MAX, eval: &eval };
    assert_eq!(super::step_count("1e16", 1, &wide), None, "values past what counts can be are refused");
    assert_eq!(super::step_count("5", i64::MAX, &wide).as_deref(), Some("9223372036854775807"), "steps saturate rather than overflow");
    assert_eq!(super::step_count("5", i64::MIN, &wide).as_deref(), Some("-9223372036854775803"));
}

/// The same quantity editor is used by solid and sketch pattern dialogs. Up/Down steps
/// its value only when focused, leaving limits and expression values intact.
#[test]
fn count_keyboard_arrows_step_only_a_focused_count_within_limits() {
    for (initial, arrow, expected) in [
        ("5", egui::Key::ArrowUp, "6"),
        ("5", egui::Key::ArrowDown, "4"),
        ("1", egui::Key::ArrowDown, "1"),
        ("10", egui::Key::ArrowUp, "10"),
        ("n", egui::Key::ArrowUp, "n + 1"),
    ] {
        let ctx = crate::test_support::context();
        let eval = |text: &str| match text.trim() {
            "n" => Some(4.0),
            "n + 1" => Some(5.0),
            text => text.parse::<f64>().ok(),
        };
        let mut count = initial.to_string();
        let mut draw = |ui: &mut Ui| {
            count_row(ui, "Instances", &mut count, &Count { min: 1, max: 10, eval: &eval });
        };
        frame(&ctx, vec![], &mut draw);
        // A key outside the field does nothing, even with the dialog visible.
        frame(&ctx, key(egui::Key::ArrowUp), &mut draw);
        let field = registry::rect_of("dialog:widget:Instances").expect("count field has a rect");
        let at = field.left_center() + egui::vec2(16.0, 0.0);
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        frame(&ctx, key(arrow), &mut draw);
        assert_eq!(count, expected, "{initial} with {arrow:?}");
    }
}

/// A count's step arrows stand inside the editor, which asks for the text cursor across its
/// whole rect, so the arrows showed an I-beam and read as part of the text. They are not text:
/// the pointer over one is the ordinary cursor, whether it can step or not, and the number
/// beside them is still typed.
#[test]
fn count_step_arrows_do_not_take_the_text_cursor() {
    for value in ["5", "1"] {
        let ctx = crate::test_support::context();
        let eval = |text: &str| text.trim().parse::<f64>().ok();
        let mut count = value.to_string();
        let mut draw = |ui: &mut Ui| {
            count_row(ui, "Instances", &mut count, &Count { min: 1, max: 10, eval: &eval });
        };
        frame(&ctx, vec![], &mut draw);
        let at = |name: &str| registry::handle_at(&format!("dialog:Instances {name}")).unwrap_or_else(|| panic!("{name} has a handle"));
        let (above, below) = (at("up"), at("down"));
        let field = registry::rect_of("dialog:widget:Instances").expect("the field has a rect");
        // The first frame registers the rects; the second reads the cursor they ask for. At 1 the
        // down arrow is dimmed and the up arrow can still step: neither is text either way.
        for (pos, which) in [(above, "up"), (below, "down")] {
            frame_cursor(&ctx, pos, &mut draw);
            assert_eq!(frame_cursor(&ctx, pos, &mut draw), egui::CursorIcon::Default, "{value}: the {which} arrow");
        }
        let text = egui::pos2(field.left() + 2.0, field.center().y);
        frame_cursor(&ctx, text, &mut draw);
        assert_eq!(frame_cursor(&ctx, text, &mut draw), egui::CursorIcon::Text, "{value}: the number is still typed");
        // The enabled arrow still steps when it is clicked.
        frame(&ctx, pointer(above, true), &mut draw);
        frame(&ctx, pointer(above, false), &mut draw);
        assert_eq!(count, if value == "1" { "2" } else { "6" }, "the up arrow steps");
    }
}

// The text fields' right-click menu (#8875).

use super::super::text_menu::{self, Edit, Field, State, TEST_CLIPBOARD};
use std::cell::{Cell, RefCell};

/// A frame of the kit harness that hands back its output (copied text, the menu's handles).
fn menu_frame(ctx: &egui::Context, events: Vec<egui::Event>, mut add: impl FnMut(&mut Ui)) -> egui::FullOutput {
    registry::clear_handles();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 400.0))),
        events,
        focused: true,
        ..Default::default()
    };
    crate::test_support::raw_frame(ctx, input, |ui| {
        ui.set_width(280.0);
        scope(ui, &mut add);
    })
}

fn right(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton { pos, button: egui::PointerButton::Secondary, pressed, modifiers: Default::default() },
    ]
}

/// Right-click at `at`: the menu is open after it, laid out (a popup's first frame only sizes it).
fn right_click(ctx: &egui::Context, at: egui::Pos2, add: &mut impl FnMut(&mut Ui)) {
    menu_frame(ctx, right(at, true), &mut *add);
    menu_frame(ctx, right(at, false), &mut *add);
    menu_frame(ctx, vec![], &mut *add);
}

/// Click the menu row `row` (`text_paste`, ...); returns what the click put on the clipboard.
fn pick(ctx: &egui::Context, row: &str, add: &mut impl FnMut(&mut Ui)) -> Vec<String> {
    let at = registry::handle_at(&format!("menu:{row}")).unwrap_or_else(|| panic!("the menu shows {row}"));
    menu_frame(ctx, pointer(at, true), &mut *add);
    let output = menu_frame(ctx, pointer(at, false), &mut *add);
    let copied = output
        .platform_output
        .commands
        .iter()
        .filter_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None })
        .collect();
    // One more frame: the field shows the focus the menu gave back.
    menu_frame(ctx, vec![], &mut *add);
    copied
}

fn select(ctx: &egui::Context, id: egui::Id, from: usize, to: usize) {
    let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(from), egui::text::CCursor::new(to))));
    state.store(ctx, id);
}

fn selection(ctx: &egui::Context, id: egui::Id) -> Option<(usize, usize)> {
    let range = egui::text_edit::TextEditState::load(ctx, id)?.cursor.char_range()?;
    let [a, b] = range.sorted_cursors();
    Some((a.index.0, b.index.0))
}

fn set_clipboard(text: Option<&str>) {
    TEST_CLIPBOARD.with(|c| *c.borrow_mut() = text.map(str::to_owned));
}

#[test]
fn a_right_click_on_every_kind_of_text_field_opens_its_menu() {
    set_clipboard(None);
    for case in ["expression", "plain", "cell", "placement", "canvas", "password", "multiline", "area", "message", "read-only", "inline"] {
        let ctx = crate::test_support::context();
        let value = RefCell::new("12 mm".to_owned());
        let rect = Cell::new(egui::Rect::NOTHING);
        let mut draw = |ui: &mut Ui| {
            let id = ui.scope_id().with(case);
            let value = &mut *value.borrow_mut();
            rect.set(match case {
                "expression" | "plain" => super::editor(ui, value, "", case == "expression").2.rect,
                "cell" => cell_editor(ui, id, value, "", false).rect,
                "placement" => placement_field(ui, id, value, "").rect,
                "canvas" => canvas_value_field(ui, id, value, false, "").rect,
                "password" => password_field(ui, id, value, "").rect,
                "multiline" => multiline_text_field(ui, "Text", id, value).rect,
                "area" => text_area(ui, "Text", id, value, 3, 100).rect,
                "message" => message_field(ui, id, value, "").rect,
                "read-only" => read_only_text(ui, "12 mm").rect,
                _ => inline_name(ui, egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(200.0, 22.0)), id, value).rect,
            });
        };
        menu_frame(&ctx, vec![], &mut draw);
        assert!(registry::handle_at("menu:text_paste").is_none(), "{case}: no menu before the click");
        right_click(&ctx, rect.get().center(), &mut draw);
        for row in ["text_cut", "text_copy", "text_paste", "text_select_all"] {
            assert!(registry::handle_at(&format!("menu:{row}")).is_some(), "{case}: the menu shows {row}");
        }
        assert_eq!(*value.borrow(), "12 mm", "{case}: opening the menu changes nothing");
    }
}

/// The text menu names its four keys the way the platform names them, like every other menu:
/// Cmd on a Mac, Ctrl elsewhere (the shared chord label, not a literal Ctrl).
#[test]
fn the_text_menu_names_its_keys_as_the_platform_names_them() {
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("text_menu_chord_labels");
    let value = RefCell::new("12 mm".to_owned());
    let rect = Cell::new(egui::Rect::NOTHING);
    let mut draw = |ui: &mut Ui| {
        rect.set(cell_editor(ui, id, &mut value.borrow_mut(), "", false).rect);
    };
    menu_frame(&ctx, vec![], &mut draw);
    right_click(&ctx, rect.get().center(), &mut draw);
    let output = menu_frame(&ctx, vec![], &mut draw);
    let texts: Vec<String> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_string()),
            _ => None,
        })
        .collect();
    for chord in ["Ctrl+X", "Ctrl+C", "Ctrl+V", "Ctrl+A"] {
        let named = chord_label(chord);
        assert!(texts.contains(&named), "the menu draws {chord} as {named}: {texts:?}");
    }
}

#[test]
fn paste_inserts_at_the_cursor_and_replaces_the_selection() {
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("paste_dimension");
    let value = RefCell::new("12 mm".to_owned());
    let rect = Cell::new(egui::Rect::NOTHING);
    let changed = Cell::new(false);
    let mut draw = |ui: &mut Ui| {
        let r = cell_editor(ui, id, &mut value.borrow_mut(), "", false);
        rect.set(r.rect);
        changed.set(changed.get() | r.changed());
    };
    menu_frame(&ctx, vec![], &mut draw);
    menu_frame(&ctx, pointer(rect.get().center(), true), &mut draw);
    menu_frame(&ctx, pointer(rect.get().center(), false), &mut draw);
    assert!(ctx.memory(|m| m.has_focus(id)));
    select(&ctx, id, 2, 2);
    menu_frame(&ctx, vec![], &mut draw);
    set_clipboard(Some("3"));
    let end = egui::pos2(rect.get().right() - 2.0, rect.get().center().y);
    right_click(&ctx, end, &mut draw);
    // A right press moves the caret, as a left press does: to the end of the text here.
    assert_eq!(selection(&ctx, id), Some((5, 5)));
    select(&ctx, id, 2, 2);
    assert!(pick(&ctx, "text_paste", &mut draw).is_empty(), "Paste copies nothing");
    assert_eq!(*value.borrow(), "123 mm", "Paste inserts the clipboard's text at the caret");
    assert!(changed.get(), "the caller sees the paste as a change");
    assert_eq!(selection(&ctx, id), Some((3, 3)), "the caret follows the pasted text");
    assert!(ctx.memory(|m| m.has_focus(id)), "the field keeps the focus, so it neither commits nor closes");

    // Select all, then right-click inside the selection: it stays, and Paste replaces it.
    right_click(&ctx, rect.get().center(), &mut draw);
    pick(&ctx, "text_select_all", &mut draw);
    assert_eq!(selection(&ctx, id), Some((0, 6)));
    set_clipboard(Some("4 mm\r\n"));
    right_click(&ctx, rect.get().center(), &mut draw);
    assert_eq!(selection(&ctx, id), Some((0, 6)), "a right press inside the selection keeps it");
    pick(&ctx, "text_paste", &mut draw);
    assert_eq!(*value.borrow(), "4 mm ", "Paste replaces the selection; each line ending becomes one space");
    set_clipboard(None);
}

#[test]
fn single_line_paste_normalizes_each_line_ending_to_one_space() {
    for ending in ["\r\n", "\n", "\r"] {
        let clip = format!("尺寸{ending}🙂");
        let mut text = String::new();
        let inserted = egui::TextBuffer::insert_text(&mut super::SingleLineBuffer(&mut text), &clip, egui::text::CharIndex(0));
        assert_eq!(text, "尺寸 🙂", "keyboard paste with {ending:?}");
        assert_eq!(inserted, 4);

        let mut text = String::new();
        let done = text_menu::apply(&mut text, None, Edit::Paste, Some(&clip), Field::LINE);
        assert_eq!(text, "尺寸 🙂", "menu paste with {ending:?}");
        assert_eq!(done.range.primary.index.0, 4);
        assert!(done.changed);
    }
}

#[test]
fn copy_and_cut_put_the_selection_on_the_clipboard() {
    set_clipboard(None);
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("copy_cut");
    let value = RefCell::new("width + 2 mm".to_owned());
    let rect = Cell::new(egui::Rect::NOTHING);
    let mut draw = |ui: &mut Ui| rect.set(cell_editor(ui, id, &mut value.borrow_mut(), "", false).rect);
    menu_frame(&ctx, vec![], &mut draw);
    menu_frame(&ctx, pointer(rect.get().center(), true), &mut draw);
    menu_frame(&ctx, pointer(rect.get().center(), false), &mut draw);
    select(&ctx, id, 0, 12);
    menu_frame(&ctx, vec![], &mut draw);
    right_click(&ctx, rect.get().center(), &mut draw);
    assert_eq!(pick(&ctx, "text_copy", &mut draw), ["width + 2 mm"]);
    assert_eq!(*value.borrow(), "width + 2 mm", "Copy leaves the text");
    select(&ctx, id, 0, 5);
    menu_frame(&ctx, vec![], &mut draw);
    // The press lands inside "width", the first characters at the field's left.
    right_click(&ctx, egui::pos2(rect.get().left() + 12.0, rect.get().center().y), &mut draw);
    assert_eq!(pick(&ctx, "text_cut", &mut draw), ["width"]);
    assert_eq!(*value.borrow(), " + 2 mm", "Cut removes the selection");
    assert_eq!(selection(&ctx, id), Some((0, 0)));
}

#[test]
fn the_menu_offers_only_what_the_field_and_its_selection_allow() {
    set_clipboard(Some("5"));
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("nothing_selected");
    let value = RefCell::new("12".to_owned());
    let rect = Cell::new(egui::Rect::NOTHING);
    let mut draw = |ui: &mut Ui| rect.set(cell_editor(ui, id, &mut value.borrow_mut(), "", false).rect);
    menu_frame(&ctx, vec![], &mut draw);
    // No selection: Cut and Copy do nothing.
    right_click(&ctx, rect.get().center(), &mut draw);
    assert!(pick(&ctx, "text_copy", &mut draw).is_empty());
    right_click(&ctx, rect.get().center(), &mut draw);
    assert!(pick(&ctx, "text_cut", &mut draw).is_empty());
    assert_eq!(*value.borrow(), "12");

    // Read-only text: Paste leaves it as it is; Select All and Copy still work.
    let ctx = crate::test_support::context();
    let rect = Cell::new(egui::Rect::NOTHING);
    let mut draw = |ui: &mut Ui| rect.set(read_only_text(ui, "report line").rect);
    menu_frame(&ctx, vec![], &mut draw);
    right_click(&ctx, rect.get().center(), &mut draw);
    pick(&ctx, "text_paste", &mut draw);
    right_click(&ctx, rect.get().center(), &mut draw);
    pick(&ctx, "text_select_all", &mut draw);
    right_click(&ctx, rect.get().center(), &mut draw);
    assert_eq!(pick(&ctx, "text_copy", &mut draw), ["report line"]);
    set_clipboard(None);

    let on = |state: State| Edit::ALL.map(|e| text_menu::enabled(e, state));
    let all = State { editable: true, selected: true, secret: false, pastable: true, text: true };
    assert_eq!(on(all), [true; 4]);
    assert_eq!(on(State { selected: false, ..all }), [false, false, true, true], "nothing selected");
    assert_eq!(on(State { editable: false, ..all }), [false, true, false, true], "read-only or disabled");
    assert_eq!(on(State { secret: true, ..all }), [false, false, true, true], "a password is never copied");
    assert_eq!(on(State { pastable: false, ..all }), [true, true, false, true], "an empty clipboard");
    assert_eq!(on(State::default()), [false; 4], "an empty read-only field");

    // The edits themselves, on the buffer.
    let mut text = "abcdef".to_owned();
    let range = |a: usize, b: usize| Some(egui::text::CCursorRange::two(egui::text::CCursor::new(a), egui::text::CCursor::new(b)));
    let done = text_menu::apply(&mut text, range(1, 3), Edit::Paste, Some("XYZ"), Field::LINE.limited(6));
    assert_eq!((text.as_str(), done.changed), ("aXYdef", true), "Paste replaces the selection within the character limit");
    let done = text_menu::apply(&mut text, range(40, 90), Edit::Cut, None, Field::LINE);
    assert_eq!((text.as_str(), done.copied), ("aXYdef", None), "a stale selection past the end selects nothing");
    let done = text_menu::apply(&mut text, range(0, 2), Edit::Copy, None, Field { secret: true, ..Field::LINE });
    assert_eq!(done.copied, None, "a password is never copied");
    let done = text_menu::apply(&mut text, None, Edit::Paste, Some("a\nb"), Field::LINES);
    assert_eq!(text, "aXYdefa\nb", "without a caret Paste appends; a multiline field keeps line breaks");
    assert!(done.changed);
}

#[test]
fn a_right_click_on_a_value_box_over_the_canvas_does_not_reach_the_canvas() {
    set_clipboard(None);
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("canvas_box");
    let value = RefCell::new("20".to_owned());
    let (field, canvas_menu) = (Cell::new(egui::Rect::NOTHING), Cell::new(false));
    let mut draw = |ui: &mut Ui| {
        // The viewport: a right-click on it opens its own menu.
        let canvas = ui.allocate_rect(ui.max_rect(), egui::Sense::click_and_drag());
        canvas_menu.set(canvas_menu.get() | canvas.secondary_clicked());
        let ctx = ui.ctx().clone();
        let area = Container::new(&ctx, Surface::Canvas).area(egui::Id::unique("canvas_box_area"));
        area.fixed_pos(egui::pos2(60.0, 60.0)).order(egui::Order::Foreground).show(&ctx, |ui| {
            field.set(canvas_value_field(ui, id, &mut value.borrow_mut(), false, "").rect);
        });
    };
    menu_frame(&ctx, vec![], &mut draw);
    menu_frame(&ctx, vec![], &mut draw);
    right_click(&ctx, field.get().center(), &mut draw);
    assert!(registry::handle_at("menu:text_paste").is_some(), "the value box's menu opens");
    assert!(!canvas_menu.get(), "the canvas does not see the right-click");
    menu_frame(&ctx, key(egui::Key::Escape), &mut draw);
    menu_frame(&ctx, vec![], &mut draw);
    right_click(&ctx, egui::pos2(250.0, 300.0), &mut draw);
    assert!(canvas_menu.get(), "a right-click beside the box still reaches the canvas");
    assert!(registry::handle_at("menu:text_paste").is_none(), "and opens no text menu");
}

#[test]
fn keyboard_text_menu_refreshes_clipboard_once_per_opening() {
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("keyboard_clipboard");
    let value = RefCell::new(String::new());
    let mut draw = |ui: &mut Ui| {
        cell_editor(ui, id, &mut value.borrow_mut(), "", false);
    };
    menu_frame(&ctx, vec![], &mut draw);
    ctx.memory_mut(|memory| memory.request_focus(id));
    for text in ["first", "second"] {
        set_clipboard(Some(text));
        select(&ctx, id, 0, value.borrow().chars().count());
        let modifiers = egui::Modifiers::SHIFT;
        let events = vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key { key: egui::Key::F10, physical_key: None, pressed: true, repeat: false, modifiers },
            egui::Event::Key { key: egui::Key::F10, physical_key: None, pressed: false, repeat: false, modifiers },
        ];
        registry::clear_handles();
        crate::test_support::raw_frame(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 400.0))),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| {
                ui.set_width(280.0);
                scope(ui, draw);
            },
        );
        // The open menu uses its snapshot, even if another app changes the clipboard.
        set_clipboard(Some("changed while open"));
        menu_frame(&ctx, vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)], &mut draw);
        pick(&ctx, "text_paste", &mut draw);
        assert_eq!(*value.borrow(), text, "each keyboard opening refreshes the snapshot");
    }
}

#[test]
fn esc_closes_the_text_menu_alone() {
    set_clipboard(None);
    let ctx = crate::test_support::context();
    let id = egui::Id::unique("esc_dimension");
    let value = RefCell::new("12".to_owned());
    let (rect, owner_saw_esc, open) = (Cell::new(egui::Rect::NOTHING), Cell::new(false), Cell::new(false));
    let mut draw = |ui: &mut Ui| {
        rect.set(cell_editor(ui, id, &mut value.borrow_mut(), "", false).rect);
        // What an expression field's completion asks, right after the field.
        open.set(text_menu::menu_open(ui.ctx(), id));
        // A sketch dimension's box cancels on Esc.
        owner_saw_esc.set(owner_saw_esc.get() | ui.input(|i| i.key_pressed(egui::Key::Escape)));
    };
    menu_frame(&ctx, vec![], &mut draw);
    menu_frame(&ctx, pointer(rect.get().center(), true), &mut draw);
    menu_frame(&ctx, pointer(rect.get().center(), false), &mut draw);
    right_click(&ctx, rect.get().center(), &mut draw);
    assert!(open.get(), "an expression field's suggestions wait while the menu is open");
    menu_frame(&ctx, key(egui::Key::Escape), &mut draw);
    menu_frame(&ctx, vec![], &mut draw);
    assert!(registry::handle_at("menu:text_paste").is_none(), "Esc closes the menu");
    assert!(!open.get(), "and the suggestions may show again");
    assert!(!owner_saw_esc.get(), "the field's owner doesn't see the Esc that closed the menu");
    assert!(ctx.memory(|m| m.has_focus(id)), "and the field keeps the focus");
    menu_frame(&ctx, key(egui::Key::Escape), &mut draw);
    assert!(owner_saw_esc.get(), "with the menu closed, Esc reaches the owner again");
}

#[test]
fn bounded_dropdown_focus_announces_full_selected_source_with_a_nonempty_accessible_label() {
    use std::cell::Cell;
    fn visible_text(shape: &egui::Shape, clip: egui::Rect, value: &str) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.text() == value && clip.contains(text.pos),
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| visible_text(shape, clip, value)),
            _ => false,
        }
    }
    let long_source = "CPU retained image with a complete captured shot name that exceeds the bounded toolbar width";
    for variant in ["bounded", "regular", "compact", "outside"] {
        let current = if variant == "bounded" { long_source } else { "Add Light" };
        for labelled in [false, true] {
            let ctx = crate::test_support::context();
            ctx.enable_accesskit();
            let id = Cell::new(None);
            let focus = Cell::new(false);
            let rect = Cell::new(egui::Rect::NOTHING);
            let chosen = Cell::new(false);
            let mut draw = |ui: &mut Ui| {
                let picker = |ui: &mut Ui| {
                    if focus.get() {
                        // Give the real widget focus during this frame, before its
                        // native and kit metadata are emitted. No synthetic event.
                        ui.memory_mut(|memory| memory.request_focus(id.get().expect("the first frame captures the picker ID")));
                    }
                    let choices = |ui: &mut Ui| {
                        if list_picker(ui, "source", current, true).clicked() {
                            chosen.set(true);
                            ui.close();
                        }
                    };
                    let response = match variant {
                        "bounded" => bounded_dropdown_menu(ui, "accessible_bounded_source", current, 120.0, choices),
                        "regular" => dropdown_menu(ui, "accessible_regular_source", current, choices),
                        "compact" => compact_dropdown_menu(ui, "accessible_compact_source", current, choices),
                        _ => dropdown_menu_with_close_behavior(
                            ui,
                            "accessible_outside_source",
                            current,
                            egui::PopupCloseBehavior::CloseOnClickOutside,
                            choices,
                        ),
                    };
                    id.set(Some(response.id));
                    rect.set(response.rect);
                };
                if labelled {
                    row(ui, "Retained source", picker);
                } else {
                    picker(ui);
                }
            };
            menu_frame(&ctx, vec![], &mut draw);
            let initial_rect = rect.get();
            focus.set(true);
            let output = menu_frame(&ctx, vec![], &mut draw);
            assert!(ctx.memory(|memory| memory.has_focus(id.get().unwrap())));
            let event = output.platform_output.events.last().expect("focusing the actual picker must announce its value");
            assert!(matches!(event, egui::output::OutputEvent::FocusGained(_)), "the final announcement must describe actual focus: {event:?}");
            let info = event.widget_info();
            assert_eq!(info.role, egui::Role::ComboBox);
            assert!(info.enabled);
            let expected = if labelled { solidcraft_ui_text::tr_label("Retained source") } else { current };
            assert_eq!(info.label.as_deref(), Some(expected));
            assert!(!info.label.as_deref().unwrap().trim().is_empty());
            assert_eq!(
                info.current_text_value.as_deref(),
                Some(current),
                "the visual ellipsis cannot replace the full selected source in focus metadata"
            );
            let update = output.platform_output.accesskit_update.as_ref().expect("the native accessibility tree must describe the focused picker");
            let pickers: Vec<_> = update.nodes.iter().filter(|(_, node)| node.role() == egui::accesskit::Role::ComboBox).collect();
            assert_eq!(pickers.len(), 1, "the real picker has one native accessibility node");
            let node = &pickers[0].1;
            assert_eq!(node.label(), Some(expected));
            assert_eq!(node.value(), Some(current), "the native screen reader receives the complete selected source");
            assert!(!node.is_disabled());
            if variant != "bounded" {
                assert!(
                    output.shapes.iter().any(|shape| visible_text(&shape.shape, shape.clip_rect, current)),
                    "the accessible bare/row picker value is also the actual visible control text"
                );
            }
            assert_eq!(rect.get(), initial_rect, "accessibility focus leaves the actual dropdown layout unchanged");
            assert!(!chosen.get(), "focus cannot select an action");
            if !labelled {
                // egui's simple TTS description reads ComboBox labels; its native
                // AccessKit tree above also carries the separate selected value.
                assert!(output.platform_output.events_description().contains(current));
            }
            // The same real control remains clickable and its choice closes under
            // either dismissal policy. No test-synthesized accessibility event.
            focus.set(false);
            menu_frame(&ctx, pointer(rect.get().center(), true), &mut draw);
            menu_frame(&ctx, pointer(rect.get().center(), false), &mut draw);
            menu_frame(&ctx, vec![], &mut draw);
            assert!(egui::ComboBox::is_open(&ctx, id.get().unwrap()), "{variant}: actual dropdown opens");
            let choice = registry::handle_at("dialog:list:source").expect("the actual popup choice is visible");
            menu_frame(&ctx, pointer(choice, true), &mut draw);
            menu_frame(&ctx, pointer(choice, false), &mut draw);
            menu_frame(&ctx, vec![], &mut draw);
            assert!(chosen.get(), "{variant}: actual pointer activates the chosen action");
            assert!(!egui::ComboBox::is_open(&ctx, id.get().unwrap()), "{variant}: accepted action closes its popup");
            assert_eq!(rect.get(), initial_rect, "choice activation keeps the actual control geometry");
        }
    }
}

#[test]
fn a_sign_typed_into_a_track_field_counts_from_the_value_the_edit_began_with() {
    // Typed a key at a time, as a person types: the field reads its text at each key and on Enter.
    for (typed, expected) in [("+30", 37.0), ("-2", 5.0), ("0-5", -5.0), ("12", 12.0), ("+1.5+1", 9.5)] {
        let ctx = context();
        let value = std::cell::Cell::new(7.0);
        let rect = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut draw = |ui: &mut Ui| {
            let mut v = value.get();
            rect.set(super::track_number(ui, &mut v, 0.1, 2).rect);
            value.set(v);
        };
        frame(&ctx, vec![], &mut draw);
        // A click (no drag) focuses the field with its text selected, so typing replaces it.
        frame(&ctx, pointer(rect.get().center(), true), &mut draw);
        frame(&ctx, pointer(rect.get().center(), false), &mut draw);
        for c in typed.chars() {
            frame(&ctx, vec![egui::Event::Text(c.to_string())], &mut draw);
        }
        frame(&ctx, key(egui::Key::Enter), &mut draw);
        frame(&ctx, vec![], &mut draw);
        assert_eq!(value.get(), expected, "{typed}");
    }
}

#[test]
fn a_track_number_adds_up_and_a_sign_adds_to_the_value_now() {
    let typed = super::relative_number;
    assert_eq!(typed("1200", 5.0), Some(1200.0));
    assert_eq!(typed("+30", 100.0), Some(130.0));
    assert_eq!(typed(" -30 ", 100.0), Some(70.0));
    assert_eq!(typed("\u{2212}2,5", 10.0), Some(7.5));
    assert_eq!(typed("0-5", 100.0), Some(-5.0));
    assert_eq!(typed("1e-3+1", 0.0), Some(1.001));
    assert_eq!(typed("abc", 1.0), None);
    // A fraction or mixed number is one term: its space is not dropped ("11/2" would be 5.5).
    assert_eq!(typed("1 1/2", 7.0), Some(1.5));
    assert_eq!(typed("3/4", 7.0), Some(0.75));
    assert_eq!(typed("+1 1/2", 1.0), Some(2.5));
    assert_eq!(typed("- 1/2", 1.0), Some(0.5));
    assert_eq!(typed("1 1/2 + 1/4", 0.0), Some(1.75));
    assert_eq!(typed("2 -1 1/2", 0.0), Some(0.5));
    assert_eq!(typed("1 000", 0.0), Some(1000.0));
    assert_eq!(typed("1 1 1/2", 0.0), None);
}

#[test]
fn a_mixed_number_typed_into_a_track_field_is_stored_as_its_value() {
    for (typed, expected) in [("1 1/2", 1.5), ("3/4", 0.75), ("1 000", 1000.0)] {
        let ctx = context();
        let value = std::cell::Cell::new(7.0);
        let rect = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut draw = |ui: &mut Ui| {
            let mut v = value.get();
            rect.set(super::track_number(ui, &mut v, 0.1, 2).rect);
            value.set(v);
        };
        frame(&ctx, vec![], &mut draw);
        // A click (no drag) focuses the field with its text selected, so typing replaces it.
        frame(&ctx, pointer(rect.get().center(), true), &mut draw);
        frame(&ctx, pointer(rect.get().center(), false), &mut draw);
        frame(&ctx, vec![egui::Event::Text(typed.into())], &mut draw);
        frame(&ctx, key(egui::Key::Enter), &mut draw);
        frame(&ctx, vec![], &mut draw);
        assert_eq!(value.get(), expected, "{typed}");
    }
}

#[test]
fn dropdown_marks_response_changed_only_when_selection_changes() {
    for variant in ["choice_row", "dropdown_icons", "dropdown_previews"] {
        let ctx = crate::test_support::context();
        let selected = std::cell::Cell::new(0usize);
        let changed = std::cell::Cell::new(false);
        let mut draw = |ui: &mut Ui| {
            let mut value = selected.get();
            let response = match variant {
                "choice_row" => crate::choice_row(ui, "Kind", "kind", &mut value, &["A", "B"]),
                "dropdown_icons" => row(ui, "Kind", |ui| super::dropdown_icons(ui, "kind_icons", &mut value, &[("A", "a"), ("B", "b")])),
                _ => row(ui, "Kind", |ui| super::dropdown_previews(ui, "kind_previews", &mut value, &["A", "B"], |_, _| {})),
            };
            selected.set(value);
            changed.set(response.changed());
        };
        frame(&ctx, vec![], &mut draw);
        assert!(!changed.get(), "{variant}: idle frame must not report changed");

        // Opening the popup and picking the already-selected option must not report changed.
        let trigger = registry::handle_at("dialog:Kind").unwrap();
        frame(&ctx, pointer(trigger, true), &mut draw);
        frame(&ctx, pointer(trigger, false), &mut draw);
        frame(&ctx, vec![], &mut draw);
        assert!(!changed.get(), "{variant}: opening the dropdown must not report changed");
        let option_a = registry::handle_at("dialog:Kind:A").unwrap();
        frame(&ctx, pointer(option_a, true), &mut draw);
        frame(&ctx, pointer(option_a, false), &mut draw);
        assert!(!changed.get(), "{variant}: re-picking the active option must not report changed");
        assert_eq!(selected.get(), 0, "{variant}: active option stays selected");
        frame(&ctx, vec![], &mut draw);

        // Re-opening and picking a different option must mark the returned Response changed.
        if registry::handle_at("dialog:Kind:B").is_none() {
            let trigger = registry::handle_at("dialog:Kind").unwrap();
            frame(&ctx, pointer(trigger, true), &mut draw);
            frame(&ctx, pointer(trigger, false), &mut draw);
            frame(&ctx, vec![], &mut draw);
        }
        let option_b = registry::handle_at("dialog:Kind:B").unwrap();
        frame(&ctx, pointer(option_b, true), &mut draw);
        frame(&ctx, pointer(option_b, false), &mut draw);
        assert!(changed.get(), "{variant}: picking a different option must mark response changed");
        assert_eq!(selected.get(), 1, "{variant}: picked option updates selected index");

        frame(&ctx, vec![], &mut draw);
        assert!(!changed.get(), "{variant}: subsequent idle frame clears changed");
    }
}

#[test]
fn a_typed_fraction_or_mixed_number_is_its_value() {
    use super::parse_number;
    assert_eq!(parse_number("3/4"), Some(0.75));
    assert_eq!(parse_number(" 3 / 4 "), None, "a fraction is written together");
    assert_eq!(parse_number("1 1/2"), Some(1.5));
    assert_eq!(parse_number("-1 1/2"), Some(-1.5));
    assert_eq!(parse_number("\u{2212}3/8"), Some(-0.375));
    assert_eq!(parse_number("0,5/2"), Some(0.25), "a decimal comma still works in a part");
    for bad in ["3/0", "3/", "/4", "1/2/3", "1 1 1/2", "1/2 1", "1 -1/2", "a/b"] {
        assert_eq!(parse_number(bad), None, "{bad}");
    }
    // Plain numbers are as before.
    assert_eq!(parse_number("1 000"), Some(1000.0));
    assert_eq!(parse_number("2,5"), Some(2.5));
}

/// Lengths shown in a design unit as SolidCraft shows them: `scale` units per millimetre,
/// `decimals` places, a bare number read in that unit.
struct DisplayUnits {
    scale: f64,
    unit: &'static str,
}

impl Expressions for DisplayUnits {
    fn is_literal(&self, text: &str) -> bool {
        parse_number(text).is_some()
    }

    fn is_unit(&self, unit: &str) -> bool {
        unit.trim().is_empty()
    }

    fn complete(&self, _: &mut Ui, _: &egui::Response, _: &mut String) -> bool {
        false
    }

    fn unit_scale(&self, _: &str) -> (f64, &'static str) {
        (self.scale, self.unit)
    }

    fn length_number(&self, mm: f64, _: &str, decimals: u8) -> String {
        format!("{:.*}", usize::from(decimals), mm * self.scale)
    }

    fn parse_length_mm(&self, text: &str, scale: f64) -> Option<f64> {
        parse_number(text).map(|number| number / scale)
    }
}

/// Click a number field, do `edit` to it (text, `<end>`, `<back>`, `<up>` or `<down>`), then leave it with Enter. Returns the value after
/// and whether any frame reported it changed.
fn edit_number(value: f64, add: impl Fn(&mut Ui, &mut f64) -> egui::Response, handle: &str, edit: &[&str]) -> (f64, bool) {
    edit_number_in(crate::test_support::context(), value, add, handle, edit)
}

fn edit_number_in(ctx: egui::Context, value: f64, add: impl Fn(&mut Ui, &mut f64) -> egui::Response, handle: &str, edit: &[&str]) -> (f64, bool) {
    let mut value = value;
    let mut changed = false;
    let mut draw = |ui: &mut Ui| {
        row(ui, "Value", |ui| {
            changed |= add(ui, &mut value).changed();
        });
    };
    frame(&ctx, vec![], &mut draw);
    let at = registry::rect_of(handle).unwrap_or_else(|| panic!("{handle}")).center();
    frame(&ctx, pointer(at, true), &mut draw);
    frame(&ctx, pointer(at, false), &mut draw);
    frame(&ctx, vec![], &mut draw);
    assert!(ctx.memory(|m| m.focused().is_some()), "{handle}: the click puts the keyboard in the field");
    for text in edit {
        let events = match *text {
            "<end>" => key(egui::Key::End),
            "<back>" => key(egui::Key::Backspace),
            "<up>" => key(egui::Key::ArrowUp),
            "<down>" => key(egui::Key::ArrowDown),
            text => vec![egui::Event::Text(text.into())],
        };
        frame(&ctx, events, &mut draw);
    }
    for events in [key(egui::Key::Enter), vec![], vec![], vec![]] {
        frame(&ctx, events, &mut draw);
    }
    assert!(ctx.memory(|m| m.focused().is_none()), "{handle}: Enter leaves the field");
    (value, changed)
}

fn units_context(scale: f64, unit: &'static str) -> egui::Context {
    let ctx = crate::test_support::context();
    install_expressions(&ctx, std::sync::Arc::new(DisplayUnits { scale, unit }));
    ctx
}

/// Reported by the CamCraft developers: in inches, selecting a length field set it to its
/// rounded display (10 mm shown as 0.3937 in became 9.99998 mm) and reported an edit.
/// Selecting and leaving it, or typing the shown text back, keeps the exact value.
#[test]
fn selecting_a_length_shown_rounded_keeps_its_exact_value_and_reports_no_change() {
    let inches = 1.0 / 25.4;
    let length = |ui: &mut Ui, value: &mut f64| length_field(ui, value, "in", 4);
    let bounded = |ui: &mut Ui, value: &mut f64| bounded_length_field(ui, value, "in", 4, 0.0..=1000.0, 0.1);
    for (name, add) in [("length", &length as &dyn Fn(&mut Ui, &mut f64) -> egui::Response), ("bounded", &bounded)] {
        let run = |edit: &[&str]| edit_number_in(units_context(inches, "in"), 10.0, add, "dialog:length:Value", edit);
        assert_eq!(run(&[]), (10.0, false), "{name}: select and leave");
        assert_eq!(run(&["0.3937"]), (10.0, false), "{name}: the shown text typed over itself");
        assert_eq!(run(&["<end>", "<back>", "7"]).0, 10.0, "{name}: an edit undone by hand gives the exact value back");
        let (typed, changed) = run(&["0.5"]);
        assert!((typed - 12.7).abs() < 1e-9 && changed, "{name}: a typed length is read in inches: {typed}");
    }
}

/// The same in millimetres: 0.123456 mm shown with three decimals stays 0.123456 mm.
#[test]
fn selecting_a_metric_length_shown_rounded_keeps_its_exact_value() {
    let add = |ui: &mut Ui, value: &mut f64| length_field(ui, value, "mm", 3);
    let run = |ctx: egui::Context, edit: &[&str]| edit_number_in(ctx, 0.123456, add, "dialog:length:Value", edit);
    assert_eq!(run(units_context(1.0, "mm"), &[]), (0.123456, false));
    assert_eq!(run(units_context(1.0, "mm"), &["0.123"]), (0.123456, false));
    // A host without expressions shows plain millimetres.
    assert_eq!(run(crate::test_support::context(), &[]), (0.123456, false));
    let (typed, changed) = run(units_context(1.0, "mm"), &["0.2"]);
    assert!((typed - 0.2).abs() < 1e-12 && changed, "{typed}");
}

/// Every kit number field keeps an exact value its display rounds when it is only selected.
#[test]
fn selecting_any_number_field_keeps_a_value_its_display_rounds() {
    let exact = 0.123456789;
    let cases: [(&str, &str, &dyn Fn(&mut Ui, &mut f64) -> egui::Response); 4] = [
        ("scalar", "dialog:scalar:Value", &|ui, value| scalar_field(ui, value, 0.0..=1.0)),
        ("angle", "dialog:angle:Value", &|ui, value| angle_field(ui, value)),
        ("fraction", "dialog:fraction:Value", &|ui, value| fraction_field(ui, value)),
        ("number", "dialog:widget:Value", &|ui, value| number_field(ui, value, 0.0..=1.0, 0.01, "")),
    ];
    for (name, handle, add) in cases {
        assert_eq!(edit_number(exact, add, handle, &[]), (exact, false), "{name}");
    }
}

/// An arrow-key step is kept when the field is left, even where its text is the text the field
/// showed when it was selected (0.123456789 shows as 0.12; up then down is 0.12 exactly).
#[test]
fn an_arrow_key_step_back_to_the_shown_text_is_kept() {
    let add = |ui: &mut Ui, value: &mut f64| fraction_field(ui, value);
    let (stepped, changed) = edit_number(0.123456789, add, "dialog:fraction:Value", &["<up>", "<down>"]);
    assert!((stepped - 0.12).abs() < 1e-12 && changed, "{stepped}");
}

/// The number pad edits a value as typing would: a key replaces the selection, Delete takes the
/// selection or the character before the caret, Clear empties it, and offsets are characters.
#[test]
fn number_pad_keys_edit_at_the_caret_like_typing() {
    let key = |text: &str, sel, k| apply_pad_key(text, sel, k);
    // The whole value selected, as the dimension box opens: a digit replaces it.
    assert_eq!(key("25", (0, 2), PadKey::Insert("7")), Some(("7".into(), 1)));
    assert_eq!(key("10", (2, 2), PadKey::Insert(" mm")), Some(("10 mm".into(), 5)));
    assert_eq!(key("2*", (2, 0), PadKey::Insert("3")), Some(("3".into(), 1)), "either order");
    assert_eq!(key("12", (1, 1), PadKey::Backspace), Some(("2".into(), 0)));
    assert_eq!(key("12", (0, 0), PadKey::Backspace), Some(("12".into(), 0)), "nothing before the caret");
    assert_eq!(key("123", (0, 2), PadKey::Backspace), Some(("3".into(), 0)));
    assert_eq!(key("45°", (3, 3), PadKey::Backspace), Some(("45".into(), 2)), "characters, not bytes");
    assert_eq!(key("5", (9, 9), PadKey::Insert("0")), Some(("50".into(), 2)), "a stale caret stays in the text");
    assert_eq!(key("12 mm", (1, 1), PadKey::Clear), Some((String::new(), 0)));
    for k in [PadKey::Enter, PadKey::Cancel, PadKey::Keyboard] {
        assert_eq!(key("1", (1, 1), k), None);
    }
}

/// The pad's keys are big enough for a fingertip at the dimension box's width, and a tap on one
/// reports its key.
#[test]
fn number_pad_keys_are_finger_sized_and_report_their_key() {
    let ctx = context();
    let frame = |events: Vec<egui::Event>| {
        let mut out = (None, egui::Rect::NOTHING);
        let _ = raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
            ui.set_max_width(212.0);
            out = number_pad(ui);
        });
        out
    };
    let pad = frame(vec![]).1;
    assert!(pad.width() >= 200.0 && pad.height() >= 7.0 * 44.0, "{pad:?}");
    // "8" is the second key of the top row.
    let eight = pad.min + egui::vec2(pad.width() * 3.0 / 8.0, 22.0);
    let _ = frame(pointer(eight, true));
    assert_eq!(frame(pointer(eight, false)).0, Some(PadKey::Insert("8")));
}

/// A value box holding the keyboard is a value field the number pad can type into; a plain text
/// cell holding it is not.
#[test]
fn a_focused_value_field_is_known_and_a_text_cell_is_not() {
    let ctx = context();
    let (value_id, text_id) = (egui::Id::unique("pad_value_box"), egui::Id::unique("pad_text_cell"));
    let focused = |id: egui::Id| {
        ctx.memory_mut(|m| m.request_focus(id));
        let (mut value, mut text) = ("10".to_owned(), "Bracket".to_owned());
        let mut seen = None;
        for _ in 0..2 {
            let _ = raw_frame(&ctx, egui::RawInput::default(), |ui| {
                canvas_value_field(ui, value_id, &mut value, false, "");
                cell_editor(ui, text_id, &mut text, "", false);
                seen = focused_value_field(ui.ctx());
            });
        }
        seen
    };
    assert_eq!(focused(value_id), Some(value_id));
    assert_eq!(focused(text_id), None);
}

/// Tab puts the focus ring around a pick field in each of its looks, and Space and Enter click it
/// and leave it the keyboard. A pointer click takes the keyboard off it (#39320).
#[test]
fn a_pick_field_takes_the_keyboard_and_shows_the_focus_ring_in_every_look() {
    for (active, filled) in [(true, true), (true, false), (false, true), (false, false)] {
        let ctx = context();
        let draw = |events: Vec<egui::Event>| {
            let mut response = None;
            let output = raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
                scope(ui, |ui| response = Some(selection_field(ui, "Axis", Selection { active, filled })));
            });
            let response = response.unwrap();
            let ring = egui::Stroke::new(1.5, solidcraft_theme::Tokens::get().accent);
            let ringed = output.shapes.iter().any(|s| {
                matches!(&s.shape, egui::Shape::Rect(r)
                    if r.rect == response.rect && r.stroke == ring && r.stroke_kind == egui::StrokeKind::Middle)
            });
            (response.clicked(), response.has_focus(), ringed, response.rect.center())
        };
        let look = format!("active: {active}, filled: {filled}");
        let (clicked, focused, ringed, at) = draw(vec![]);
        assert_eq!((clicked, focused, ringed), (false, false, false), "{look}: at rest");
        let (clicked, focused, ringed, _) = draw(key(egui::Key::Tab));
        assert_eq!((clicked, focused, ringed), (false, true, true), "{look}: Tab");
        assert!(pick_field_has_focus(&ctx), "{look}");
        for press in [egui::Key::Space, egui::Key::Enter] {
            let (clicked, focused, ringed, _) = draw(key(press));
            assert_eq!((clicked, focused, ringed), (true, true, true), "{look}: {press:?}");
        }
        draw(pointer(at, true));
        let (clicked, focused, ringed, _) = draw(pointer(at, false));
        assert_eq!((clicked, focused, ringed), (true, false, false), "{look}: a pointer click");
        assert!(!pick_field_has_focus(&ctx), "{look}");
    }
}

/// A Tab sent past the pick fields lands on the control after them; Shift+Tab goes back to the field.
#[test]
fn a_tab_past_the_pick_fields_leaves_them_to_shift_tab() {
    let ctx = context();
    let draw = |events: Vec<egui::Event>, past: bool| {
        let mut focus = (false, false);
        let _ = raw_frame(&ctx, egui::RawInput { events, ..Default::default() }, |ui| {
            if past {
                tab_past_pick_fields(ui.ctx());
            }
            scope(ui, |ui| {
                let field = selection_field(ui, "Axis", Selection { active: true, filled: false });
                let next = ui.button("Next");
                focus = (field.has_focus(), next.has_focus());
            });
        });
        focus
    };
    draw(vec![], false);
    assert_eq!(draw(key(egui::Key::Tab), true), (false, true));
    let back = egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::SHIFT };
    draw(vec![back], false);
    assert_eq!(draw(vec![], false), (true, false));
}

struct Headed;
impl SearchRowPainter for Headed {
    fn paint_row(&mut self, _: &mut Ui, _: egui::Rect, _: &SearchOption<'_>, _: egui::Color32) -> SearchRowPaint {
        SearchRowPaint::Fallback
    }
    fn heading(&self, option: &SearchOption<'_>) -> Option<&str> {
        match option.value {
            "none" => None,
            "one" | "two" => Some("First"),
            _ => Some("Second"),
        }
    }
}

/// Says which row is the current one, by its value.
struct CurrentIs(&'static str);
impl SearchRowPainter for CurrentIs {
    fn paint_row(&mut self, _: &mut Ui, _: egui::Rect, _: &SearchOption<'_>, _: egui::Color32) -> SearchRowPaint {
        SearchRowPaint::Fallback
    }
    fn is_current(&self, option: &SearchOption<'_>) -> Option<bool> {
        Some(option.value == self.0)
    }
}

#[test]
fn searchable_dropdown_enter_keeps_the_current_one_of_two_rows_of_one_name() {
    let options = ["first", "second"].map(|value| SearchOption { value, label: "Steel", handle: None });
    for current in ["first", "second"] {
        let ctx = crate::test_support::context();
        let mut filter = String::new();
        let mut picked = None;
        let mut draw = |ui: &mut Ui| {
            row(ui, "Material", |ui| {
                let value = searchable_dropdown_fitting_with_painter(ui, "same", "Steel", &mut filter, &options, None, true, &mut CurrentIs(current));
                picked = value.or(picked.take());
            });
        };
        frame(&ctx, vec![], &mut draw);
        let at = registry::handle_at("dialog:Material").unwrap();
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        frame(&ctx, vec![], &mut draw);
        frame(&ctx, key(egui::Key::Enter), &mut draw);
        assert_eq!(picked.as_deref(), Some(current));
    }
}

/// A heading takes a row of its own above the first option listed under it, and a search that
/// hides all its options hides it. Rows stay where they are clicked and the arrows step over it.
#[test]
fn searchable_dropdown_rows_come_under_their_headings() {
    let options = ["none", "one", "two", "three"].map(|v| SearchOption { value: v, label: v, handle: Some(v) });
    let y = |filter: &str| {
        let ctx = crate::test_support::context();
        let mut filter = filter.to_string();
        let mut chosen = None;
        let mut draw = |ui: &mut Ui| {
            if let Some(v) = searchable_dropdown_fitting_with_painter(ui, "headed", "", &mut filter, &options, None, true, &mut Headed) {
                chosen = Some(v);
            }
        };
        frame(&ctx, vec![], &mut draw);
        let at = registry::handle_at("dialog:").or_else(|| registry::handle_at("dialog:headed")).unwrap();
        frame(&ctx, pointer(at, true), &mut draw);
        frame(&ctx, pointer(at, false), &mut draw);
        for _ in 0..3 {
            frame(&ctx, vec![], &mut draw);
        }
        let rows = options.iter().map(|o| registry::handle_at(o.value).map(|p| p.y)).collect::<Vec<_>>();
        let last = registry::handle_at("three").unwrap();
        frame(&ctx, pointer(last, true), &mut draw);
        frame(&ctx, pointer(last, false), &mut draw);
        assert_eq!(chosen.as_deref(), Some("three"));
        rows
    };
    let all = y("");
    let gap = |a: usize, b: usize| all[b].unwrap() - all[a].unwrap();
    let step = gap(1, 2);
    assert!(step > 0.0, "{all:?}");
    assert!((gap(0, 1) - 2.0 * step).abs() < 0.5 && (gap(2, 3) - 2.0 * step).abs() < 0.5, "{all:?}");
    let found = y("three");
    assert!(found[1].is_none() && (found[3].unwrap() - all[0].unwrap() - step).abs() < 0.5, "only its own heading above it: {found:?} {all:?}");
}

/// Typed in place: a double click, F2 or Enter starts it, Enter takes the text and keeps that key from the dialog, Escape
/// leaves the value; the text of an option picks that option.
#[test]
fn dropdown_typed_takes_text_in_the_same_box() {
    registry::isolated(|| {
        let ctx = context();
        let state = std::cell::RefCell::new((0_usize, String::new()));
        let widget = std::cell::Cell::new(egui::Id::NULL);
        let (enter_left, escaped) = (std::cell::Cell::new(false), std::cell::Cell::new(false));
        let mut draw = |ui: &mut Ui| {
            row(ui, "Length", |ui| {
                widget.set(ui.make_persistent_id(egui::IdSalt::new("typed_test")));
                let (selected, value) = &mut *state.borrow_mut();
                escaped.set(dropdown_typed(ui, "typed_test", selected, &["20 mm", "25 mm"], value, false).1);
            });
            enter_left.set(ui.input(|input| input.key_pressed(egui::Key::Enter)));
        };
        let text = |text: &str| vec![egui::Event::Text(text.into())];
        frame(&ctx, vec![], &mut draw);
        let at = registry::handle_at("dialog:Length").unwrap();
        for pressed in [true, false, true, false] {
            frame(&ctx, pointer(at, pressed), &mut draw);
        }
        frame(&ctx, vec![], &mut draw);
        assert!(!egui::ComboBox::is_open(&ctx, widget.get()), "the list is closed again");
        frame(&ctx, text("33 mm"), &mut draw);
        frame(&ctx, key(egui::Key::Enter), &mut draw);
        assert_eq!(*state.borrow(), (2, "33 mm".to_owned()));
        assert!(!enter_left.get(), "that Enter is no OK");
        for start in [egui::Key::F2, egui::Key::Enter] {
            frame(&ctx, vec![], &mut draw);
            ctx.memory_mut(|memory| memory.request_focus(widget.get()));
            frame(&ctx, vec![], &mut draw);
            frame(&ctx, key(start), &mut draw);
            frame(&ctx, vec![], &mut draw);
            frame(&ctx, text("25 MM"), &mut draw);
            frame(&ctx, key(egui::Key::Escape), &mut draw);
            assert!(escaped.get(), "{start:?}");
            assert_eq!(*state.borrow(), (2, "33 mm".to_owned()), "{start:?}");
        }
        frame(&ctx, vec![], &mut draw);
        frame(&ctx, key(egui::Key::F2), &mut draw);
        frame(&ctx, vec![], &mut draw);
        frame(&ctx, text("25 MM"), &mut draw);
        frame(&ctx, key(egui::Key::Enter), &mut draw);
        assert_eq!(state.borrow().0, 1);
    });
}

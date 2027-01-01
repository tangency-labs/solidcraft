//! Manage cards keep their commands, dense chrome and public interaction handles.
use crate::{
    dialogs,
    scenario::{self, Harness},
    ui_kit::LayoutMode,
};
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_theme::Tokens;

fn fixture() -> Harness {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1600,"height":1200}));
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("parameters.add", json!({"name":"width","expression":"10 mm"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
    h
}

fn painted_frame(h: &mut Harness) -> egui::FullOutput {
    let mut output = h.ctx.run_ui(egui::RawInput { screen_rect: Some(h.ctx.content_rect()), focused: true, ..Default::default() }, |ui| {
        h.app.logic(ui.ctx());
        h.app.ui(ui);
    });
    output.textures_delta.clear();
    output
}

fn painted_text<'a>(output: &'a egui::FullOutput, text: &str, within: egui::Rect) -> &'a egui::epaint::TextShape {
    fn find<'a>(shape: &'a egui::Shape, text: &str, within: egui::Rect) -> Option<&'a egui::epaint::TextShape> {
        match shape {
            egui::Shape::Text(shape) if shape.galley.job.text == text && within.contains(shape.pos) => Some(shape),

            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, text, within)),
            _ => None,
        }
    }
    output.shapes.iter().find_map(|shape| find(&shape.shape, text, within)).unwrap_or_else(|| panic!("missing painted {text:?} in {within:?}"))
}

#[test]
fn parameter_columns_fit_controls_and_headers_share_cell_left_edges() {
    for layout in [LayoutMode::Docked, LayoutMode::Floating] {
        let mut h = fixture();
        h.call("ui.set", json!({"layout":layout}));
        h.app.start("parameters.change");
        h.frames(4);
        let output = painted_frame(&mut h);
        for label in ["Name", "Unit", "Expression", "Value", "Comment"] {
            let header = scenario::rect_of(&format!("dialog:column:parameters:{label}")).unwrap();
            let cell = scenario::rect_of(&format!("dialog:table:parameters:user:width:cell:{label}")).unwrap();
            assert_eq!(header.left(), cell.left(), "{label}: {layout:?}");
            assert_eq!(header.width(), cell.width());
            let text = painted_text(&output, label, header);
            assert!((text.pos.x - cell.left()).abs() <= 0.5, "{label}: painted header starts at {:?}, cell {cell:?}", text.pos);
            assert!(!text.galley.elided);
        }
        let unit = scenario::rect_of("dialog:table:parameters:user:width:cell:Unit").unwrap();
        let mm = painted_text(&output, "mm", unit);
        assert!(!mm.galley.elided, "mm must be painted without an ellipsis");
        let spacing = egui::style::Spacing::default();
        assert!(unit.width() >= mm.galley.size().x + 2.0 * Tokens::get().space_8 + spacing.icon_width + spacing.icon_spacing);
        assert!(mm.pos.x + mm.galley.size().x + Tokens::get().space_8 + spacing.icon_width + spacing.icon_spacing <= unit.right());
        let actions = scenario::rect_of("dialog:table:parameters:user:width:cell:Actions").unwrap();
        assert!(actions.contains_rect(scenario::rect_of("dialog:button:Actions:…").unwrap()));
        h.step(&json!({"click":{"handle":"param:menu:width"}})).unwrap();
        assert!(h.widget("Delete").is_some(), "Delete remains reachable through the row menu");
        h.step(&json!({"click":{"handle":"dialog:Filter"}})).unwrap();
        // Narrow Named rows keep the primary columns aligned and put secondary controls in the menu.
        h.call("ui.resize", json!({"width":640,"height":1000}));
        h.ctx.data_mut(|data| data.insert_persisted(egui::Id::unique("sc_params_width"), 520.0_f32));
        h.frames(4);
        assert!(h.ctx.content_rect().contains_rect(scenario::rect_of("dialog:header").unwrap()));
        for label in ["Name", "Expression", "Value"] {
            let header = scenario::rect_of(&format!("dialog:column:parameters:{label}")).unwrap();
            let cell = scenario::rect_of(&format!("dialog:table:parameters:user:width:cell:{label}")).unwrap();
            assert_eq!(header.left(), cell.left(), "narrow {label}: {layout:?}");
            assert_eq!(header.width(), cell.width());
        }
        assert!(scenario::rect_of("dialog:column:parameters:Unit").is_none());
        assert!(scenario::rect_of("dialog:column:parameters:Comment").is_none());
        h.step(&json!({"click":{"handle":"param:menu:width"}})).unwrap();
        h.step(&json!({"widget":"mm"})).unwrap();
        h.step(&json!({"widget":"cm"})).unwrap();
        h.frames(3);
        let listed = h.app.session.execute("parameters.list", &json!({})).unwrap();
        let width = listed["parameters"].as_array().unwrap().iter().find(|p| p["name"] == "width").unwrap();
        assert_eq!(width["unit"], "cm", "the narrow row still exposes an editable unit");
        h.app.run("edit.undo", json!({})).unwrap();
    }
}

#[test]
fn configuration_columns_align_values_status_and_remove_actions() {
    fn rounded_selection(shape: &egui::Shape, row: egui::Rect) -> bool {
        let t = Tokens::get();
        let fill = t.selected_bg.blend(t.form_primary.gamma_multiply(0.15));
        match shape {
            egui::Shape::Rect(shape) => shape.rect == row && shape.fill == fill && shape.corner_radius.nw > 0,
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| rounded_selection(shape, row)),
            _ => false,
        }
    }

    let mut h = fixture();
    h.app.run("parameters.change", json!({"name":"width","expression":"80 mm"})).unwrap();
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    let output = painted_frame(&mut h);
    let selected = scenario::rect_of("dialog:table:configuration_table:Default").unwrap();
    assert!(output.shapes.iter().any(|shape| rounded_selection(&shape.shape, selected)), "the active configuration uses the rounded table selection");
    for label in ["Configuration", "width"] {
        let header = scenario::rect_of(&format!("dialog:column:configuration_table:{label}")).unwrap();
        let cell = scenario::rect_of(&format!("dialog:table:configuration_table:Default:cell:{label}")).unwrap();
        assert_eq!(header.left(), cell.left());
        assert_eq!(header.width(), cell.width());
        assert!((painted_text(&output, label, header).pos.x - header.left()).abs() <= 0.5);
    }
    let name = scenario::rect_of("dialog:table:configuration_table:Default:cell:Configuration").unwrap();
    assert!(!painted_text(&output, "Default", name).galley.elided, "strong names reserve their measured width");
    let active = painted_text(&output, "Active", name);
    assert!(!active.galley.elided);
    assert!(active.pos.x + active.galley.size().x <= name.right());
    let pill = scenario::rect_of("dialog:inline:Active").unwrap();
    assert!(name.contains_rect(pill), "the Active pill stays within the configuration cell");
    assert!((pill.center().y - name.center().y).abs() <= 0.5, "the Active pill is centred in the selected row");
    let value = scenario::rect_of("dialog:table:configuration_table:Default:cell:width").unwrap();
    assert!(!painted_text(&output, "80 mm", value).galley.elided);
    let remove_cell = scenario::rect_of("dialog:column:configuration_table:width").unwrap();
    assert!(scenario::rect_of("dialog:button:width:×").is_none(), "remove stays hidden until header hover");
    h.step(&json!({"move":[remove_cell.center().x,remove_cell.center().y]})).unwrap();
    h.frames(2);
    let remove = scenario::rect_of("dialog:button:width:×").unwrap();
    assert!(remove_cell.contains_rect(remove));
    h.step(&json!({"click":[remove.center().x,remove.center().y]})).unwrap();
    assert!(h.app.session.doc.configs.columns.is_empty(), "the column action remains interactive");
}

fn chrome(h: &Harness) {
    for key in ["dialog:close", "dialog:ok", "dialog:cancel"] {
        assert!(scenario::handle_at(key).is_some(), "missing {key}");
    }
    assert_eq!(scenario::rect_of("dialog:header").unwrap().height(), Tokens::get().form_header_height);
    let footer = scenario::rect_of("dialog:footer").unwrap();
    assert!(h.ctx.content_rect().contains_rect(footer));
    if h.app.params.is_some() {
        assert!(scenario::rect_of("dialog:hint:manage").is_none(), "Parameters puts apply guidance in the footer");
        assert!(footer.contains_rect(scenario::rect_of("params:apply_live").unwrap()));
        assert!(scenario::handle_at("params:view:named").is_some());
        assert!(scenario::handle_at("params:view:dimensions").is_some());
    } else {
        assert!(scenario::rect_of("dialog:hint:manage").is_some());
    }
}

fn form(command: &str, labels: &[&str]) {
    for layout in [LayoutMode::Docked, LayoutMode::Floating] {
        let mut h = fixture();
        h.call("ui.set", json!({"layout":layout}));
        h.app.start(command);
        h.frames(3);
        chrome(&h);
        for label in labels {
            assert!(scenario::rect_of(&format!("dialog:row:{label}")).is_some(), "{command}: {label}");
        }
        let before = dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        h.frames(3);
        assert_eq!(before, dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap());
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        assert!(h.app.dialog.is_none());
    }
}

#[test]
fn physical_material_is_dense_and_keeps_assignment() {
    form("material.assign", &["Bodies", "Material"]);
    let mut h = fixture();
    h.app.start("material.assign");
    h.frames(3);
    let commands = dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].0, "material.assign");
    assert_eq!(commands[0].1["bodies"], json!(["Body1"]));
    assert!(commands[0].1["material"].is_string());
}

#[test]
fn material_selector_clicking_the_suggested_material_preserves_that_choice_for_new_targets() {
    let mut h = fixture();
    h.app.run("material.assign", json!({"bodies":["Body1"],"material":"Aluminum"})).unwrap();
    h.app.run("solid.box", json!({"corner":[30,0,0],"length":10,"width":10,"height":10,"body_name":"Other"})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Other"],"material":"Steel"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
    let doc = h.app.session.doc.clone();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    h.app.start("material.assign");
    h.frames(3);
    assert!(h.widget("Density: 2.7 g/cm³").is_some());
    h.step(&json!({"click":{"handle":"dialog:Material"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Material:Aluminum"}})).unwrap();
    let d = h.app.dialog.as_mut().unwrap();
    d.active = 0;
    d.take_box(&h.app.session, vec![Sel::Body { name: "Other".into() }], false);
    h.frames(3);
    let commands = dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(commands[0].1["material"], "Aluminum");
    assert_eq!(commands[0].1["bodies"], json!(["Other"]));
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!(history, (h.app.session.undo.len(), h.app.session.redo.len()));
}

#[test]
fn material_selector_mixed_targets_show_a_placeholder_and_cannot_confirm_until_chosen() {
    let mut h = fixture();
    h.app.run("solid.box", json!({"corner":[30,0,0],"length":10,"width":10,"height":10,"body_name":"Other"})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Body1"],"material":"Aluminum"})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Other"],"material":"Steel"})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Other".into() }];
    let before = h.app.session.doc.clone();
    h.app.start("material.assign");
    h.frames(3);
    assert!(h.widget("Different materials").is_some());
    assert!(dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(0.0));
    h.step(&json!({"click":{"handle":"dialog:Material"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Material:Copper"}})).unwrap();
    h.frames(2);
    assert_eq!(scenario::count_of("dialog:ok:enabled"), Some(1.0));
    assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc));
    let undo = h.app.session.undo.len();
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert_eq!(h.app.session.doc.body_material("Body1"), "Copper");
    assert_eq!(h.app.session.doc.body_material("Other"), "Copper");
    assert_eq!(h.app.session.undo.len(), undo + 1);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.materials, before.materials);
}

#[test]
fn material_appearance_data_follows_the_draft_without_changing_the_design() {
    let mut h = fixture();
    let doc = h.app.session.doc.clone();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    h.app.start("material.assign");
    h.frames(3);
    assert!(h.widget("No appearance").is_some());
    h.step(&json!({"click":{"handle":"material:new"}})).unwrap();
    h.frames(2);
    for (handle, expected) in [
        ("material:look", "Color and opacity"),
        ("appearance:pbr", "Uniform PBR values"),
        ("material:look", "No appearance"),
        ("material:look", "Uniform PBR values"),
        ("appearance:pbr", "Color and opacity"),
    ] {
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        h.frames(2);
        assert!(h.widget(expected).is_some(), "after toggling {handle}, expected {expected}");
    }
    h.step(&json!({"click":{"handle":"material:discard"}})).unwrap();
    h.frames(2);
    assert!(h.widget("No appearance").is_some());
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!(history, (h.app.session.undo.len(), h.app.session.redo.len()));
}

#[test]
fn material_appearance_data_distinguishes_copper_from_its_edited_copy() {
    let mut h = fixture();
    h.app.run("material.assign", json!({"bodies":["Body1"],"material":"Copper"})).unwrap();
    let mass = h.app.run("component.properties", json!({})).unwrap();
    let history = h.app.session.undo.len();
    h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
    h.app.start("material.assign");
    h.frames(3);
    assert!(h.widget("Color and opacity").is_some());
    h.step(&json!({"click":{"handle":"material:duplicate"}})).unwrap();
    physical_type(&mut h, "name", "Copper sample");
    assert!(h.widget("Color and opacity").is_some());
    h.step(&json!({"click":{"handle":"appearance:pbr"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click":{"handle":"material:save"}})).unwrap();
    h.frames(3);
    assert!(!physical_editor(&mut h).editing());
    assert!(h.widget("Uniform PBR values").is_some());
    h.step(&json!({"click":{"handle":"material:edit"}})).unwrap();
    h.frames(2);
    assert!(h.widget("Uniform PBR values").is_some());
    h.step(&json!({"click":{"handle":"material:discard"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert_eq!(h.app.session.undo.len(), history + 1);
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), mass);
    let reopened = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
    assert!(reopened.material_look("Copper sample").unwrap().pbr.is_some());
    assert!(reopened.material_look("Copper").unwrap().pbr.is_none());
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.user_material("Copper sample").is_none());
    assert_eq!(h.app.session.doc.body_material("Body1"), "Copper");
}

#[test]
fn physical_material_panel_reviews_saved_si_card_without_changing_the_design() {
    let mut h = fixture();
    let card = json!({"schema_version":1,"designation":"Original saved candidate","family":"other",
        "sources":[{"id":"test","title":"Original illustrative source","kind":"illustrative"}],
        "properties":[{"source_id":"test","data":{"kind":"density","kg_m3":700.0}},
            {"source_id":"test","data":{"kind":"elasticity","model":{"symmetry":"isotropic","young_modulus_pa":12e9,"poisson_ratio":0.25}}}]});
    h.app.run("material.create", json!({"name":"Saved candidate","density_g_cm3":0.8,"physical_card":card})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Body1"],"material":"Saved candidate"})).unwrap();
    let mass = h.app.run("component.properties", json!({})).unwrap();
    let doc = h.app.session.doc.clone();
    let before = (h.app.session.undo.len(), h.app.session.redo.len());
    h.app.start("material.assign");
    let selected = h.app.session.doc.material_names().iter().position(|name| name == "Saved candidate").unwrap();
    let dialogs::Kind::Material { index, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("physical-material panel missing") };
    *index = selected;
    h.frames(3);
    // Starting a command also updates view/selection state. Review must not
    // advance that revision after the dialog has settled.
    let revision = h.app.session.revision;
    assert!(h.widget("Density: 0.8 g/cm³").is_some());
    h.step(&json!({"click":{"handle":"dialog:section:Properties"}})).unwrap();
    h.frames(2);
    assert!(h.widget("Original saved candidate").is_some());
    assert!(h.widget("density: 7e2 kg/m³").is_some());
    assert!(h.widget("E: 1.2e10 Pa").is_some());
    assert!(h.widget("Original illustrative source").is_some());
    assert!(h.app.material_card_review.is_none(), "saved properties share the existing physical-material panel");
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!(before, (h.app.session.undo.len(), h.app.session.redo.len()));
    assert_eq!(revision, h.app.session.revision);
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), mass);
}

/// A schema 2 card, which the panel can't draft yet, shows every value and is kept whole: a
/// density edit and Duplicate save it as it is.
#[test]
fn physical_material_panel_keeps_a_version_2_card_whole() {
    let mut h = fixture();
    let card = json!({"schema_version":2,"designation":"Original synthetic printed card","family":"polymer",
        "description":"Invented values for tests.","similar_to":["Generic PLA"],
        "sources":[{"id":"test","title":"Original illustrative source","kind":"illustrative"}],
        "properties":[
            {"source_id":"test","basis":"typical","conditions":{"direction":"xy","method":"Synthetic method A"},"data":{"kind":"tensile_strength","pa":5e7}},
            {"source_id":"test","conditions":{"direction":"z"},"data":{"kind":"tensile_strength","pa":3.5e7}},
            {"source_id":"test","basis":"typical","data":{"kind":"hardness","scale":"shore_d","value":80.0}}]});
    h.app.run("material.create", json!({"name":"Printed","density_g_cm3":1.24,"physical_card":card})).unwrap();
    let saved = h.app.session.doc.user_material("Printed").unwrap().physical_card.clone();
    h.app.start("material.assign");
    let selected = h.app.session.doc.material_names().iter().position(|name| name == "Printed").unwrap();
    let dialogs::Kind::Material { index, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("physical-material panel missing") };
    *index = selected;
    h.frames(3);
    h.step(&json!({"click":{"handle":"dialog:section:Properties"}})).unwrap();
    h.frames(2);
    for shown in [
        "Description: Invented values for tests.",
        "Similar to: Generic PLA",
        "Tensile strength (xy, typical)",
        "Tensile strength (z)",
        "Hardness (shore_d, typical)",
        "method: Synthetic method A ",
        "basis: Unknown ",
    ] {
        assert!(h.widget(shown).is_some(), "{shown}");
    }

    h.step(&json!({"click":{"handle":"material:edit"}})).unwrap();
    h.frames(2);
    assert!(h.widget(solidcraft_ui_text::tr_by_id("material.editor.card_kept")).is_some());
    physical_type(&mut h, "density", "1.3");
    let draft = physical_editor(&mut h).draft.as_ref().unwrap().clone();
    let command = draft.command(&h.app.session.doc).unwrap().unwrap();
    assert_eq!(command, ("material.edit", json!({"material":"Printed","density_g_cm3":1.3})), "the card is not sent");
    // The kept card makes the form scroll; Save runs the same operation as the button.
    let mut dialog = h.app.dialog.take().unwrap();
    let dialogs::Kind::Material { index, editor } = &mut dialog.kind else { panic!("physical material") };
    editor.save(&mut h.app, index).unwrap();
    let edited = h.app.session.doc.user_material("Printed").unwrap();
    assert_eq!((edited.density, &edited.physical_card), (1.3, &saved));

    editor.begin(&h.app.session.doc, Some("Printed"), true);
    editor.draft.as_mut().unwrap().name = "Printed copy".into();
    editor.save(&mut h.app, index).unwrap();
    h.app.dialog = Some(dialog);
    dialogs::cancel(&mut h.app);
    assert_eq!(h.app.session.doc.user_material("Printed copy").unwrap().physical_card, saved);
}

#[test]
fn appearance_is_dense_and_preserves_color_opacity_and_targets() {
    form("appearance.assign", &["Bodies", "Apply To", "Colour", "Opacity", "Library", "Search"]);
    let mut h = fixture();
    h.app.run("appearance.assign", json!({"bodies":["Body1"],"color":"#336699","opacity":0.123456})).unwrap();
    h.app.start("appearance.assign");
    let before = dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    h.frames(4);
    let after = dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
    assert_eq!(before, after);
    assert_eq!(after[0].1["opacity"], 0.123456);
}

#[test]
fn sheet_rule_manager_is_dense() {
    form("sheet.manage_rules", &["Rule", "Thickness", "K Factor", "Active rule"]);
}

#[test]
fn plastic_rule_manager_is_dense() {
    form("plastic.manage_rules", &["Rule", "Material", "Active rule"]);
}

#[test]
fn plastic_assignment_remains_dense() {
    form("plastic.assign_rule", &["Bodies", "Rule"]);
}

fn configurations(command: &str) {
    let mut h = fixture();
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    h.app.start(command);
    h.frames(4);
    chrome(&h);
    for label in ["Configuration", "width", "Actions"] {
        assert!(scenario::rect_of(&format!("dialog:column:configuration_table:{label}")).is_some());
    }
    assert_eq!(scenario::rect_of("dialog:table:configuration_table:Default").unwrap().height(), crate::ui_kit::table_row_height());
    assert!(h.widget("Add column").is_some());
    assert!(h.widget("Add configuration").is_some());
    h.step(&json!({"click":{"handle":"dialog:table:configuration_table:add"}})).unwrap();
    assert_eq!(h.app.session.doc.configs.rows.len(), 1, "add inserts a draft, not a saved row");
    assert_eq!(scenario::rect_of("dialog:table:configuration_table:new").unwrap().height(), crate::ui_kit::table_row_height());
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.configs.rows.len(), 2);
    h.step(&json!({"click":{"handle":"config:cell:Configuration2:param:width"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"25 mm"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.dialog.is_some(), "cell Enter leaves the configuration table open");
    assert_eq!(h.app.session.doc.configs.rows.iter().find(|row| row.name == "Configuration2").unwrap().cells[0], "25 mm");
    assert_eq!(h.app.session.doc.param("width").unwrap().expr, "10 mm", "editing an inactive row does not activate it");
    h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.configs.rows.len(), 2);
}

#[test]
fn configuration_table_is_dense_and_adds_rows() {
    configurations("config.table");
}

#[test]
fn configure_alias_is_dense_and_adds_rows() {
    configurations("config.configure");
}

#[test]
fn a_long_configuration_table_builds_the_cells_of_the_rows_on_screen() {
    let mut h = fixture();
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    for k in 1..=200 {
        h.app.session.execute("config.row", &json!({ "name": format!("Row{k}") })).unwrap();
    }
    h.app.start("config.table");
    h.frames(4);
    assert!(scenario::rect_of("dialog:table:configuration_table:Default:cell:width").is_some());
    // The last of 201 rows is far below the card's bottom: it keeps its place but builds nothing.
    assert!(scenario::rect_of("dialog:table:configuration_table:Row200:cell:width").is_none(), "an off-screen row built its cells");
}

#[test]
fn parameters_are_dense_and_keep_inline_edits_order_and_undo() {
    let mut h = fixture();
    h.app.run("parameters.add", json!({"name":"height","expression":"20 mm"})).unwrap();
    h.app.start("parameters.change");
    h.frames(4);
    chrome(&h);
    for label in ["Name", "Unit", "Expression", "Value", "Comment", "Actions"] {
        assert!(scenario::rect_of(&format!("dialog:column:parameters:{label}")).is_some());
    }
    h.step(&json!({"click":{"handle":"param:height"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"25 mm"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param("height").unwrap().expr, "25 mm");
    assert!(h.app.params.is_some(), "cell Enter does not close the editor");
    h.step(&json!({"click":{"handle":"param:menu:height"}})).unwrap();
    h.step(&json!({"click":{"handle":"param:before:height"}})).unwrap();
    let names: Vec<_> = h.app.session.doc.params.iter().filter(|p| !p.model).map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["height", "width"]);
    h.app.run("edit.undo", json!({})).unwrap();
    let names: Vec<_> = h.app.session.doc.params.iter().filter(|p| !p.model).map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["width", "height"]);
    h.step(&json!({"click":{"handle":"params:close"}})).unwrap();
    assert!(h.app.params.is_none());
}

#[test]
fn material_review_is_dense_and_cancel_keeps_history() {
    let mut h = fixture();
    let before = (h.app.session.doc.clone(), h.app.session.undo.len());
    h.app.start("material.properties.validate");
    h.frames(3);
    chrome(&h);
    assert!(h.widget("Review card").is_some());
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(h.app.material_card_review.is_none());
    assert!(std::sync::Arc::ptr_eq(&before.0, &h.app.session.doc));
    assert_eq!(before.1, h.app.session.undo.len());
}

#[test]
fn wide_managers_leave_the_active_sketch_palette_visible() {
    for command in ["parameters.change", "config.table", "material.properties.validate"] {
        for width in [1000, 1600] {
            let mut h = fixture();
            h.call("ui.resize", json!({"width":width,"height":1000}));
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            h.frames(3);
            h.app.start(command);
            h.frames(4);
            let palette = h.app.viewport.palette_rect.unwrap();
            let header = scenario::rect_of("dialog:header").unwrap();
            assert!(header.right() <= palette.left(), "{command}, {width}: {header:?} overlaps {palette:?}");
            assert!(h.ctx.content_rect().contains_rect(header));
            assert!(scenario::handle_at("sketch_palette:status_header").is_some());
        }
    }
}

#[test]
fn appearance_card_keeps_the_approved_width_with_no_preselection() {
    let mut h = fixture();
    h.app.session.selection.clear();
    h.app.start("appearance.assign");
    h.frames(4);
    let header = scenario::rect_of("dialog:header").unwrap();
    let card = h.ctx.memory(|m| m.area_rect(egui::Id::unique(("sc_dialog", "APPEARANCE")))).unwrap();
    let t = Tokens::get();
    let approved = t.form_card_width + t.form_label_width + t.space_6;
    assert!((card.width() - approved).abs() <= t.space_2, "card {card:?}, header {header:?}");
}

#[test]
fn parameter_inventory_remains_reachable_with_regular_draft_rows() {
    let mut h = fixture();
    h.app.preferences.language = "en".into();
    h.app.start("parameters.change");
    h.frames(4);
    for handle in ["dialog:Filter", "params:import", "params:export_csv", "params:export_json", "params:view:named", "params:view:dimensions"] {
        assert!(scenario::handle_at(handle).is_some(), "missing inventory control {handle}");
    }
    h.step(&json!({"click":{"handle":"params:view:dimensions"}})).unwrap();
    assert!(scenario::handle_at("param:width").is_none(), "Named inputs stay out of Dimensions");
    assert_eq!(scenario::count_of("params:dimensions:count"), Some(3.0));
    h.step(&json!({"click":{"handle":"params:view:named"}})).unwrap();
    assert!(scenario::handle_at("param:width").is_some());
    h.step(&json!({"click":{"handle":"dialog:table:user:add"}})).unwrap();
    assert_eq!(scenario::rect_of("dialog:table:user:new").unwrap().height(), crate::ui_kit::table_row_height());
    for label in ["name", "unit", "expression", "comment"] {
        assert!(scenario::handle_at(&format!("param:new:{label}")).is_some());
    }
    assert_eq!(h.app.params.as_ref().unwrap().new_expr, "", "a new parameter's expression starts blank (#2919)");
    h.step(&json!({"text":"pitch"})).unwrap();
    // Enter after the name goes on to the blank expression, and Enter there adds the parameter.
    h.step(&json!({"key":"Enter"})).unwrap();
    h.step(&json!({"text":"10 mm"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param("pitch").unwrap().expr, "10 mm");
    assert!(h.app.params.is_some());
    h.step(&json!({"click":{"handle":"dialog:table:user:add"}})).unwrap();
    h.step(&json!({"click":{"handle":"param:new:unit"}})).unwrap();
    for unit in ["mm", "cm", "m", "in", "ft", "deg", "rad", "none", "um"] {
        assert!(scenario::handle_at(&format!("dialog:Unit:{unit}")).is_some(), "unit {unit}");
    }
    h.step(&json!({"click":{"handle":"dialog:Unit:mm"}})).unwrap();
    h.step(&json!({"click":{"handle":"param:new:expression"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"missing_parameter"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(scenario::count_of("param:new:valid"), Some(0.0));
    assert!(h.app.params.as_ref().unwrap().banner().is_some());
    assert_eq!(h.app.session.doc.params.iter().filter(|p| !p.model).count(), 2);
    h.step(&json!({"click":{"handle":"dialog:Filter"}})).unwrap();
    assert!(!h.app.params.as_ref().unwrap().adding, "an abandoned nameless draft disappears");
    h.frames(40); // Separate the rename gesture from preceding clicks (egui also recognizes triple-clicks).
    h.step(&json!({"click":{"handle":"param:name:width"},"double":true})).unwrap();
    h.frames(2);
    assert!(h.app.params.as_ref().unwrap().renaming.is_some(), "double click enters rename mode");
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"span"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.session.doc.param("span").is_some(), "double-click rename still commits");
    h.step(&json!({"click":{"handle":"param:star:span"}})).unwrap();
    assert!(h.widget("Key parameters").is_some());
    assert!(scenario::handle_at("param:favorite:span").is_some());
    assert!(scenario::rect_of("dialog:table:user:span").is_none(), "a Key parameter appears only once");
    // #4952: the Key band's one editor retains focus throughout a double-click rename.
    h.frames(40);
    h.step(&json!({"click":{"handle":"param:name:span"},"double":true})).unwrap();
    h.frames(4);
    assert!(h.app.params.as_ref().unwrap().renaming.is_some(), "the favourite's rename stays open");
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"breadth"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(h.app.session.doc.param("breadth").is_some(), "a favourite renames by double-click");
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(h.app.params.is_none());
    assert!(h.app.session.doc.param("pitch").is_some(), "Cancel keeps committed edits");
}

#[test]
fn configuration_inventory_keeps_library_rules_preview_and_inline_row_lifecycle() {
    let mut h = fixture();
    h.app.run("config.configure", json!({"params":["width"],"materials":["Body1"],"appearances":["Body1"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    assert!(h.widget("Active").is_some());
    assert!(scenario::rect_of("dialog:menu:Library").is_some());
    h.step(&json!({"click":{"handle":"dialog:menu:Library"}})).unwrap();
    for label in ["Follow material", "ABS - Blue"] {
        assert!(h.widget(label).is_some(), "missing library option {label}");
    }
    h.step(&json!({"widget":"Follow material"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:menu:Add Column"}})).unwrap();
    assert!(h.widget("Face Appearance").is_some());
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_some(), "menu Escape leaves the card open");
    h.step(&json!({"click":{"handle":"dialog:table:configuration_table:add"}})).unwrap();
    h.step(&json!({"text":"Wide"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    let rows = &h.app.session.doc.configs.rows;
    let default = rows.iter().find(|row| row.name == "Default").unwrap();
    let wide = rows.iter().find(|row| row.name == "Wide").unwrap();
    assert_eq!(wide.cells, default.cells, "new rows copy the active configuration");
    h.step(&json!({"click":{"handle":"config:activate:Wide"}})).unwrap();
    assert_eq!(h.app.session.doc.configs.active.as_deref(), Some("Wide"));
    h.step(&json!({"click":{"handle":"dialog:table:configuration_table:add"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:section:Add or edit rule"}})).unwrap();
    h.frames(3);
    assert!(scenario::rect_of("dialog:table:configuration_table:new").is_none(), "abandoned empty row is dropped");
    assert!(h.widget("Enabled").is_some());
    for label in ["Rule name", "Length units", "When", "Then"] {
        assert!(scenario::rect_of(&format!("dialog:row:{label}")).is_some(), "rule inventory {label}");
    }
    assert!(scenario::handle_at("config:save_rule").is_some());
    h.step(&json!({"click":{"handle":"dialog:section:Add or edit rule"}})).unwrap();
    h.step(&json!({"click":{"handle":"config:preview_row"}})).unwrap();
    assert!(h.widget("Preview: Default").is_some());
    h.step(&json!({"click":{"handle":"dialog:collapse"}})).unwrap();
    assert!(scenario::handle_at("dialog:ok").is_some(), "fold retains footer actions");
    h.step(&json!({"click":{"handle":"dialog:collapse"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:button:Actions:Delete"}})).unwrap();
    assert_eq!(h.app.session.doc.configs.rows.len(), 1, "bin retains immediate deletion");
}

#[test]
fn a_configuration_that_fails_to_rebuild_says_so_under_its_activate_button_until_it_builds() {
    // #28994: the switch goes ahead; the configuration names what failed, and keeps saying so
    // after another is activated, until it builds (Rebuild All, or switching to it again).
    let mut h = fixture();
    h.app.run("parameters.change", json!({"name":"radius","expression":"10 mm"})).unwrap();
    h.app.run("solid.sphere", json!({"radius":"radius","name":"Ball","center":[30,0,0]})).unwrap();
    h.app.run("config.configure", json!({"params":["radius"]})).unwrap();
    h.app.run("config.row", json!({"name":"Inside out","values":{"radius":"-1 mm"}})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    let warning = crate::tr!("config.fails_to_rebuild", features = "Ball");
    assert!(h.widget(&warning).is_none());
    h.step(&json!({"click":{"handle":"config:activate:Inside out"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.configs.active.as_deref(), Some("Inside out"));
    assert!(h.widget(&warning).is_some(), "the configuration names the feature it fails on: {warning}");
    assert!(scenario::rect_of("dialog:report:config_error").is_none(), "a switch that went ahead is not an error");
    // Under its Activate button.
    let (button, line) = (scenario::handle_at("config:activate:Default").unwrap(), scenario::rect_of("config:problem:Inside out:failures").unwrap());
    assert!(line.top() > button.y, "the line is under the Inside out row");
    // Remembered after leaving it.
    h.step(&json!({"click":{"handle":"config:activate:Default"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.configs.active.as_deref(), Some("Default"));
    assert!(h.widget(&warning).is_some(), "still failing: it has not been rebuilt");
    assert!(h.widget("Not rebuilt since the last change").is_none(), "nothing changed (#37784)");
    // Its value fixed, it is still marked until it is rebuilt; Rebuild All does that.
    h.app.run("config.row", json!({"name":"Inside out","values":{"radius":"4 mm"}})).unwrap();
    h.frames(3);
    assert!(h.widget(&warning).is_some());
    assert!(h.widget("Rows not rebuilt since the last change").is_some());
    assert!(h.widget("Not rebuilt since the last change").is_some());
    assert!(scenario::rect_of("config:unchecked:Inside out").is_some(), "under the row whose value changed");
    h.step(&json!({"click":{"handle":"config:rebuild_all"}})).unwrap();
    h.frames(3);
    assert!(h.widget(&warning).is_none(), "it builds now");
    assert!(h.widget("Rows not rebuilt since the last change").is_none(), "and every row is built");
    assert!(h.widget("Not rebuilt since the last change").is_none());
    assert_eq!(h.app.session.doc.configs.active.as_deref(), Some("Default"), "Rebuild All changes nothing");
}

#[test]
fn configuration_rows_rename_by_double_click_and_move_with_the_arrows() {
    // #17287: a Configuration is renamed by double-clicking its name, and moved up or down the
    // table with the arrows, without deleting and recreating it.
    let mut h = fixture();
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    for name in ["Wide", "Narrow"] {
        h.app.run("config.row", json!({"name": name})).unwrap();
    }
    let names = |h: &Harness| h.app.session.doc.configs.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&h), ["Default", "Wide", "Narrow"]);
    h.app.start("config.table");
    h.frames(4);
    h.step(&json!({"click":{"handle":"config:up:Narrow"}})).unwrap();
    assert_eq!(names(&h), ["Default", "Narrow", "Wide"], "the arrow moves the row up one place");
    h.step(&json!({"click":{"handle":"config:down:Default"}})).unwrap();
    assert_eq!(names(&h), ["Narrow", "Default", "Wide"], "and down one place");
    h.step(&json!({"click":{"handle":"config:down:Wide"}})).unwrap();
    h.step(&json!({"click":{"handle":"config:up:Narrow"}})).unwrap();
    assert_eq!(names(&h), ["Narrow", "Default", "Wide"], "the last row can't go down and the first can't go up");
    h.frames(40); // Separate the rename gesture from preceding clicks (egui also recognizes triple-clicks).
    h.step(&json!({"click":{"handle":"config:name:Wide"},"double":true})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_some() && h.app.session.doc.configs.rows.iter().any(|r| r.name == "Wide"));
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"Extra wide"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(names(&h), ["Narrow", "Default", "Extra wide"], "double-click renames the row where it stands");
}

#[test]
fn configuration_add_column_menu_filters_as_typed_and_resets_on_close() {
    // A design has many parameters, features and bodies: the Add Column menu's filter narrows
    // its list as the user types, Enter picks a lone match, and the next opening starts blank.
    let mut h = fixture();
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:menu:Add Column"}})).unwrap();
    h.frames(2);
    assert!(scenario::handle_at("dialog:menu:Add Column:filter").is_some(), "the menu opens with a filter field");
    h.step(&json!({"click":{"handle":"dialog:menu:Add Column:filter"}})).unwrap();
    h.frames(2);
    assert!(scenario::handle_at("dialog:menu:Add Column:filter").is_some(), "a click into the filter keeps the menu open");
    let feature = h.app.session.doc.features[0].name.clone();
    assert!(h.widget(&format!("Suppress {feature}")).is_some());
    assert!(h.widget("Body1 (material)").is_some());
    assert!(h.widget("Face Appearance").is_some());
    h.step(&json!({"text":"mater"})).unwrap();
    h.frames(2);
    assert!(h.widget("Body1 (material)").is_some(), "the match stays");
    assert!(h.widget(&format!("Suppress {feature}")).is_none(), "a feature does not match `mater`");
    assert!(h.widget("Body1 (appearance)").is_none());
    assert!(h.widget("Face Appearance").is_none(), "the submenu hides when it does not match");
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"zzz"})).unwrap();
    h.frames(2);
    assert!(h.widget("No matching columns").is_some());
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"face app"})).unwrap();
    h.frames(2);
    assert!(h.widget("Face Appearance").is_some(), "the submenu matches by its own label");
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"Suppress"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert!(
        h.app.session.doc.configs.columns.iter().any(|c| matches!(c, solidcraft_engine::doc::config::Column::Suppress(_))),
        "Enter picks the one match"
    );
    assert!(h.app.dialog.is_some(), "Enter in the filter does not submit the card");
    assert!(scenario::handle_at("dialog:menu:Add Column:filter").is_none(), "picking closes the menu");
    h.step(&json!({"click":{"handle":"dialog:menu:Add Column"}})).unwrap();
    h.frames(2);
    assert!(h.widget("Body1 (material)").is_some(), "a reopened menu starts unfiltered");
    assert!(h.widget(&format!("Suppress {feature}")).is_none(), "an added column leaves the menu");
    h.step(&json!({"key":"Escape"})).unwrap();
    assert!(h.app.dialog.is_some(), "menu Escape leaves the card open");
}

/// The name the design gave a feature's or a sketch dimension's parameter (`d7`), by its value in mm.
fn parameter_with_value(h: &Harness, mm: &str) -> String {
    let named: Vec<_> = h.app.session.doc.all_param_exprs().into_iter().filter(|(_, e, _)| e.trim_end_matches(" mm") == mm).collect();
    let [(name, ..)] = named.as_slice() else { panic!("one parameter is {mm} mm: {named:?}") };
    name.clone()
}

#[test]
fn configuration_columns_say_which_feature_and_input_a_parameter_sets() {
    // "d7" alone doesn't tell which parameter it is: the Add Column menu shows the feature or
    // sketch it belongs to and what it sets there, and so does the column's heading (#35952).
    let mut h = fixture();
    h.app.run("solid.box", json!({"corner":[20,0,0],"length":21,"width":22,"height":23,"name":"Plate"})).unwrap();
    h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
    h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[30,40]})).unwrap();
    h.app.run("sketch.dimension", json!({"entities":["l1"],"value":31})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    let (height, length) = (parameter_with_value(&h, "23"), parameter_with_value(&h, "31"));
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:menu:Add Column"}})).unwrap();
    h.frames(2);
    let plate = format!("{height} (Plate, Height)");
    let line = format!("{length} (Sketch1, Line length, l1)");
    assert!(h.widget(&plate).is_some(), "a feature's input");
    assert!(h.widget(&line).is_some(), "a sketch dimension");
    assert!(h.widget(&format!("{height} (parameter)")).is_none());
    // The filter finds it by its feature and input; Enter picks the one match.
    h.step(&json!({"click":{"handle":"dialog:menu:Add Column:filter"}})).unwrap();
    h.frames(2);
    h.step(&json!({"text":"plate, hei"})).unwrap();
    h.frames(2);
    assert!(h.widget(&plate).is_some());
    assert!(h.widget(&line).is_none(), "the sketch dimension does not match");
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.configs.columns.last(), Some(&solidcraft_engine::doc::config::Column::Param(height.clone())));

    let headed = |label: &str| scenario::rect_of(&format!("dialog:column:configuration_table:{label}"));
    assert!(headed(&plate).is_some(), "its column is headed the same way");
    assert!(headed("width").is_some(), "a user parameter keeps its own name");
    // A change of language words the labels again, without a change to the design.
    h.app.preferences.language = "de".into();
    h.frames(4);
    let german = solidcraft_ui_text::Locale::for_language("de").label("Height").to_owned();
    assert_ne!(german, "Height");
    assert!(headed(&format!("{height} (Plate, {german})")).is_some(), "the input is named in the interface's language");
    h.app.preferences.language = "en".into();
    // A name the user chose says what it is by itself.
    h.app.run("parameters.rename", json!({"name":height,"new_name":"plate_height"})).unwrap();
    h.frames(4);
    assert!(headed("plate_height").is_some());

    // With the configurations as columns, the parameter's row is headed as its column is.
    h.app.run("config.column", json!({"param":length})).unwrap();
    h.step(&json!({"click":{"handle":"config:as_columns"}})).unwrap();
    h.frames(4);
    assert!(scenario::rect_of(&format!("dialog:cell:{line}")).is_some());
}

#[test]
fn configuration_add_column_menu_offers_each_of_two_features_with_one_name() {
    // Two features named Peg: each is offered with its id, and each picked gets a column of its own.
    let mut h = fixture();
    let mut pegs = Vec::new();
    for x in [20, 40] {
        let made = h.app.run("solid.box", json!({"corner":[x,0,0],"length":5,"width":5,"height":5,"name":"Peg"})).unwrap();
        pegs.push(made["feature"].as_u64().unwrap());
    }
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    for id in &pegs {
        h.step(&json!({"click":{"handle":"dialog:menu:Add Column"}})).unwrap();
        h.frames(2);
        assert!(h.widget(&format!("Suppress Peg (#{id})")).is_some(), "each peg is offered with its id");
        // The filter narrows the long list to this one peg, and Enter picks it.
        h.step(&json!({"click":{"handle":"dialog:menu:Add Column:filter"}})).unwrap();
        h.frames(2);
        h.step(&json!({"text": format!("(#{id})")})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(3);
    }
    let suppressed: Vec<_> = pegs.iter().map(|id| solidcraft_engine::doc::config::Column::Suppress(*id)).collect();
    assert_eq!(h.app.session.doc.configs.columns[1..], suppressed[..]);
    for id in &pegs {
        assert!(h.widget(&format!("Suppress: Peg (#{id})")).is_some(), "each column's heading names its peg");
    }
}

#[test]
fn a_rule_says_why_then_lists_only_the_tables_columns() {
    // A rule drives or restricts a column of the table only, so Then leaves out a parameter or a
    // feature without one, where When lists them all: a note says so and how to add one (#10532).
    let parameters = "Only parameters with a column in the table are listed. Add one with Add Column (+) to use it here.";
    let features = "Only features with a Suppress column in the table are listed. Add one with Add Column (+) to drive it here.";
    let mut h = fixture();
    h.app.run("parameters.add", json!({"name":"depth","expression":"5 mm"})).unwrap();
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:section:Add or edit rule"}})).unwrap();
    h.frames(3);
    assert!(h.widget(parameters).is_some(), "depth has no column, so Drive parameter says why it is not listed");
    h.step(&json!({"click":{"handle":"dialog:Then"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Then:Drive suppression"}})).unwrap();
    h.frames(3);
    assert!(h.widget(features).is_some(), "no feature has a Suppress column, so the empty list says why");
    assert!(h.widget(parameters).is_none(), "the parameter note belongs to the parameter effects");
    for feature in h.app.session.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>() {
        h.app.run("config.column", json!({"feature": feature})).unwrap();
    }
    h.frames(3);
    assert!(h.widget(features).is_none(), "with a column for every feature, all are listed and the note goes");
}

#[test]
fn draft_bins_do_not_delete_saved_rows_named_new() {
    for command in ["parameters.change", "config.table"] {
        let mut h = fixture();
        h.app.run("parameters.add", json!({"name":"new","expression":"12 mm"})).unwrap();
        if command == "config.table" {
            h.app.run("config.configure", json!({"params":["width"]})).unwrap();
            h.app.run("config.row", json!({"name":"new","from":"Default"})).unwrap();
        }
        h.app.start(command);
        h.frames(4);
        let add = if command == "config.table" { "dialog:table:configuration_table:add" } else { "dialog:table:parameters:add" };
        h.step(&json!({"click":{"handle":add}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:button:Actions:Delete"}})).unwrap();
        assert!(h.app.session.doc.param("new").is_some());
        if command == "config.table" {
            assert!(h.app.session.doc.configs.rows.iter().any(|row| row.name == "new"));
        } else {
            assert!(!h.app.params.as_ref().unwrap().adding);
        }
    }
}

#[test]
fn invalid_named_parameter_draft_stays_pending_until_the_expression_is_valid() {
    let mut h = fixture();
    h.app.start("parameters.change");
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:table:parameters:add"}})).unwrap();
    h.step(&json!({"click":{"handle":"param:new:expression"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"missing_parameter"})).unwrap();
    h.step(&json!({"click":{"handle":"param:new:name"}})).unwrap();
    h.step(&json!({"text":"pitch"})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:Filter"}})).unwrap();
    assert!(h.app.params.as_ref().unwrap().adding);
    assert!(h.app.session.doc.param("pitch").is_none());
    assert_eq!(scenario::count_of("param:new:valid"), Some(0.0));
    h.step(&json!({"click":{"handle":"param:new:expression"}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"5 mm"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    assert_eq!(h.app.session.doc.param("pitch").unwrap().expr, "5 mm");
    assert!(h.app.params.as_ref().unwrap().adding);
    assert!(h.app.params.as_ref().unwrap().new_name.is_empty());
    assert!(scenario::handle_at("param:new:name").is_some(), "successful add focuses the next draft name");
}

fn scroll_card(h: &mut Harness, delta: f32) {
    let viewport = scenario::rect_of("dialog:body:viewport").unwrap();
    h.call("ui.scroll", json!({"x":viewport.center().x,"y":viewport.center().y,"delta":delta}));
    h.frames(40);
}

fn assert_card_top(h: &Harness) {
    assert_eq!(scenario::count_of("dialog:body:scroll_y"), Some(0.0));
    let viewport = scenario::rect_of("dialog:body:viewport").unwrap();
    let first = if h.app.params.is_some() { "params:view:named" } else { "dialog:hint:manage" };
    assert!(viewport.contains_rect(scenario::rect_of(first).unwrap()));
}

#[test]
fn parameters_open_at_top_retain_user_scroll_and_reveal_only_requested_drafts() {
    for layout in [LayoutMode::Docked, LayoutMode::Floating] {
        let mut h = fixture();
        h.call("ui.set", json!({"layout":layout}));
        for _ in 0..7 {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        }
        for i in 0..18 {
            h.app.run("parameters.add", json!({"name":format!("user{i}"),"expression":"10 mm"})).unwrap();
        }
        h.app.run("parameters.favorite", json!({"name":"width","favorite":true})).unwrap();
        h.app.start("parameters.change");
        h.frames(8);
        assert_card_top(&h);
        let viewport = scenario::rect_of("dialog:body:viewport").unwrap();
        assert!(viewport.contains_rect(scenario::rect_of("dialog:Filter").unwrap()));
        assert!(viewport.contains_rect(scenario::rect_of("dialog:table:parameters:group:fav").unwrap()));
        assert!(!h.app.params.as_ref().unwrap().adding);
        assert!(h.ctx.memory(|m| m.focused().is_none()));
        scroll_card(&mut h, -400.0);
        let offset = scenario::count_of("dialog:body:scroll_y").unwrap();
        assert!(offset > 0.0);
        h.frames(8);
        assert_eq!(scenario::count_of("dialog:body:scroll_y"), Some(offset));
        h.step(&json!({"click":{"handle":"params:close"}})).unwrap();
        h.app.start("parameters.change");
        h.frames(8);
        assert_card_top(&h);
        // Partly clip the add prompt: the regular-height draft must become fully visible only
        // after clicking it, with focus on Name even inside the horizontal table scroller.
        let prompt = scenario::rect_of("dialog:table:user:add").unwrap();
        scroll_card(&mut h, viewport.bottom() - prompt.bottom() + crate::ui_kit::table_row_height() * 0.25);
        let before = scenario::count_of("dialog:body:scroll_y").unwrap();
        h.step(&json!({"click":{"handle":"dialog:table:user:add"}})).unwrap();
        h.frames(40);
        assert!(h.app.params.as_ref().unwrap().adding);
        let name = scenario::handle_at("param:new:name").unwrap();
        let focused = h.ctx.memory(|m| m.focused()).and_then(|id| h.ctx.read_response(id)).unwrap();
        assert!(focused.rect.contains(name));
        assert!(scenario::rect_of("dialog:body:viewport").unwrap().contains_rect(focused.rect));
        assert!(scenario::count_of("dialog:body:scroll_y").unwrap() > before);
        h.step(&json!({"text":"pitch"})).unwrap();
        assert_eq!(h.app.params.as_ref().unwrap().new_name, "pitch");
        h.step(&json!({"key":"Enter"})).unwrap();
        h.step(&json!({"text":"10 mm"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        assert_eq!(h.app.session.doc.param("pitch").unwrap().expr, "10 mm");
    }
}

#[test]
fn configuration_and_appearance_open_at_top_and_retain_user_scroll() {
    for command in ["config.table", "appearance.assign"] {
        let mut h = fixture();
        h.call("ui.resize", json!({"width":1600,"height":650}));
        if command == "config.table" {
            h.app.run("config.configure", json!({"params":["width"]})).unwrap();
            for i in 0..20 {
                h.app.run("config.row", json!({"name":format!("Row{i}"),"from":"Default"})).unwrap();
            }
        }
        h.app.start(command);
        h.frames(8);
        assert_card_top(&h);
        scroll_card(&mut h, -250.0);
        let offset = scenario::count_of("dialog:body:scroll_y").unwrap();
        assert!(offset > 0.0, "{command} fixture must overflow");
        h.frames(8);
        assert_eq!(scenario::count_of("dialog:body:scroll_y"), Some(offset));
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        h.app.start(command);
        h.frames(8);
        assert_card_top(&h);
    }
}

/// A tool's window opens at its first row, also to edit a feature, wherever the last one was
/// scrolled to; an open one stays where the user scrolled it.
#[test]
fn a_tool_window_opens_at_its_top_and_retains_user_scroll() {
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1280,"height":520}));
    h.app.run("solid.chamfer", json!({"edges":[[5,0,10]],"distance":1})).unwrap();
    let open = |h: &mut Harness, edit: bool| {
        if edit {
            h.call("ui.editFeature", json!({"feature":"Chamfer1"}));
        } else {
            h.app.start("solid.chamfer");
        }
        h.frames(8);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.editing.is_some() == edit));
        scenario::count_of("dialog:body:scroll_y")
    };
    for (first, then) in [(false, true), (true, false), (false, false)] {
        assert_eq!(open(&mut h, first), Some(0.0), "editing {first}");
        scroll_card(&mut h, -400.0);
        let offset = scenario::count_of("dialog:body:scroll_y").unwrap();
        assert!(offset > 0.0, "the form must be taller than its window");
        h.frames(8);
        assert_eq!(scenario::count_of("dialog:body:scroll_y"), Some(offset));
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        assert_eq!(open(&mut h, then), Some(0.0), "editing {then} after {first}");
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    }
}

/// Move/Copy starts over when its Object changes between bodies and faces: at its first row too.
#[test]
fn move_copy_goes_to_its_top_when_its_object_changes() {
    let mut h = fixture();
    h.call("ui.resize", json!({"width":1280,"height":420}));
    h.app.start("solid.move");
    h.frames(8);
    for object in ["Faces", "Bodies"] {
        // Little enough that the Object row stays in view.
        scroll_card(&mut h, -12.0);
        let offset = scenario::count_of("dialog:body:scroll_y").unwrap();
        assert!(offset > 0.0, "{object}: the form must be taller than its window");
        h.step(&json!({"click":{"handle":"dialog:Object"}})).unwrap();
        assert_eq!(scenario::count_of("dialog:body:scroll_y"), Some(offset), "{object}: opening the list moves nothing");
        h.step(&json!({"click":{"handle":format!("dialog:Object:{object}")}})).unwrap();
        h.frames(8);
        assert_eq!(h.app.dialog.as_ref().is_some_and(crate::dialogs_move::moving_faces), object == "Faces");
        assert_eq!(scenario::count_of("dialog:body:scroll_y"), Some(0.0), "{object}");
    }
}

#[test]
fn parameters_header_drag_retains_offset_and_bounds_the_card() {
    for layout in [LayoutMode::Docked, LayoutMode::Floating] {
        let mut h = fixture();
        h.call("ui.set", json!({"layout":layout}));
        h.app.start("parameters.change");
        h.frames(6);
        let rest = scenario::rect_of("dialog:header").unwrap();
        let title = scenario::handle_at("params:title").unwrap();
        h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x-180.0,"y1":title.y+100.0,"steps":8}));
        h.frames(6);
        let moved = scenario::rect_of("dialog:header").unwrap();
        assert!((moved.min - rest.min - egui::vec2(-180.0, 100.0)).length() < 2.0, "{layout:?}: {rest:?} -> {moved:?}");
        h.frames(6);
        assert_eq!(moved, scenario::rect_of("dialog:header").unwrap(), "offset survives idle frames");
        for delta in [egui::vec2(3000.0, 3000.0), egui::vec2(-3000.0, -3000.0)] {
            let title = scenario::handle_at("params:title").unwrap();
            h.call("ui.drag", json!({"x0":title.x,"y0":title.y,"x1":title.x+delta.x,"y1":title.y+delta.y,"steps":8}));
            h.frames(6);
            let card = scenario::rect_of("dialog:header").unwrap().union(scenario::rect_of("dialog:footer").unwrap());
            let viewport = crate::shell::tool_drag_rect(&h.app, crate::shell::content_rect(&h.app, h.app.viewport.rect.unwrap()));
            assert!(viewport.expand(2.0).contains_rect(card), "{layout:?}: {card:?} outside {viewport:?}");
            assert!(h.app.params.is_some());
        }
    }
}

fn physical_editor(h: &mut Harness) -> &mut crate::material_editor::Editor {
    let dialogs::Kind::Material { editor, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("physical material panel") };
    editor
}

#[test]
fn material_card_delete_keeps_sources_until_their_last_property_is_removed() {
    let mut h = Harness::new();
    h.call("ui.resize", json!({"width":1600,"height":1800}));
    h.app.start("material.assign");
    h.frames(3);
    h.step(&json!({"click":{"handle":"material:new"}})).unwrap();
    let draft = physical_editor(&mut h).draft.as_mut().unwrap();
    draft.card_enabled = true;
    draft.card.add_property("density", &draft.density);
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("dialog:section:{}", crate::tr!("material.editor.sources"))}})).unwrap();
    h.frames(2);
    let source_delete = "physical:source:source-1:remove";
    assert!(scenario::handle_at(source_delete).is_none());
    h.step(&json!({"click":{"handle":"physical:property:density:remove"}})).unwrap();
    h.frames(2);
    let card = &physical_editor(&mut h).draft.as_ref().unwrap().card;
    assert!(card.properties.is_empty());
    assert_eq!(card.sources.len(), 1);
    h.step(&json!({"click":{"handle":source_delete}})).unwrap();
    assert!(physical_editor(&mut h).draft.as_ref().unwrap().card.sources.is_empty());
}

fn physical_type(h: &mut Harness, field: &str, text: &str) {
    h.step(&json!({"click":{"handle":format!("material:field:{field}")}})).unwrap();
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":text})).unwrap();
}

#[test]
fn physical_material_clicked_save_then_cancel_persists_without_assigning_or_changing_mass() {
    let mut h = fixture();
    h.app.run("material.assign", json!({"bodies":["Body1"],"material":"Steel"})).unwrap();
    let assignments = h.app.session.doc.materials.clone();
    let mass = h.app.run("component.properties", json!({})).unwrap();
    let history = h.app.session.undo.len();
    h.app.start("material.assign");
    h.frames(3);
    h.step(&json!({"click":{"handle":"material:new"}})).unwrap();
    physical_type(&mut h, "name", "Unassigned authored material");
    h.step(&json!({"key":"Enter"})).unwrap();
    assert!(physical_editor(&mut h).editing(), "Enter belongs to the draft, never body assignment");
    assert!(dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err());
    physical_type(&mut h, "density", "0.8123456789012345");
    h.step(&json!({"click":{"handle":"material:save"}})).unwrap();
    assert!(!physical_editor(&mut h).editing());
    assert_eq!(h.app.session.undo.len(), history + 1);
    assert_eq!(h.app.session.doc.user_material("Unassigned authored material").unwrap().density, 0.8123456789012345);
    assert!(h.app.session.doc.user_material("Unassigned authored material").unwrap().physical_card.is_none());
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.session.doc.materials, assignments);
    assert_eq!(h.app.run("component.properties", json!({})).unwrap(), mass);
    let reopened = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
    assert_eq!(reopened.user_materials, h.app.session.doc.user_materials);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.user_material("Unassigned authored material").is_none());
    h.app.run("edit.redo", json!({})).unwrap();
    assert!(h.app.session.doc.user_material("Unassigned authored material").is_some());
    assert_eq!(h.app.session.doc.materials, assignments);
}

#[test]
fn physical_material_discard_and_invalid_save_leave_document_and_history_unchanged() {
    let mut h = fixture();
    let doc = h.app.session.doc.clone();
    let history = (h.app.session.undo.len(), h.app.session.redo.len());
    h.app.start("material.assign");
    h.frames(3);
    let revision = h.app.session.revision;
    h.step(&json!({"click":{"handle":"material:new"}})).unwrap();
    physical_type(&mut h, "name", "Invalid material");
    physical_type(&mut h, "density", "NaN");
    h.step(&json!({"click":{"handle":"material:save"}})).unwrap();
    assert!(physical_editor(&mut h).editing());
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!(history, (h.app.session.undo.len(), h.app.session.redo.len()));
    assert_eq!(revision, h.app.session.revision);
    h.step(&json!({"click":{"handle":"material:discard"}})).unwrap();
    assert!(!physical_editor(&mut h).editing());
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
    assert_eq!(history, (h.app.session.undo.len(), h.app.session.redo.len()));
    assert_eq!(revision, h.app.session.revision);
}

#[test]
fn physical_material_refused_save_keeps_its_message_until_the_draft_changes() {
    let mut h = fixture();
    h.app.start("material.assign");
    h.frames(3);
    h.step(&json!({"click":{"handle":"material:new"}})).unwrap();
    physical_type(&mut h, "name", "Steel");
    physical_type(&mut h, "density", "7.8");
    h.step(&json!({"click":{"handle":"material:save"}})).unwrap();
    assert!(physical_editor(&mut h).editing(), "a built-in name is refused");
    let refused = physical_editor(&mut h).error().map(str::to_owned);
    assert!(refused.as_deref().is_some_and(|e| e.contains("Steel")), "{refused:?}");
    h.frames(3);
    assert_eq!(physical_editor(&mut h).error().map(str::to_owned), refused, "the message stays while the draft does");
    // Renaming the draft takes the refusal away before Save is clicked again.
    physical_type(&mut h, "name", "Steel 2");
    h.frames(2);
    assert_eq!(physical_editor(&mut h).error(), None, "the message was about the name Steel, which is gone");
    // The message is about the command Save ran (#641): the same draft again is refused again.
    physical_type(&mut h, "name", "Steel");
    h.frames(2);
    h.step(&json!({"click":{"handle":"material:save"}})).unwrap();
    assert!(physical_editor(&mut h).editing());
    assert_eq!(physical_editor(&mut h).error().map(str::to_owned), refused, "the same reason again");
}

/// A refusal that depends on the design (the name is taken) goes once the design changes under
/// the same draft (#641): after an undo, Save would succeed.
#[test]
fn physical_material_refused_save_goes_when_the_design_changes() {
    let mut h = fixture();
    h.app.run("material.create", json!({"name":"Alu","density_g_cm3":2.7})).unwrap();
    h.app.start("material.assign");
    h.frames(3);
    h.step(&json!({"click":{"handle":"material:new"}})).unwrap();
    physical_type(&mut h, "name", "Alu");
    physical_type(&mut h, "density", "2.7");
    h.step(&json!({"click":{"handle":"material:save"}})).unwrap();
    assert!(physical_editor(&mut h).editing(), "a taken name is refused");
    let refused = physical_editor(&mut h).error().map(str::to_owned);
    assert!(refused.as_deref().is_some_and(|e| e.contains("Alu")), "{refused:?}");
    h.app.run("edit.undo", json!({})).unwrap();
    h.frames(2);
    assert!(physical_editor(&mut h).editing(), "the draft stays open");
    assert_eq!(physical_editor(&mut h).error(), None, "the design no longer has an Alu, so the message is stale");
}

fn complete_physical_card() -> serde_json::Value {
    let mut data = vec![
        json!({"kind":"density","kg_m3":750.1234567890123}),
        json!({"kind":"elasticity","model":{"symmetry":"orthotropic","axes":"wood_lrt",
            "young_moduli_pa":[12e9,12e9,12e9],"shear_moduli_pa":[5e9,5e9,5e9],"poisson_ratios":[0.2,0.2,0.2]}}),
        json!({"kind":"tensile_strength","pa":12345678.901234567}),
        json!({"kind":"compressive_strength","pa":23456789.01234567}),
        json!({"kind":"yield_strength","pa":34567890.12345678}),
        json!({"kind":"shear_strength","pa":45678901.23456789}),
        json!({"kind":"thermal_conductivity","w_m_k":[1.23456789012345,2.34567890123456,3.45678901234567],"axes":"material123"}),
        json!({"kind":"thermal_expansion","per_k":[-1.234567890123e-6,2.345678901234e-6,3.456789012345e-6],"axes":"wood_lrt"}),
        json!({"kind":"specific_heat","j_kg_k":1234.5678901234567}),
    ];
    let properties: Vec<_> = data
        .drain(..)
        .enumerate()
        .map(|(i, data)| {
            json!({"source_id":if i%2==0 {"author"} else {"analytic"},
        "conditions":{"temperature_k":293.15123456789,"moisture_dry_basis_kg_kg":0.1234567890123456,"strain_rate_per_s":0.0012345678901234567,
            "state":" Original synthetic fixture "},"data":data})
        })
        .collect();
    json!({"schema_version":1,"designation":"Original complete synthetic card","family":"wood",
        "sources":[
            {"id":"author","title":"Original illustrative authoring","kind":"illustrative","license":"MIT OR Apache-2.0","reference":"fixture:original"},
            {"id":"analytic","title":"Original analytic constants","kind":"user_supplied","license":null,"reference":null},
            {"id":"retained","title":"Unused original source retained exactly","kind":"illustrative","license":"MIT","reference":"fixture:unused"}],
        "properties":properties})
}

#[test]
fn elasticity_models_keep_independent_draft_constants() {
    let mut draft = crate::material_editor::PropertyDraft::empty("elasticity", String::new());
    draft.values = vec!["200e9".into(), "0.3".into()];
    draft.set_elasticity_model(true);
    assert_eq!(draft.values, vec![""; 9]);
    draft.values[0] = "90e9".into();
    draft.set_elasticity_model(false);
    assert_eq!(draft.values, ["200e9", "0.3"]);
    draft.set_elasticity_model(true);
    assert_eq!(draft.values[0], "90e9");
}

#[test]
fn physical_material_editor_preserves_all_sources_conditions_anisotropy_and_pbr_on_rename() {
    let mut h = fixture();
    let card = complete_physical_card();
    h.app
        .run(
            "material.create",
            json!({"name":"Complete substrate","density_g_cm3":0.8123456789012345,"physical_card":card,
        "color":"#a17643","pbr":{"metallic":0.3,"roughness":0.2712345678901234,"dielectric_ior":1.5512345678901234}}),
        )
        .unwrap();
    h.app.run("material.assign", json!({"bodies":["Body1"],"material":"Complete substrate"})).unwrap();
    let original = h.app.session.doc.user_material("Complete substrate").unwrap().clone();
    let mass = h.app.run("component.properties", json!({})).unwrap()["total"].clone();
    h.app.start("material.assign");
    let selected = h.app.session.doc.material_names().iter().position(|n| n == "Complete substrate").unwrap();
    let dialogs::Kind::Material { index, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("physical material") };
    *index = selected;
    h.frames(3);
    h.step(&json!({"click":{"handle":"material:edit"}})).unwrap();
    let draft = physical_editor(&mut h).draft.as_ref().unwrap().clone();
    assert_eq!(draft.card.build().unwrap(), *original.physical_card.as_ref().unwrap().card());
    assert!(draft.command(&h.app.session.doc).unwrap().is_none(), "unmodified fields must not be rewritten");
    h.frames(3);
    physical_type(&mut h, "name", "Renamed complete substrate");
    // The full form scrolls; command preparation is the same Save operation tested by clicking above.
    let mut dialog = h.app.dialog.take().unwrap();
    let dialogs::Kind::Material { index, editor } = &mut dialog.kind else { panic!("physical material") };
    let history = h.app.session.undo.len();
    editor.save(&mut h.app, index).unwrap();
    assert_eq!(h.app.session.undo.len(), history + 1);
    h.app.dialog = Some(dialog);
    dialogs::cancel(&mut h.app);
    let saved = h.app.session.doc.user_material("Renamed complete substrate").unwrap();
    let mut expected_appearance = original.appearance.clone();
    expected_appearance.as_mut().unwrap().name = "Renamed complete substrate".into();
    assert_eq!(saved.appearance, expected_appearance);
    assert_eq!(saved.physical_card, original.physical_card);
    assert_eq!(saved.density, original.density);
    assert_eq!(h.app.run("component.properties", json!({})).unwrap()["total"], mass);
    let mut editor = crate::material_editor::Editor::default();
    editor.begin(&h.app.session.doc, Some("Renamed complete substrate"), false);
    assert!(editor.draft.as_ref().unwrap().command(&h.app.session.doc).unwrap().is_none());
    let reopened = solidcraft_engine::doc::Document::from_json(&h.app.session.doc.to_json()).unwrap();
    assert_eq!(reopened.user_materials, h.app.session.doc.user_materials);
    h.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.user_material("Complete substrate"), Some(&original));
    h.app.run("edit.redo", json!({})).unwrap();
    assert_eq!(h.app.session.doc.user_material("Renamed complete substrate").unwrap().physical_card, original.physical_card);
}

#[test]
fn physical_material_duplicate_preserves_visual_values_and_keeps_builtin_immutable() {
    let mut h = fixture();
    let builtins = h.app.session.execute("material.list", &json!({})).unwrap();
    let density = h.app.session.doc.material_density("Aluminum").unwrap();
    let look = h.app.session.doc.material_look("Aluminum").unwrap();
    let assignments = h.app.session.doc.materials.clone();
    h.app.start("material.assign");
    let selected = h.app.session.doc.material_names().iter().position(|n| n == "Aluminum").unwrap();
    let dialogs::Kind::Material { index, .. } = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("physical material") };
    *index = selected;
    h.frames(3);
    h.step(&json!({"click":{"handle":"material:duplicate"}})).unwrap();
    physical_type(&mut h, "name", "Duplicated substrate");
    h.step(&json!({"click":{"handle":"material:save"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    let saved = h.app.session.doc.user_material("Duplicated substrate").unwrap();
    assert_eq!(saved.density, density);
    assert!(saved.physical_card.is_none());
    let copied = saved.appearance.as_ref().unwrap();
    assert_eq!((copied.color, copied.opacity, copied.pbr), (look.color, look.opacity, look.pbr));
    assert_eq!(h.app.session.doc.materials, assignments);
    let after = h.app.session.execute("material.list", &json!({})).unwrap();
    assert_eq!(&after["materials"].as_array().unwrap()[..14], builtins["materials"].as_array().unwrap().as_slice());
}

/// #33493: a material is given its look where it is defined: colour, opacity and surface response.
/// A body made of it shows that look, a body with an appearance of its own keeps that, and the look
/// can be changed and taken away again.
#[test]
fn a_material_gets_its_own_look_in_its_editor_and_its_bodies_show_it() {
    let mut h = fixture();
    let shown = |h: &Harness| {
        let body = h.app.session.model.state().body("Body1").expect("the body").clone();
        h.app.session.doc.model_body_look(&body).map(|l| (l.color, l.opacity, l.pbr))
    };
    h.app.start("material.assign");
    h.frames(3);
    h.step(&json!({"click":{"handle":"material:new"}})).unwrap();
    physical_type(&mut h, "name", "Customer brass");
    physical_type(&mut h, "density", "8.4");
    let draft = physical_editor(&mut h).draft.clone().unwrap();
    let (_, params) = draft.command(&h.app.session.doc).unwrap().unwrap();
    assert!(!draft.look_enabled && params.get("color").is_none(), "no look unless one is asked for: {params}");
    assert!(scenario::handle_at("appearance:pbr").is_none());
    h.step(&json!({"click":{"handle":"material:look"}})).unwrap();
    h.frames(2);
    assert!(physical_editor(&mut h).draft.as_ref().unwrap().look_enabled);
    h.step(&json!({"click":{"handle":"appearance:pbr"}})).unwrap();
    h.frames(2);
    let draft = physical_editor(&mut h).draft.as_mut().unwrap();
    assert_eq!(draft.look.pbr, Some(Default::default()), "the surface response of the Appearance window");
    draft.look.color = [200, 160, 60];
    h.frames(2);
    h.step(&json!({"click":{"handle":"material:save"}})).unwrap();
    assert_eq!(physical_editor(&mut h).error(), None);
    let look = h.app.session.doc.user_material("Customer brass").unwrap().appearance.clone().expect("a look");
    assert_eq!((look.color, look.opacity, look.pbr), ([200, 160, 60], 1.0, Some(Default::default())));
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.app.run("material.assign", json!({"bodies":["Body1"],"material":"Customer brass"})).unwrap();
    assert_eq!(shown(&h), Some(([200, 160, 60], 1.0, Some(Default::default()))), "the body shows its material's look");

    // Changed in the editor, with the surface response off: the opacity counts again.
    let mut editor = crate::material_editor::Editor::default();
    editor.begin(&h.app.session.doc, Some("Customer brass"), false);
    let draft = editor.draft.as_mut().unwrap();
    assert!(draft.look_enabled && draft.command(&h.app.session.doc).unwrap().is_none(), "nothing to save yet");
    (draft.look.pbr, draft.look.opacity) = (None, 0.5);
    editor.save(&mut h.app, &mut 0).unwrap();
    assert_eq!(shown(&h), Some(([200, 160, 60], 0.5, None)));
    // The body's own appearance comes first.
    h.app.run("appearance.assign", json!({"bodies":["Body1"],"color":"#102030"})).unwrap();
    assert_eq!(shown(&h).map(|l| l.0), Some([16, 32, 48]));
    h.app.run("edit.undo", json!({})).unwrap();
    // Taken away: the material has no look, and its body shows none.
    editor.begin(&h.app.session.doc, Some("Customer brass"), false);
    editor.draft.as_mut().unwrap().look_enabled = false;
    editor.save(&mut h.app, &mut 0).unwrap();
    assert_eq!(h.app.session.doc.user_material("Customer brass").unwrap().appearance, None);
    assert_eq!(shown(&h), None);
}

#[test]
fn physical_material_draft_rejects_invalid_constants_and_stale_edits_atomically() {
    let mut h = fixture();
    h.app.run("material.create", json!({"name":"Shared substrate","density_g_cm3":0.8,"physical_card":complete_physical_card()})).unwrap();
    let mut editor = crate::material_editor::Editor::default();
    editor.begin(&h.app.session.doc, Some("Shared substrate"), false);
    let mut invalid = editor.draft.as_ref().unwrap().clone();
    invalid.card.properties.iter_mut().find(|p| p.kind == "elasticity").unwrap().values[0] = "-1".into();
    assert!(invalid.command(&h.app.session.doc).is_err());
    invalid = editor.draft.as_ref().unwrap().clone();
    invalid.card.properties.iter_mut().find(|p| p.kind == "density").unwrap().values[0].clear();
    assert!(invalid.command(&h.app.session.doc).is_err(), "missing values must not become invented zeroes");
    h.app.run("material.edit", json!({"material":"Shared substrate","density_g_cm3":0.9})).unwrap();
    let before = h.app.session.doc.clone();
    let history = (h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.revision);
    assert!(editor.save(&mut h.app, &mut 0).is_err());
    assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc));
    assert_eq!(history, (h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.revision));
}

/// #12219: on a new engineering property card, an added Density property starts at the
/// material's assigned density (g/cm³ in kg/m³), and the card's first property brings a User
/// supplied source with it, so the card can be saved without looking one up first.
#[test]
fn a_new_cards_density_takes_the_assigned_density_and_can_be_saved() {
    let h = fixture();
    let doc = h.app.session.doc.clone();
    let mut editor = crate::material_editor::Editor::default();
    editor.begin(&doc, None, false);
    let draft = editor.draft.as_mut().unwrap();
    draft.name = "V4A stainless steel".into();
    draft.density = "7.85".into();
    draft.card_enabled = true;
    draft.card.designation = "1.4401".into();
    assert!(draft.card.sources.is_empty());
    draft.card.add_property("density", &draft.density);
    let density = draft.card.properties.iter().find(|p| p.kind == "density").expect("a density property");
    assert_eq!(density.values, vec!["7850".to_string()]);
    assert_eq!(draft.card.sources.len(), 1, "{:?}", draft.card.sources);
    let source = &draft.card.sources[0];
    assert_eq!(source.kind, solidcraft_engine::doc::physical_material::SourceKind::UserSupplied);
    assert_eq!(density.source_id, source.id);
    assert!(!source.title.trim().is_empty());
    assert!(draft.command(&doc).is_ok(), "{:?}", draft.command(&doc));
    // A second property uses the same source; no second source is made.
    draft.card.add_property("yield_strength", &draft.density);
    assert_eq!(draft.card.sources.len(), 1);
    assert!(draft.card.properties.iter().all(|p| p.source_id == source_id(&draft.card)));
    // Without an assigned density the Density property starts empty, as before.
    let mut empty = crate::material_editor::Editor::default();
    empty.begin(&doc, None, false);
    let draft = empty.draft.as_mut().unwrap();
    draft.card.add_property("density", &draft.density);
    assert_eq!(draft.card.properties[0].values, vec![String::new()]);
    // A tiny density is not rounded to 0 kg/m³, which no card accepts.
    let mut tiny = crate::material_editor::Editor::default();
    tiny.begin(&doc, None, false);
    let draft = tiny.draft.as_mut().unwrap();
    draft.name = "Aerogel trace".into();
    draft.density = "0.0000000001".into();
    draft.card_enabled = true;
    draft.card.designation = "trace".into();
    draft.card.add_property("density", &draft.density);
    let value: f64 = draft.card.properties[0].values[0].parse().unwrap();
    assert!(value > 0.0, "{value}");
    assert!(draft.command(&doc).is_ok(), "{:?}", draft.command(&doc));
}

fn source_id(card: &crate::material_editor::CardDraft) -> String {
    card.sources.first().map(|s| s.id.clone()).unwrap_or_default()
}

fn configuration_cells() -> Harness {
    let mut h = fixture();
    h.app.run("parameters.add", json!({"name":"height","expression":"5 mm"})).unwrap();
    h.app.run("config.configure", json!({"params":["width","height"]})).unwrap();
    for name in ["Small", "Large"] {
        h.app.run("config.row", json!({"name":name})).unwrap();
    }
    h.app.start("config.table");
    h.frames(4);
    h
}

fn config_cell(h: &Harness, row: &str, column: usize) -> String {
    h.app.session.doc.configs.rows.iter().find(|r| r.name == row).and_then(|r| r.cells.get(column).cloned()).unwrap_or_default()
}

/// Enter commits a configuration cell and moves down its column with the text selected,
/// Shift+Enter moves up, the last row's Enter only commits, and arrows stay with the caret.
#[test]
fn configuration_enter_moves_down_the_column_and_shift_enter_up() {
    let mut h = configuration_cells();
    let rows: Vec<String> = h.app.session.doc.configs.rows.iter().map(|r| r.name.clone()).collect();
    assert_eq!(rows.len(), 3, "{rows:?}");
    let (first, second, third) = (&rows[0], &rows[1], &rows[2]);
    h.run(&json!([{"click":{"handle":format!("config:cell:{first}:param:width")}}, {"key":"A","cmd":true}, {"text":"11 mm"}, {"key":"Enter"}]))
        .unwrap();
    h.frames(2);
    assert_eq!(config_cell(&h, first, 0), "11 mm", "Enter commits the cell");
    h.run(&json!([{"text":"12 mm"}, {"key":"ArrowDown"}, {"key":"ArrowUp"}, {"key":"Enter"}])).unwrap();
    h.frames(2);
    assert_eq!(config_cell(&h, second, 0), "12 mm", "the cell below took the keyboard with its text selected; arrows stayed in it");
    h.run(&json!([{"text":"13 mm"}, {"key":"Enter"}])).unwrap();
    h.frames(2);
    assert_eq!(config_cell(&h, third, 0), "13 mm");
    assert!(h.app.dialog.is_some(), "Enter leaves the table open");
    h.run(&json!([{"click":{"handle":format!("config:cell:{third}:param:width")}}, {"key":"A","cmd":true}, {"text":"14 mm"}, {"key":"Enter","shift":true}])).unwrap();
    h.frames(2);
    assert_eq!(config_cell(&h, third, 0), "14 mm", "Shift+Enter commits");
    h.run(&json!([{"text":"15 mm"}, {"key":"Enter"}])).unwrap();
    h.frames(2);
    assert_eq!(config_cell(&h, second, 0), "15 mm", "Shift+Enter moved up the column");
}

/// Tab and Shift+Tab move along a configuration row and wrap to the next or previous row, each
/// cell's text selected.
#[test]
fn configuration_tab_moves_along_the_row_and_wraps() {
    let mut h = configuration_cells();
    let rows: Vec<String> = h.app.session.doc.configs.rows.iter().map(|r| r.name.clone()).collect();
    let (first, second) = (&rows[0], &rows[1]);
    h.run(&json!([{"click":{"handle":format!("config:cell:{first}:param:width")}}, {"frames":2}, {"key":"Tab"}, {"frames":2}, {"text":"6 mm"}, {"frames":1}, {"key":"Tab"}, {"frames":2}])).unwrap();
    assert_eq!(config_cell(&h, first, 1), "6 mm", "Tab went to the row's next cell with its text selected");
    h.run(&json!([{"text":"20 mm"}, {"frames":1}, {"key":"Tab","shift":true}, {"frames":2}])).unwrap();
    assert_eq!(config_cell(&h, second, 0), "20 mm", "Tab at the row's end wrapped to the next row");
    h.run(&json!([{"text":"7 mm"}, {"frames":1}, {"key":"Enter"}, {"frames":2}])).unwrap();
    assert_eq!(config_cell(&h, first, 1), "7 mm", "Shift+Tab wrapped back to the end of the row above");
}

/// Escape in a configuration cell leaves the saved value alone.
#[test]
fn configuration_escape_discards_a_cell_edit() {
    let mut h = configuration_cells();
    let first = h.app.session.doc.configs.rows[0].name.clone();
    let before = config_cell(&h, &first, 0);
    h.run(&json!([{"click":{"handle":format!("config:cell:{first}:param:width")}}, {"key":"A","cmd":true}, {"text":"99 mm"}, {"key":"Escape"}]))
        .unwrap();
    h.frames(3);
    assert_eq!(config_cell(&h, &first, 0), before, "Escape discards");
}

/// A suppression column is a check box ([T-692](https://tickets.solidcraft.io/t/692)): a click or
/// Space toggles it, and Tab and Enter move on from it, as from a value cell, without toggling.
#[test]
fn configuration_suppression_cells_are_check_boxes() {
    let mut h = fixture();
    let feature = h.app.session.doc.features[0].name.clone();
    h.app.run("config.configure", json!({"params":["width"],"features":[feature]})).unwrap();
    h.app.run("config.row", json!({"name":"Small"})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    let suppressed = |h: &Harness, row: &str| config_cell(h, row, 1);
    let rows: Vec<String> = h.app.session.doc.configs.rows.iter().map(|r| r.name.clone()).collect();
    let (first, second) = (&rows[0], &rows[1]);
    assert_eq!(suppressed(&h, first), "false");
    let column = format!("suppress:{feature}");
    let checkbox = h.output.accesskit_update.as_ref().unwrap().nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::CheckBox).count();
    assert!(checkbox >= 2, "one check box per row, not a text box");
    h.step(&json!({"click":{"handle":format!("config:cell:{first}:{column}")}})).unwrap();
    h.frames(2);
    assert_eq!(suppressed(&h, first), "true", "a click suppresses");
    h.run(&json!([{"key":"Space"}, {"frames":2}])).unwrap();
    assert_eq!(suppressed(&h, first), "false", "Space toggles the focused box");
    h.run(&json!([{"key":"Enter"}, {"frames":2}])).unwrap();
    assert_eq!(suppressed(&h, first), "false", "Enter moves on rather than toggling");
    h.run(&json!([{"key":"Space"}, {"frames":2}])).unwrap();
    assert_eq!(suppressed(&h, second), "true", "Enter moved down the column");
    h.run(&json!([{"click":{"handle":format!("config:cell:{first}:param:width")}}, {"frames":2}, {"key":"Tab"}, {"frames":2}, {"key":"Space"}, {"frames":2}]))
        .unwrap();
    assert_eq!(suppressed(&h, first), "true", "Tab lands in the box");
}

/// A resize edge stays under the mouse whatever its speed: a slow drag of many small steps
/// widens the card as much as one quick step does, on the Parameters card (docked and floating)
/// and on the Configurations card, and the first drag on the Parameters card's bottom edge starts
/// from the height the card shows. Each frame of a drag used to lose the card's frame margin, so
/// a slow drag outwards made the card narrower, and the first bottom drag jumped by the body's
/// unused room (#23917).
#[test]
fn card_resize_edges_follow_slow_and_fast_drags() {
    fn drag(h: &mut Harness, handle: &str, by: egui::Vec2, steps: u32) -> egui::Rect {
        let grip = scenario::rect_of(handle).unwrap();
        let (from, to) = (grip.center(), grip.center() + by);
        h.step(&json!({"drag":[[from.x, from.y],[to.x, to.y]], "steps": steps})).unwrap();
        h.frames(3);
        scenario::rect_of(handle).unwrap()
    }
    // The free edge is on the left (both cards dock right), so a drag to the left widens.
    for layout in [LayoutMode::Docked, LayoutMode::Floating] {
        let mut h = fixture();
        h.call("ui.set", json!({"layout":layout}));
        h.app.start("parameters.change");
        h.frames(4);
        for (dx, steps) in [(-40.0, 40), (-40.0, 1), (40.0, 40), (40.0, 1), (-25.0, 10)] {
            let before = scenario::rect_of("params:resize:side").unwrap();
            let after = drag(&mut h, "params:resize:side", egui::vec2(dx, 0.0), steps);
            let moved = after.left() - before.left();
            assert!((moved - dx).abs() <= 1.0, "{layout:?}: {dx} px in {steps} steps moved the edge {moved} px");
        }
        let before = scenario::rect_of("params:resize:bottom").unwrap();
        let after = drag(&mut h, "params:resize:bottom", egui::vec2(0.0, 30.0), 30);
        let moved = after.bottom() - before.bottom();
        assert!((moved - 30.0).abs() <= 1.0, "{layout:?}: the first bottom drag of 30 px moved the edge {moved} px");
    }
    let mut h = fixture();
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    for (dx, steps) in [(-40.0, 40), (40.0, 40)] {
        let before = scenario::rect_of("dialog:outer").unwrap();
        drag(&mut h, "config:resize:side", egui::vec2(dx, 0.0), steps);
        let after = scenario::rect_of("dialog:outer").unwrap();
        let grown = after.width() - before.width();
        assert!((grown + dx).abs() <= 1.0, "Configurations: {dx} px in {steps} steps changed the width by {grown} px");
    }
}

/// The Configurations card resizes by its edges and remembers it; a column's header divider sets
/// that column's width, kept by its column so adding another column doesn't move it; and long
/// headings get room for their names ([T-693](https://tickets.solidcraft.io/t/693)).
#[test]
fn configuration_card_and_columns_resize_and_remember() {
    let mut h = fixture();
    h.app.run("parameters.add", json!({"name":"a_rather_long_parameter_name","expression":"5 mm"})).unwrap();
    h.app.run("config.configure", json!({"params":["width","a_rather_long_parameter_name"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    let long = scenario::rect_of("dialog:column:configuration_table:a_rather_long_parameter_name").unwrap();
    let output = painted_frame(&mut h);
    assert!(!painted_text(&output, "a_rather_long_parameter_name", long).galley.elided, "a long heading has room for its name");

    // The card's free (left) edge widens it, and the width is kept.
    let card = scenario::rect_of("dialog:outer").unwrap();
    let side = scenario::rect_of("config:resize:side").unwrap();
    h.step(&json!({"drag":[[side.center().x, side.center().y],[side.center().x - 120.0, side.center().y]]})).unwrap();
    h.frames(3);
    let wider = scenario::rect_of("dialog:outer").unwrap();
    assert!(wider.width() > card.width() + 60.0, "{card:?} -> {wider:?}");
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    assert!((scenario::rect_of("dialog:outer").unwrap().width() - wider.width()).abs() < 1.0, "the card opens at the width it was given");

    // A column divider sets the width column's width, which stays when a column is added.
    let width = scenario::rect_of("dialog:column:configuration_table:width").unwrap();
    let divider = scenario::rect_of("dialog:column_divider:configuration_table:1").unwrap();
    h.step(&json!({"drag":[[divider.center().x, divider.center().y],[divider.center().x + 80.0, divider.center().y]]})).unwrap();
    h.frames(3);
    let dragged = scenario::rect_of("dialog:column:configuration_table:width").unwrap();
    assert!(dragged.width() > width.width() + 40.0, "{width:?} -> {dragged:?}");
    let feature = h.app.session.doc.features[0].name.clone();
    h.app.run("config.column", json!({"feature":feature})).unwrap();
    h.frames(4);
    let kept = scenario::rect_of("dialog:column:configuration_table:width").unwrap();
    assert!((kept.width() - dragged.width()).abs() < 1.0, "{dragged:?} -> {kept:?}");

    // The configuration names are held at the left while the table scrolls sideways.
    assert_eq!(
        scenario::rect_of("dialog:column:configuration_table:Configuration").unwrap().x_range(),
        scenario::rect_of("dialog:table:configuration_table:Default:cell:Configuration").unwrap().x_range()
    );
}

/// When the design no longer matches the active configuration, Update sits beside Apply and takes
/// the design's values into the row; a change the table has no column for is named below it
/// ([T-686](https://tickets.solidcraft.io/t/686)).
#[test]
fn configuration_update_takes_the_designs_values_into_the_active_row() {
    let mut h = fixture();
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);
    assert!(scenario::handle_at("config:update:Default").is_none(), "nothing to update while the design matches the row");
    h.app.run("parameters.change", json!({"name":"width","expression":"25 mm"})).unwrap();
    let feature = h.app.session.doc.features[0].id;
    h.app.run("timeline.suppress", json!({"feature":feature,"suppressed":true})).unwrap();
    h.frames(4);
    h.step(&json!({"click":{"handle":"config:update:Default"}})).unwrap();
    h.frames(3);
    assert_eq!(config_cell(&h, "Default", 0), "25 mm");
    assert!(h.app.session.doc.configuration_matches());
    assert!(scenario::handle_at("config:update:Default").is_none(), "the design matches the row again");
    assert!(scenario::rect_of("dialog:report:not_captured").is_some(), "the suppression without a column is named");
}

/// Configurations as columns ([T-690](https://tickets.solidcraft.io/t/690)): the same table the
/// other way round, a row per parameter and a column per configuration. Cells edit as before;
/// Enter goes down to the configuration's next value and Tab across to the next configuration.
#[test]
fn configurations_as_columns_swap_the_table_and_its_keys() {
    let mut h = configuration_cells();
    let rows: Vec<String> = h.app.session.doc.configs.rows.iter().map(|r| r.name.clone()).collect();
    let (first, second) = (&rows[0], &rows[1]);
    h.step(&json!({"click":{"handle":"config:as_columns"}})).unwrap();
    h.frames(3);
    assert!(scenario::rect_of("dialog:table:configuration_table_swapped:viewport").is_some(), "the swapped table is shown");
    assert!(scenario::rect_of(&format!("dialog:column:configuration_table_swapped:{second}")).is_some(), "a column per configuration");
    h.run(&json!([{"click":{"handle":format!("config:cell:{first}:param:width")}}, {"key":"A","cmd":true}, {"text":"11 mm"}, {"key":"Enter"}, {"frames":2}]))
        .unwrap();
    assert_eq!(config_cell(&h, first, 0), "11 mm", "Enter commits the cell");
    h.run(&json!([{"text":"6 mm"}, {"frames":1}, {"key":"Tab"}, {"frames":2}])).unwrap();
    assert_eq!(config_cell(&h, first, 1), "6 mm", "Enter went down to the configuration's next value");
    h.run(&json!([{"text":"7 mm"}, {"frames":1}, {"key":"Enter"}, {"frames":2}])).unwrap();
    assert_eq!(config_cell(&h, second, 1), "7 mm", "Tab went across to the next configuration");
    // The choice is the viewer's: the design is unchanged by it, and it is kept for next time.
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    h.app.start("config.table");
    h.frames(3);
    assert!(scenario::rect_of("dialog:table:configuration_table_swapped:viewport").is_some(), "kept when the table opens again");
    h.step(&json!({"click":{"handle":"config:as_columns"}})).unwrap();
    h.frames(3);
    assert!(scenario::rect_of("dialog:table:configuration_table:viewport").is_some(), "and switched back");
}

/// In Configurations-as-columns mode, the top bar converts "+ Add column" to "+ Add row",
/// places a frozen "+" button in the top-right header corner behind a vertical divider so
/// scrolling configuration columns reveal from its left, and the empty Configuration rules
/// table keeps a left margin on "No matching rows." aligned with its headers.
#[test]
fn configurations_as_columns_top_bar_and_empty_rules_margin() {
    let mut h = configuration_cells();
    let t = solidcraft_theme::Tokens::get();
    // Default mode: "+ Add column" on the top bar, "+ Add configuration" below the table.
    assert!(scenario::rect_of("dialog:menu:Add Column").is_some());
    assert!(scenario::rect_of("dialog:menu:Add Row").is_none());
    let bottom_add = scenario::rect_of("dialog:table:configuration_table:add").unwrap();
    let col_btn = scenario::rect_of("dialog:menu:Add Column").unwrap();
    assert!(bottom_add.top() > col_btn.bottom(), "Add configuration sits below the table in rows mode");

    // Empty Configuration rules table: "No matching rows." aligns with the first column header.
    let rules_vp = scenario::rect_of("dialog:table:configuration_rules:viewport").unwrap();
    let rules_header = scenario::rect_of("dialog:column:configuration_rules:Enabled").unwrap();
    let rules_note = scenario::rect_of("dialog:note:configuration_rules").unwrap();
    assert!(
        rules_note.left() >= rules_vp.left() + t.space_12 - 1.0,
        "No matching rows should not touch the left edge: note={rules_note:?}, viewport={rules_vp:?}"
    );
    assert!(
        (rules_note.left() - rules_header.left()).abs() <= 1.0,
        "No matching rows should line up with the Enabled header: note={rules_note:?}, header={rules_header:?}"
    );

    // Switch to Configurations as columns.
    let toggle_before = scenario::handle_at("config:as_columns").unwrap();
    h.step(&json!({"click":{"handle":"config:as_columns"}})).unwrap();
    h.frames(3);
    assert!(scenario::rect_of("dialog:menu:Add Column").is_none(), "Add column is replaced in columns mode");
    let row_btn = scenario::rect_of("dialog:menu:Add Row").unwrap();
    let toggle_after = scenario::handle_at("config:as_columns").unwrap();
    assert!(
        (row_btn.width() - col_btn.width()).abs() <= 0.5 && (toggle_after.x - toggle_before.x).abs() <= 0.5,
        "Configurations as columns checkbox stays put when Add column becomes Add row: col={col_btn:?}, row={row_btn:?}, toggle={toggle_before:?}->{toggle_after:?}"
    );
    let plus_btn = scenario::rect_of("dialog:table:configuration_table_swapped:add").unwrap();
    let table_vp = scenario::rect_of("dialog:table:configuration_table_swapped:viewport").unwrap();
    let divider = scenario::rect_of("dialog:table:configuration_table_swapped:frozen_right_divider").unwrap();
    let first_col = scenario::rect_of("dialog:column:configuration_table_swapped:Default").unwrap();
    assert!(
        (plus_btn.center().y - first_col.center().y).abs() <= 2.0,
        "+ button sits in the swapped table header row: plus={plus_btn:?}, header={first_col:?}"
    );
    assert!(
        plus_btn.right() <= table_vp.right() && plus_btn.right() >= table_vp.right() - t.space_16,
        "+ button is pinned in the top-right corner of the table: plus={plus_btn:?}, table={table_vp:?}"
    );
    assert!(divider.left() < plus_btn.left(), "vertical divider separates scrollable columns from +");

    // Clicking "+ Add row" opens the same filtered menu; clicking "+" adds a configuration column
    // and keeps "+" frozen at the right edge even when columns overflow and scroll sideways.
    h.step(&json!({"click":{"handle":"dialog:menu:Add Row"}})).unwrap();
    h.frames(2);
    assert!(scenario::handle_at("dialog:menu:Add Row:filter").is_some(), "Add row opens the filterable item menu");
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    let before = h.app.session.doc.configs.rows.len();
    for _ in 0..4 {
        h.step(&json!({"click":{"handle":"dialog:table:configuration_table_swapped:add"}})).unwrap();
        h.frames(3);
    }
    assert_eq!(h.app.session.doc.configs.rows.len(), before + 4, "+ in the header adds configurations");
    let plus_overflow = scenario::rect_of("dialog:table:configuration_table_swapped:add").unwrap();
    let vp_overflow = scenario::rect_of("dialog:table:configuration_table_swapped:viewport").unwrap();
    assert!(
        plus_overflow.right() <= vp_overflow.right() && (plus_overflow.right() - plus_btn.right()).abs() <= 2.0,
        "+ stays frozen at the right edge when columns overflow: before={plus_btn:?}, overflow={plus_overflow:?}, vp={vp_overflow:?}"
    );
}

/// Clicking the header "+" button in the same frame as leaving an edited parameter cell commits
/// the pending edit before copying the active configuration into the new one.
#[test]
fn swapped_plus_button_copies_pending_same_frame_cell_edit() {
    let mut h = configuration_cells();
    let active = h.app.session.doc.configs.rows[0].name.clone();
    h.step(&json!({"click":{"handle":"config:as_columns"}})).unwrap();
    h.frames(3);
    // Focus Default's width cell and type a new value without pressing Enter so the draft is still pending.
    h.run(&json!([{"click":{"handle":format!("config:cell:{active}:param:width")}}, {"key":"A","cmd":true}, {"text":"55 mm"}, {"frames":1}]))
        .unwrap();
    let plus = scenario::handle_at("dialog:table:configuration_table_swapped:add").unwrap();
    let before_count = h.app.session.doc.configs.rows.len();
    // Same-frame press + release on "+": value_cell commits "55 mm" before config.row copies active.
    h.frame_with(vec![
        egui::Event::PointerMoved(plus),
        egui::Event::PointerButton { pos: plus, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
        egui::Event::PointerButton { pos: plus, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
    ]);
    h.frames(2);
    assert_eq!(h.app.session.doc.configs.rows.len(), before_count + 1, "+ added a configuration");
    let created = h.app.session.doc.configs.rows.last().unwrap().name.clone();
    assert_eq!(config_cell(&h, &active, 0), "55 mm", "active configuration committed its draft");
    assert_eq!(config_cell(&h, &created, 0), "55 mm", "copied configuration includes the pending same-frame edit");
}

/// In Configurations-as-columns mode, double-clicking a configuration column heading opens the
/// inline rename editor: Escape cancels without renaming, Enter or losing focus commits the
/// rename, and a dragged width follows the renamed configuration.
#[test]
fn configurations_as_columns_double_click_header_renames_configuration() {
    let mut h = configuration_cells();
    let names = |h: &Harness| h.app.session.doc.configs.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
    let original = names(&h);
    let second = original[1].clone();

    h.step(&json!({"click":{"handle":"config:as_columns"}})).unwrap();
    h.frames(3);
    assert!(scenario::handle_at(&format!("config:name:{second}")).is_some(), "column header exposes rename handle");

    // Escape cancels an in-progress rename and leaves the dialog open.
    h.frames(40);
    h.step(&json!({"click":{"handle":format!("config:name:{second}")},"double":true})).unwrap();
    h.frames(2);
    assert!(scenario::handle_at(&format!("config:rename:{second}")).is_some(), "double-click opens inline header rename editor");
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"Cancelled"})).unwrap();
    h.step(&json!({"key":"Escape"})).unwrap();
    h.frames(2);
    assert!(h.app.dialog.is_some(), "Escape cancels only the rename editor, not the dialog");
    assert_eq!(names(&h), original, "Escape discards the rename");

    // Double-click and Enter commits the rename.
    h.frames(40);
    h.step(&json!({"click":{"handle":format!("config:name:{second}")},"double":true})).unwrap();
    h.frames(2);
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"Tall"})).unwrap();
    h.step(&json!({"key":"Enter"})).unwrap();
    h.frames(3);
    let mut expected = original.clone();
    expected[1] = "Tall".to_owned();
    assert_eq!(names(&h), expected, "Enter renames configuration column");
    assert!(scenario::handle_at("config:name:Tall").is_some(), "renamed header publishes new handle");

    // Drag the column wider, then rename by blurring focus and confirm the dragged width sticks.
    let before_drag = scenario::rect_of("dialog:column:configuration_table_swapped:Tall").unwrap();
    let divider = scenario::rect_of("dialog:column_divider:configuration_table_swapped:2").unwrap();
    h.step(&json!({"drag":[[divider.center().x, divider.center().y],[divider.center().x + 60.0, divider.center().y]]})).unwrap();
    h.frames(3);
    let dragged = scenario::rect_of("dialog:column:configuration_table_swapped:Tall").unwrap();
    assert!(dragged.width() > before_drag.width() + 30.0, "column resized: {before_drag:?} -> {dragged:?}");

    h.frames(40);
    h.step(&json!({"click":{"handle":"config:name:Tall"},"double":true})).unwrap();
    h.frames(2);
    h.step(&json!({"key":"A","cmd":true})).unwrap();
    h.step(&json!({"text":"Extra tall"})).unwrap();
    // Click Default's header (outside the rename field) to blur and commit.
    h.step(&json!({"click":{"handle":format!("config:name:{}", original[0])}})).unwrap();
    h.frames(3);
    expected[1] = "Extra tall".to_owned();
    assert_eq!(names(&h), expected, "blur commits configuration rename");
    let renamed = scenario::rect_of("dialog:column:configuration_table_swapped:Extra tall").unwrap();
    assert!((renamed.width() - dragged.width()).abs() <= 2.0, "dragged width follows renamed column: {dragged:?} -> {renamed:?}");
}
#[test]
fn configuration_joint_suppression_columns_add_toggle_activate_and_remove() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width": 1600, "height": 1200}));
    h.app.run("component.create", json!({"name": "Base", "grounded": true})).unwrap();
    h.app.run("solid.box", json!({"length": 20, "width": 20, "height": 10})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app.run("component.create", json!({"name": "Arm", "grounded": false})).unwrap();
    h.app.run("solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 0, 10]})).unwrap();
    h.app.run("component.activate", json!({"component": "root"})).unwrap();
    h.app
        .run(
            "joint.as_built",
            json!({
                "type": "revolute",
                "name": "Hinge",
                "a": "Base",
                "b": "Arm",
                "at": {"occurrence": "Base", "point": [0, 0, 10], "z": [0, 0, 1]},
                "limits": [[0, 180]]
            }),
        )
        .unwrap();
    h.app
        .run(
            "assembly.constraint.create",
            json!({
                "type": "angle",
                "name": "FixedAngle",
                "a": {"occurrence": "Base", "face": [10, 0, 5]},
                "b": {"occurrence": "Arm", "face": [20, 0, 15]},
                "angle": "30 deg"
            }),
        )
        .unwrap();

    h.app.start("config.table");
    h.frames(4);
    h.step(&json!({"click": {"handle": "dialog:menu:Add Column"}})).unwrap();
    h.frames(2);
    h.step(&json!({"click": {"handle": "dialog:menu:Add Column:filter"}})).unwrap();
    h.step(&json!({"text": "FixedAngle"})).unwrap();
    h.step(&json!({"key": "Enter"})).unwrap();
    h.frames(3);
    assert!(
        h.app.session.doc.configs.columns.iter().any(|c| matches!(c, solidcraft_engine::doc::config::Column::SuppressJoint(_))),
        "FixedAngle joint suppression column was added"
    );

    // Add a "Free" row and toggle the joint suppression checkbox in it.
    h.app.run("config.row", json!({"name": "Free"})).unwrap();
    h.frames(3);
    let angle_id = h.app.session.doc.assembly.joints[1].id;
    assert!(!h.app.session.doc.joint(angle_id).unwrap().suppressed);
    h.step(&json!({"click": {"handle": "config:cell:Free:suppress_joint:FixedAngle"}})).unwrap();
    h.frames(3);
    assert_eq!(config_cell(&h, "Free", 0), "true");

    h.step(&json!({"click": {"handle": "config:activate:Free"}})).unwrap();
    h.frames(3);
    assert!(h.app.session.doc.joint(angle_id).unwrap().suppressed);

    h.step(&json!({"click": {"handle": "config:activate:Default"}})).unwrap();
    h.frames(3);
    assert!(!h.app.session.doc.joint(angle_id).unwrap().suppressed);

    // Remove the joint column from the table via the header remove button.
    let header_rect = scenario::rect_of("dialog:column:configuration_table:Suppress Joint: FixedAngle").unwrap();
    h.step(&json!({"move": [header_rect.center().x, header_rect.center().y]})).unwrap();
    h.frames(2);
    let remove = scenario::rect_of("dialog:button:Suppress Joint: FixedAngle:×").unwrap();
    h.step(&json!({"click": [remove.center().x, remove.center().y]})).unwrap();
    h.frames(3);
    assert!(h.app.session.doc.configs.columns.is_empty(), "joint column removed from table");
}

#[test]
fn configuration_occurrence_suppression_targets_the_picked_copy() {
    use solidcraft_engine::doc::config::Column;
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1600,"height":1200}));
    let part = h.app.run("component.create", json!({"name":"Support"})).unwrap();
    let first = part["occurrence"].as_u64().unwrap();
    h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let copy = h.app.run("occurrence.copy", json!({"component":part["component"],"translate":[20,0,0]})).unwrap()["occurrence"].as_u64().unwrap();
    // Two placements may share a display name. The picker and headers distinguish
    // them by the same ids that the configuration retains.
    for o in &mut h.app.session.doc_mut().occurrences {
        o.name = "Support".into();
    }
    h.app.start("config.table");
    h.frames(4);
    for id in [copy, first] {
        h.step(&json!({"click":{"handle":"dialog:menu:Add Column"}})).unwrap();
        h.frames(2);
        let pick = h.widget(&format!("Suppress occurrence Support (#{id})")).unwrap();
        h.step(&json!({"click":pick})).unwrap();
        h.frames(4);
        assert!(scenario::rect_of(&format!("dialog:column:configuration_table:Suppress Occurrence: Support (#{id})")).is_some());
    }
    assert_eq!(h.app.session.doc.configs.columns, [Column::SuppressOccurrence(copy), Column::SuppressOccurrence(first)]);
    h.app.run("config.row", json!({"name":"Single"})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":format!("config:cell:Single:suppress_occurrence:{copy}")}})).unwrap();
    h.frames(3);
    assert_eq!(config_cell(&h, "Single", 0), "true");
    assert_eq!(config_cell(&h, "Single", 1), "false");
    h.step(&json!({"click":{"handle":"config:activate:Single"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.active_occurrences().map(|o| o.id).collect::<Vec<_>>(), [first]);
    h.step(&json!({"click":{"handle":"config:activate:Default"}})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.active_occurrences().count(), 2);

    let label = format!("Suppress Occurrence: Support (#{copy})");
    let header = scenario::rect_of(&format!("dialog:column:configuration_table:{label}")).unwrap();
    h.step(&json!({"move":[header.center().x,header.center().y]})).unwrap();
    h.frames(2);
    let remove = scenario::rect_of(&format!("dialog:button:{label}:×")).unwrap();
    h.step(&json!({"click":[remove.center().x,remove.center().y]})).unwrap();
    h.frames(3);
    assert_eq!(h.app.session.doc.configs.columns, [Column::SuppressOccurrence(first)]);
}

/// Two placements named `Support` are listed with their ids. A third whose own name reads like
/// the label of one of them (`Support (#<its id>)`, as an imported assembly can name it) takes
/// its id too: each entry of the Add Column menu names one placement. Before, two entries read
/// the same.
#[test]
fn configuration_occurrence_labels_each_name_one_placement() {
    let mut h = Harness::new();
    h.app.home.open = false;
    h.call("ui.resize", json!({"width":1600,"height":1200}));
    let part = h.app.run("component.create", json!({"name":"Support"})).unwrap();
    let first = part["occurrence"].as_u64().unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let copy = |h: &mut Harness| h.app.run("occurrence.copy", json!({"component":part["component"]})).unwrap()["occurrence"].as_u64().unwrap();
    let (second, third) = (copy(&mut h), copy(&mut h));
    for o in &mut h.app.session.doc_mut().occurrences {
        o.name = if o.id == third { format!("Support (#{first})") } else { "Support".into() };
    }
    h.app.start("config.table");
    h.frames(4);
    h.step(&json!({"click":{"handle":"dialog:menu:Add Column"}})).unwrap();
    h.frames(2);
    for label in [format!("Support (#{first})"), format!("Support (#{second})"), format!("Support (#{first}) (#{third})")] {
        assert_eq!(h.widgets(&format!("Suppress occurrence {label}")).len(), 1, "{label}");
    }
}

/// A projection of a part's sketch names the placement that sketch is drawn at: the part's first,
/// and the second while a row suppresses the first. Before, it went on naming the suppressed
/// placement, which the command refuses as no placement of the part.
#[test]
fn configuration_suppressed_placement_is_not_the_one_a_sketch_projection_names() {
    let mut h = Harness::new();
    let part = h.app.run("component.create", json!({"name":"Support"})).unwrap();
    let first = part["occurrence"].as_u64().unwrap();
    h.app.run("sketch.create", json!({"plane":"XY","name":"S"})).unwrap();
    h.app.run("sketch.point", json!({"point":[0,0]})).unwrap();
    h.app.run("sketch.finish", json!({})).unwrap();
    h.app.run("component.activate", json!({"component":0})).unwrap();
    let copy = h.app.run("occurrence.copy", json!({"component":part["component"],"translate":[20,0,0]})).unwrap();
    let second = copy["occurrence"].as_u64().unwrap();
    h.app.run("config.configure", json!({"occurrences":[first]})).unwrap();
    h.app.run("config.row", json!({"name":"Without first","values":{format!("suppress_occurrence:{first}"):true}})).unwrap();
    let named = |h: &Harness| {
        let mut params = json!({"refs":[{"sketch":"S","point":"p1"}]});
        crate::sketch_tools::projection_paths(&h.app, &mut params);
        params["refs"][0]["path"].clone()
    };
    assert_eq!(named(&h), json!([first]));
    h.app.run("config.activate", json!({"row":"Without first"})).unwrap();
    assert_eq!(named(&h), json!([second]));
}

#[test]
fn configuration_folder_suppression_columns_add_toggle_activate_and_remove() {
    let mut h = fixture();
    h.app.run("solid.box", json!({"corner":[20,0,0],"length":10,"width":10,"height":10,"name":"ExtraBox"})).unwrap();
    let reply = h.app.run("timeline.group", json!({"name":"ExtraGroup","features":["ExtraBox"]})).unwrap();
    let folder = solidcraft_engine::doc::ids::ObjectId::from_json(&reply["group"]).unwrap();
    h.app.run("config.configure", json!({"params":["width"]})).unwrap();
    h.app.start("config.table");
    h.frames(4);

    // Add the folder column via the Add Column popup menu.
    h.step(&json!({"click":{"handle":"dialog:menu:Add Column"}})).unwrap();
    h.frames(2);
    let pick = h.widget("Suppress folder ExtraGroup").unwrap();
    h.step(&json!({"click": pick})).unwrap();
    h.frames(4);
    assert_eq!(
        h.app.session.doc.configs.columns,
        vec![solidcraft_engine::doc::config::Column::Param("width".into()), solidcraft_engine::doc::config::Column::SuppressFolder(folder),]
    );
    let col_key = h.app.session.doc.config_key(&solidcraft_engine::doc::config::Column::SuppressFolder(folder));
    assert_eq!(col_key, "suppress_folder:ExtraGroup");

    // Add a second row, toggle the folder checkbox in that row, and activate it.
    h.app.run("config.row", json!({"name":"Suppressed"})).unwrap();
    h.frames(4);
    assert_eq!(config_cell(&h, "Suppressed", 1), "false");
    h.step(&json!({"click":{"handle":format!("config:cell:Suppressed:{col_key}")}})).unwrap();
    h.frames(2);
    assert_eq!(config_cell(&h, "Suppressed", 1), "true");
    h.step(&json!({"click":{"handle":"config:activate:Suppressed"}})).unwrap();
    h.frames(4);
    assert!(h.app.session.doc.find_feature("ExtraBox").unwrap().suppressed);

    // Switch back to Default so ExtraBox unsuppresses, then remove the folder column via header close.
    h.step(&json!({"click":{"handle":"config:activate:Default"}})).unwrap();
    h.frames(4);
    assert!(!h.app.session.doc.find_feature("ExtraBox").unwrap().suppressed);
    let header_rect = scenario::rect_of("dialog:column:configuration_table:Suppress Folder: ExtraGroup").unwrap();
    h.step(&json!({"move":[header_rect.center().x, header_rect.center().y]})).unwrap();
    h.frames(2);
    let remove = scenario::rect_of("dialog:button:Suppress Folder: ExtraGroup:×").unwrap();
    h.step(&json!({"click":[remove.center().x, remove.center().y]})).unwrap();
    h.frames(4);
    assert_eq!(h.app.session.doc.configs.columns, vec![solidcraft_engine::doc::config::Column::Param("width".into())]);
}

#[test]
fn configuration_duplicate_folder_headers_include_ids() {
    let mut h = fixture();
    h.app.run("solid.box", json!({"corner":[20,0,0],"length":10,"width":10,"height":10,"name":"B1"})).unwrap();
    h.app.run("solid.box", json!({"corner":[40,0,0],"length":10,"width":10,"height":10,"name":"B2"})).unwrap();
    let f1 = h.app.run("timeline.group", json!({"name":"Shared","features":["B1"]})).unwrap()["group"].as_u64().unwrap();
    let f2 = h.app.run("timeline.group", json!({"name":"Shared","features":["B2"]})).unwrap()["group"].as_u64().unwrap();
    h.app.run("config.configure", json!({"folders":[f1, f2]})).unwrap();
    h.app.start("config.table");
    h.frames(4);

    assert!(scenario::rect_of(&format!("dialog:column:configuration_table:Suppress Folder: Shared (#{f1})")).is_some());
    assert!(scenario::rect_of(&format!("dialog:column:configuration_table:Suppress Folder: Shared (#{f2})")).is_some());
}

#[test]
fn personal_materials_survive_preferences_and_seed_new_designs() {
    let mut source = Harness::new();
    source.app.run("material.create", json!({"name":"Workshop wood","density_g_cm3":0.7,"color":"#c8a573"})).unwrap();
    let original = source.app.session.doc.user_material("Workshop wood").unwrap().clone();
    source.app.run("file.new", json!({})).unwrap();
    assert_eq!(source.app.session.doc.user_material("Workshop wood"), Some(&original));
    source.app.run("file.new", json!({"new_tab":true})).unwrap();
    assert_eq!(source.app.session.doc.user_material("Workshop wood"), Some(&original));

    let mut restarted = Harness::new();
    restarted.app.load_prefs(&source.app.prefs());
    crate::prefs::apply_new_design(&mut restarted.app);
    assert_eq!(restarted.app.session.doc.user_material("Workshop wood"), Some(&original));
    assert!(restarted.app.session.doc.material_names().contains(&"Workshop wood".to_string()));
    // A local edit stays local; applying startup defaults never overwrites a design's copy.
    restarted.app.session.doc_mut().user_materials[0].density = 0.9;
    crate::prefs::apply_new_design(&mut restarted.app);
    assert_eq!(restarted.app.session.doc.user_material("Workshop wood").unwrap().density, 0.9);
    restarted.app.run("file.new", json!({})).unwrap();
    assert_eq!(restarted.app.session.doc.user_material("Workshop wood"), Some(&original));
    // A failed creation must not add a material to the personal library.
    assert!(restarted.app.run("material.create", json!({"name":"Invalid","density_g_cm3":-1})).is_err());
    restarted.app.run("file.new", json!({})).unwrap();
    assert!(restarted.app.session.doc.user_material("Invalid").is_none());
}

#[test]
fn personal_materials_full_library_reports_design_only_and_allows_replacement() {
    let mut h = Harness::new();
    h.app.run("material.create", json!({"name":"Saved 0","density_g_cm3":0.7})).unwrap();
    let template = h.app.session.doc.user_material("Saved 0").unwrap().clone();
    h.app.session.doc_mut().user_materials.clear();
    h.app.personal_materials = (0..solidcraft_engine::doc::MAX_USER_MATERIALS)
        .map(|i| {
            let mut material = template.clone();
            material.name = format!("Saved {i}");
            material
        })
        .collect();
    // This older design still has room even though the personal library is full.
    h.app.run("material.create", json!({"name":"Design only","density_g_cm3":0.8})).unwrap();
    assert!(h.app.session.doc.user_material("Design only").is_some());
    assert_eq!(h.app.personal_materials.len(), solidcraft_engine::doc::MAX_USER_MATERIALS);
    assert!(!h.app.personal_materials.iter().any(|m| m.name == "Design only"));
    let (message, _, error) = h.app.status.as_ref().unwrap();
    assert_eq!(message, "Saved in this design only: your personal library is full (1000 materials).");
    assert!(!error);

    h.app.status = None;
    h.app.run("material.create", json!({"name":"sAVED 0","density_g_cm3":1.2})).unwrap();
    assert!(h.app.status.is_none());
    assert_eq!(h.app.personal_materials.len(), solidcraft_engine::doc::MAX_USER_MATERIALS);
    let saved = h.app.personal_materials.iter().find(|m| m.name.eq_ignore_ascii_case("Saved 0")).unwrap();
    assert_eq!(saved.density, 1.2);
    let mut restarted = Harness::new();
    restarted.app.load_prefs(&h.app.prefs());
    crate::prefs::apply_new_design(&mut restarted.app);
    assert!(restarted.app.session.doc.user_material("Design only").is_none());
    assert_eq!(restarted.app.session.doc.user_material("sAVED 0").unwrap().density, 1.2);
}

#[test]
fn material_appearance_data_fit_is_a_draft_until_saved_and_keeps_its_sample() {
    let mut h = fixture();
    let grid = [[[0.5 / std::f64::consts::PI; 3]; 8]; 8];
    let sample = json!({"kind":"synthetic","source":"Half grey","conditions":"white light","permission":"embed_and_redistribute",
        "unit":"sr^-1","frame":"z_up_30_60","tangent_deg":0,"linear_srgb":grid});
    h.app.run("material.create", json!({"name":"Film","density_g_cm3":1.0,"surface_sample":sample.clone()})).unwrap();
    h.app.run("material.assign", json!({"material":"Film","bodies":["Body1"]})).unwrap();
    h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
    let before = h.app.session.doc.clone();
    h.app.start("material.assign");
    h.frames(3);
    assert!(h.widget("Synthetic surface sample").is_some());
    h.step(&json!({"click":{"handle":"material:edit"}})).unwrap();
    h.frames(3);
    h.step(&json!({"click":{"handle":"material:sample_fit"}})).unwrap();
    h.frames(2);
    assert_eq!(physical_editor(&mut h).draft.as_ref().unwrap().look.color, [188; 3]);
    assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc));
    h.step(&json!({"click":{"handle":"material:save"}})).unwrap();
    h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
    assert_eq!(h.app.session.doc.material_look("Film").unwrap().color, [188; 3]);
    assert_eq!(h.app.session.doc.surface_samples, before.surface_samples);
    h.app.run("edit.undo", json!({})).unwrap();
    assert!(h.app.session.doc.material_look("Film").is_none());
    assert_eq!(h.app.session.doc.surface_samples, before.surface_samples);
}

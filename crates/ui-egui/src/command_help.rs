//! Written help for the ribbon tooltips (#2758): two short sentences per command, shown under the
//! tool name when the pointer rests on its button. The names stay as they are; the help is a
//! separate message `help.<command id>` in the catalogs, so a tool without help keeps its plain
//! tooltip. A tool can also show an example picture under the text (see `ILLUSTRATIONS`); animations
//! are a later step. A new toolbar command ships with its help: `every_toolbar_command_has_help`
//! fails otherwise.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::icon_svg::{self, Look};
use crate::ui_kit::BackingTooltipExt as _;

/// The commands that have help text. Each one needs a `help.<id>` message in the catalogs.
pub const DOCUMENTED: &[&str] = &[
    "annotation.cancel",
    "annotation.datum.add",
    "annotation.finish",
    "annotation.frame.add",
    "annotation.plane.add",
    "appearance.assign",
    "assemble.begin",
    "assemble.cancel",
    "assemble.finish",
    "assembly.bom",
    "assembly.constraint.create",
    "assembly.drag_scope",
    "canvas.decal",
    "canvas.edit",
    "canvas.insert",
    "component.activate.parent",
    "component.break_link",
    "component.capture_position",
    "component.create",
    "component.finish_edit",
    "component.from_bodies",
    "component.insert_design",
    "component.properties",
    "component.revert_position",
    "component.update_links",
    "config.configure",
    "config.preview",
    "config.rules",
    "config.table",
    "construct.axis",
    "construct.axis.edge",
    "construct.axis.normal_to_face",
    "construct.axis.through_cylinder",
    "construct.axis.two_planes",
    "construct.axis.two_points",
    "construct.plane",
    "construct.plane.along_path",
    "construct.plane.at_angle",
    "construct.plane.axis_point",
    "construct.plane.midplane",
    "construct.plane.offset",
    "construct.plane.perpendicular",
    "construct.plane.square_to_line",
    "construct.plane.tangent",
    "construct.plane.three_points",
    "construct.plane.two_edges",
    "construct.point",
    "construct.point.along_path",
    "construct.point.average",
    "construct.point.center",
    "construct.point.edge_plane",
    "construct.point.three_planes",
    "construct.point.two_edges",
    "construct.point.vertex",
    "contact.check",
    "contact.create",
    "contact.disable_all",
    "contact.edit",
    "contact.enable_all",
    "contact.enable_sets",
    "contact.list",
    "document.inspect",
    "document.units",
    "drawing.export",
    "drawing.parts_list.renumber",
    "drawing.print",
    "drawing.revision",
    "drawing.revision_table",
    "drawing.sketch.create",
    "drawing.table.edit",
    "drawing.view.break",
    "drawing.view.detail",
    "edit.checkpoint",
    "edit.restore_checkpoint",
    "explode.create",
    "face.delete",
    "file.insert_gerber",
    "file.insert_mesh",
    "file.insert_step",
    "file.save_mesh",
    "file.send_to_app",
    "file.send_to_slicer",
    "form.blend.export",
    "form.blend.import",
    "form.edit_face",
    "form.extrude",
    "form.pipe",
    "form.prototype.close",
    "form.prototype.commit",
    "form.prototype.create",
    "form.prototype.insert_edge",
    "form.prototype.insert_points",
    "form.prototype.make_symmetric",
    "form.prototype.unweld",
    "form.prototype.validate",
    "form.prototype.weld",
    "form.refined_weld",
    "form.repair",
    "form.revolve",
    "form.surface",
    "frame.end_cap",
    "frame.end_plate",
    "frame.gusset",
    "frame.joint_plate",
    "frame.member",
    "frame.plate",
    "frame.rotate_member",
    "frame.trim",
    "gear.edit",
    "gear.insert",
    "generator.insert",
    "inspect.accessibility",
    "inspect.center_of_mass",
    "inspect.check_body",
    "inspect.colored_components",
    "inspect.compare",
    "inspect.continuity",
    "inspect.control_net",
    "inspect.curvature_comb",
    "inspect.curvature_map",
    "inspect.draft",
    "inspect.environment_map",
    "inspect.interference",
    "inspect.isocurve",
    "inspect.measure",
    "inspect.minimum_radius",
    "inspect.overhang",
    "inspect.section",
    "inspect.socket_reach",
    "inspect.surface_types",
    "inspect.thickness",
    "inspect.weld_check",
    "inspect.zebra",
    "joint.as_built",
    "joint.cam",
    "joint.create",
    "joint.drive",
    "joint.gear",
    "joint.gear_pair",
    "joint.limits",
    "joint.motion_link",
    "joint.origin",
    "joint.rack_pinion",
    "joint.rack_pinion_joint",
    "joint.reach",
    "joint.rigid_group",
    "joint.screw",
    "joint.threaded",
    "layout.apply",
    "layout.delete",
    "layout.get",
    "layout.reset",
    "layout.save",
    "layout.workspace.select",
    "library.apply",
    "library.export",
    "library.inspect",
    "material.assign",
    "material.properties.validate",
    "mesh.convert",
    "mesh.reduce",
    "mesh.section_stack",
    "motion.study",
    "motion.trace",
    "note.add",
    "occurrence.align",
    "occurrence.ground",
    "occurrence.move",
    "panel.activate",
    "panel.close",
    "panel.collapse",
    "panel.dismiss",
    "panel.float",
    "panel.focus",
    "panel.list",
    "panel.move",
    "panel.native_close",
    "panel.open",
    "panel.peek",
    "panel.popout",
    "panel.reset_pair",
    "panel.resize",
    "panel.resize_pair",
    "parameters.change",
    "parameters.export",
    "parameters.graph",
    "parameters.import",
    "parameters.move",
    "parts.fastener",
    "parts.insert",
    "parts.library",
    "parts.resize",
    "plastic.assign_rule",
    "plastic.boss",
    "plastic.lip",
    "plastic.manage_rules",
    "plastic.rest",
    "plastic.snap_fit",
    "pointcloud.insert",
    "pulley.insert",
    "scan.align",
    "shaft_spline.insert",
    "sheet.convert",
    "sheet.corner_join",
    "sheet.export_bend_table",
    "sheet.export_dxf",
    "sheet.flange",
    "sheet.flat_pattern",
    "sheet.fold",
    "sheet.hardware",
    "sheet.hem",
    "sheet.jog",
    "sheet.manage_rules",
    "sheet.path_flange",
    "sheet.perforate",
    "sheet.recognize",
    "sheet.refold",
    "sheet.tab",
    "sheet.unfold",
    "sketch.arc.center_point",
    "sketch.arc.tangent",
    "sketch.arc.three_point",
    "sketch.arc3d",
    "sketch.auto_constrain",
    "sketch.auto_constrain_from_datum",
    "sketch.blend_curve",
    "sketch.blend_curve3d",
    "sketch.break",
    "sketch.brush_3d",
    "sketch.cancel",
    "sketch.centerline",
    "sketch.chamfer.distance_angle",
    "sketch.chamfer.equal_distance",
    "sketch.chamfer.two_distance",
    "sketch.circle.center",
    "sketch.circle.three_point",
    "sketch.circle.three_tangent",
    "sketch.circle.two_point",
    "sketch.circle.two_tangent",
    "sketch.conic",
    "sketch.constrainer",
    "sketch.constraint.coincident",
    "sketch.constraint.collinear",
    "sketch.constraint.concentric",
    "sketch.constraint.curvature",
    "sketch.constraint.equal",
    "sketch.constraint.fix",
    "sketch.constraint.horizontal",
    "sketch.constraint.horizontal_vertical",
    "sketch.constraint.midpoint",
    "sketch.constraint.parallel",
    "sketch.constraint.perpendicular",
    "sketch.constraint.pierce",
    "sketch.constraint.polygon",
    "sketch.constraint.symmetry",
    "sketch.constraint.tangent",
    "sketch.constraint.vertical",
    "sketch.construction",
    "sketch.construction_line",
    "sketch.construction_line.angle",
    "sketch.construction_line.bisector",
    "sketch.construction_line.horizontal",
    "sketch.construction_line.parallel",
    "sketch.construction_line.perpendicular",
    "sketch.construction_line.tangent_at",
    "sketch.construction_line.tangent_external",
    "sketch.construction_line.tangent_two",
    "sketch.construction_line.vertical",
    "sketch.copy",
    "sketch.create",
    "sketch.create3d",
    "sketch.crosshairs",
    "sketch.cut",
    "sketch.dimension",
    "sketch.edit",
    "sketch.ellipse",
    "sketch.equation_curve",
    "sketch.extend",
    "sketch.fillet",
    "sketch.finish",
    "sketch.finish_auto_constrain",
    "sketch.fit_curves_to_section",
    "sketch.group.close",
    "sketch.group.make",
    "sketch.group.open",
    "sketch.group.properties",
    "sketch.group.ungroup",
    "sketch.helix",
    "sketch.include_3d",
    "sketch.infinite",
    "sketch.insert_airfoil",
    "sketch.insert_dxf",
    "sketch.insert_svg",
    "sketch.inspect",
    "sketch.intersect",
    "sketch.intersection_curve",
    "sketch.isoparametric_curve",
    "sketch.line",
    "sketch.line.midpoint",
    "sketch.line3d",
    "sketch.merge_lines",
    "sketch.mirror",
    "sketch.move",
    "sketch.offset",
    "sketch.paste",
    "sketch.pattern.circular",
    "sketch.pattern.rectangular",
    "sketch.point",
    "sketch.point.divide",
    "sketch.point3d",
    "sketch.polygon.circumscribed",
    "sketch.polygon.edge",
    "sketch.polygon.inscribed",
    "sketch.project",
    "sketch.project_to_surface",
    "sketch.rectangle.center",
    "sketch.rectangle.edge_center",
    "sketch.rectangle.rounded",
    "sketch.rectangle.three_point",
    "sketch.rectangle.two_point",
    "sketch.scale",
    "sketch.scale_ink",
    "sketch.slot.arc_center",
    "sketch.slot.arc_three_point",
    "sketch.slot.center_point",
    "sketch.slot.center_to_center",
    "sketch.slot.overall",
    "sketch.spline.control_knots",
    "sketch.spline.control_point",
    "sketch.spline.control_point_5",
    "sketch.spline.fit_point",
    "sketch.spline.fit_tolerance",
    "sketch.spline3d",
    "sketch.spline3d.control_point",
    "sketch.spun_profile",
    "sketch.text",
    "sketch.transform",
    "sketch.trim",
    "solid.align",
    "solid.boundary_fill",
    "solid.bounding_solid",
    "solid.box",
    "solid.cell_grid",
    "solid.chamfer",
    "solid.coil",
    "solid.combine",
    "solid.cone",
    "solid.cylinder",
    "solid.dogbone",
    "solid.dome",
    "solid.draft",
    "solid.emboss",
    "solid.extrude",
    "solid.fillet",
    "solid.finger_joint",
    "solid.hole",
    "solid.living_hinge",
    "solid.loft",
    "solid.mirror",
    "solid.move",
    "solid.offset_face",
    "solid.parting_draft",
    "solid.pattern.circular",
    "solid.pattern.path",
    "solid.pattern.rectangular",
    "solid.pipe",
    "solid.press_pull",
    "solid.remove",
    "solid.replace_face",
    "solid.revolve",
    "solid.rib",
    "solid.scale",
    "solid.shell",
    "solid.sphere",
    "solid.split_body",
    "solid.split_face",
    "solid.sweep",
    "solid.tab_slot",
    "solid.thread",
    "solid.torus",
    "solid.transform_face",
    "solid.vertex_chamfer",
    "solid.web",
    "solid.wedge",
    "surface.blend",
    "surface.boundary",
    "surface.chamfer",
    "surface.extend",
    "surface.extrude",
    "surface.fair",
    "surface.fillet",
    "surface.loft",
    "surface.match",
    "surface.midsurface",
    "surface.midsurface_analyze",
    "surface.morph",
    "surface.offset",
    "surface.offset_curve",
    "surface.patch",
    "surface.reverse_normal",
    "surface.revolve",
    "surface.ruled",
    "surface.stitch",
    "surface.sweep",
    "surface.thicken",
    "surface.trim",
    "surface.tspline",
    "surface.unstitch",
    "surface.untrim",
    "timeline.compute_all",
    "timeline.delete",
    "timeline.dependents",
    "timeline.play",
    "view.apply",
    "view.browser",
    "view.delete",
    "view.fit",
    "view.grid",
    "view.ground_shadow",
    "view.home",
    "view.list",
    "view.navigate",
    "view.navigation_bar",
    "view.parts_library",
    "view.quick_measure",
    "view.rename",
    "view.review",
    "view.ribbon_tabs_only",
    "view.save",
    "view.spin",
    "view.timeline",
    "view.tool",
    "view.visual_style",
    "weld.create",
    "weld.part.place",
];

/// The example pictures, by command id (sorted): original SVGs on the icon grid in
/// `assets/icons/ui/design/svg/help`, drawn by [`icon_svg`] in the palette of the current theme. A
/// documented command without an entry shows its text only. Nothing is saved in a design.
const ILLUSTRATIONS: &[(&str, &str)] = &[
    ("solid.combine", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/icons/ui/design/svg/help/help_combine.svg"))),
    ("solid.loft", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/icons/ui/design/svg/help/help_loft.svg"))),
    ("solid.mirror", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/icons/ui/design/svg/help/help_mirror.svg"))),
    ("solid.pattern.circular", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/icons/ui/design/svg/help/help_pattern_circular.svg"))),
    (
        "solid.pattern.rectangular",
        include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/icons/ui/design/svg/help/help_pattern_rectangular.svg")),
    ),
    ("solid.sweep", include_str!(concat!(env!("OUT_DIR"), "/package-inputs/assets/icons/ui/design/svg/help/help_sweep.svg"))),
];

/// The picture is shown 240 x 180 points: the band y 8 to 56 (4:3) of the 64 x 64 grid.
const PICTURE_WIDTH: f32 = 240.0;

/// Textures already rasterised: one per (command, look, pixel width).
#[derive(Clone, Default)]
struct Pictures(Arc<Mutex<HashMap<(&'static str, Look, u32), egui::TextureHandle>>>);

/// The help for `command` in the current language, when it has any.
/// A ribbon button kept as its planned entry for its artwork (`drawing.view.detail.planned`) shows
/// the help of the working command it opens (`drawing.view.detail`).
pub fn help(command: &str) -> Option<String> {
    let command = command.strip_suffix(".planned").filter(|working| DOCUMENTED.contains(working)).unwrap_or(command);
    if !DOCUMENTED.contains(&command) {
        return None;
    }
    let key = format!("help.{command}");
    let text = solidcraft_ui_text::tr_by_id(&key);
    (text != key).then(|| text.to_owned())
}

/// The example picture of `command` for the current theme and workspace accent, rasterised once per size.
fn picture(ctx: &egui::Context, command: &str) -> Option<egui::TextureHandle> {
    let (id, source) = ILLUSTRATIONS.iter().find(|(id, _)| *id == command)?;
    let ppp = ctx.pixels_per_point().max(0.5);
    // A multiple of 8 pixels, so that the band (one eighth to seven eighths of the height) is whole rows.
    let px = ((PICTURE_WIDTH * ppp).round().clamp(16.0, 1024.0) as u32).div_ceil(8) * 8;
    // The `active-*` roles follow the accent of the workspace tab, like the ribbon icons; the look is part of the cache key.
    let accent = solidcraft_theme::TabAccent::current_icon_accent(ctx).and_then(icon_svg::accent_index);
    let look = Look::themed(ctx.global_style().visuals.dark_mode, accent, solidcraft_theme::vision());
    let cache = ctx.data_mut(|d| d.get_temp_mut_or_insert_with(egui::Id::unique("sc_help_pictures"), Pictures::default).clone());
    let mut map = cache.0.lock().ok()?;
    if let std::collections::hash_map::Entry::Vacant(slot) = map.entry((id, look, px)) {
        slot.insert(ctx.load_texture(format!("help:{id}:{px}"), band(source, look, px)?, egui::TextureOptions::LINEAR));
    }
    map.get(&(*id, look, px)).cloned()
}

/// The 4:3 band of the master `source` drawn `px` pixels wide.
fn band(source: &str, look: Look, px: u32) -> Option<egui::ColorImage> {
    let doc = crate::ui_kit::icons::installed().parse(source).inspect_err(|e| log::warn!("help picture: {e}")).ok()?;
    let pm = icon_svg::render(&doc, look, px)?;
    let (width, rows) = (px as usize, px as usize * 3 / 4);
    let data = pm.data().get(px as usize / 8 * width * 4..)?.get(..rows * width * 4)?;
    Some(egui::ColorImage::from_rgba_premultiplied([width, rows], data))
}

/// Show the example picture of `command` when it has one.
pub fn illustration(ui: &mut egui::Ui, command: &str) {
    if let Some(texture) = picture(ui.ctx(), command) {
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        ui.add_space(4.0);
        ui.image(egui::load::SizedTexture::new(texture.id(), texture.resolution_vec2() / ppp));
    }
}

/// Show `tip` (name, shortcut or the reason the tool is disabled) as the tooltip of `response`,
/// with the help of `command` below it when there is one.
pub fn tooltip(response: egui::Response, command: &str, tip: String) -> egui::Response {
    let help = help(command);
    response.backing_on_hover_ui(move |ui| {
        ui.set_max_width(300.0);
        ui.label(tip);
        if let Some(help) = help {
            ui.add_space(2.0);
            ui.label(egui::RichText::new(help).weak());
            illustration(ui, command);
        }
    })
}

/// The tooltip text of a panel drop-down row: the reason when the command is disabled (as before),
/// else its name and shortcut when it has help to show below, else nothing (no tooltip).
pub fn row_tip(command: &str, label: &str, shortcut: Option<&str>, disabled_reason: Option<&str>) -> Option<String> {
    match disabled_reason {
        Some(why) => Some(why.to_owned()),
        None => help(command).map(|_| format!("{label}{}", shortcut.map(|k| format!("  ({k})")).unwrap_or_default())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn catalog(source: &str) -> std::collections::BTreeMap<String, String> {
        serde_json::from_str(source).unwrap()
    }

    /// The `help.<command id>` messages; other `help.*` messages (About dialog texts) are not tool help.
    fn help_keys(source: &str) -> BTreeSet<String> {
        catalog(source)
            .into_keys()
            .filter(|k| k.starts_with("help.") && (k.starts_with("help.solid.") || DOCUMENTED.contains(&&k["help.".len()..])))
            .collect()
    }

    /// Every command the ribbon offers people, gathered the way the toolbar lays out its panels. A
    /// planned command only says "not supported yet"; it gets its help when it is built.
    fn toolbar_commands() -> BTreeSet<&'static str> {
        let specs = solidcraft_engine_app::command_specs();
        let mut ids = BTreeSet::new();
        for section in crate::workspace::SECTIONS {
            if let Some((commands, _)) = crate::workspace::layout(section.tab, section.panel, &specs) {
                ids.extend(commands.iter().filter(|c| c.planned.is_none() && !crate::workspace::AGENT_ONLY.contains(&c.id)).map(|c| c.id));
            }
        }
        ids
    }

    #[test]
    fn every_toolbar_command_has_help() {
        let missing: Vec<_> = toolbar_commands().into_iter().filter(|id| !DOCUMENTED.contains(id)).collect();
        assert!(
            missing.is_empty(),
            "toolbar commands without help: {missing:?}. Add `help.<id>` (two short sentences: what the tool does, \
             then when to use it) to a file in assets/locales/pending/ and the id to DOCUMENTED."
        );
    }

    /// The ribbon's Detail View, kept as its planned entry for its artwork, shows the tool's help.
    #[test]
    fn a_planned_ribbon_entry_shows_its_working_commands_help() {
        crate::i18n::install();
        assert_eq!(help("drawing.view.detail.planned"), help("drawing.view.detail"));
        assert!(help("drawing.view.detail").is_some());
    }

    #[test]
    fn every_documented_id_is_a_real_command() {
        for id in DOCUMENTED {
            assert!(solidcraft_engine_app::find_command(id).is_some(), "{id} is not a command");
        }
        assert!(DOCUMENTED.is_sorted());
    }

    #[test]
    fn every_help_message_is_for_a_documented_command() {
        let english = help_keys(include_str!(concat!(env!("OUT_DIR"), "/locales/en.json")));
        let wanted: BTreeSet<String> = DOCUMENTED.iter().map(|id| format!("help.{id}")).collect();
        assert_eq!(english, wanted);
        for key in &english {
            let id = key.trim_start_matches("help.");
            assert!(solidcraft_engine_app::find_command(id).is_some(), "{key} names no command");
        }
    }

    #[test]
    fn the_help_texts_are_written_in_every_complete_language() {
        let english = catalog(include_str!(concat!(env!("OUT_DIR"), "/locales/en.json")));
        for source in [include_str!(concat!(env!("OUT_DIR"), "/locales/ja.json")), include_str!(concat!(env!("OUT_DIR"), "/locales/zh.json"))] {
            let other = catalog(source);
            for (key, text) in english.iter().filter(|(k, _)| k.starts_with("help.")) {
                let translated = other.get(key).unwrap_or_else(|| panic!("{key} missing"));
                assert!(!translated.trim().is_empty());
                // The messages carry no placeholders; if one is added, both sides must agree.
                assert_eq!(text.matches('{').count(), translated.matches('{').count(), "{key}");
            }
        }
    }

    #[test]
    fn every_picture_is_for_a_documented_command_and_stays_in_its_band() {
        crate::test_support::host_data();
        assert!(ILLUSTRATIONS.is_sorted_by_key(|(id, _)| *id));
        for (id, source) in ILLUSTRATIONS {
            assert!(DOCUMENTED.contains(id), "{id} has a picture but no help");
            let doc = crate::ui_kit::icons::installed().parse(source).unwrap_or_else(|e| panic!("{id}: {e}"));
            for dark in [false, true] {
                let look = Look { dark, accent: None, vision: solidcraft_theme::ColorVision::Off, palette: None };
                let full = icon_svg::render(&doc, look, 128).unwrap_or_else(|| panic!("{id}: no image"));
                let rows = |range: std::ops::Range<usize>| {
                    full.data().get(range.start * 512..range.end * 512).unwrap_or_default().iter().skip(3).step_by(4).any(|a| *a > 0)
                };
                assert!(rows(16..112), "{id}: empty picture");
                assert!(!rows(0..16) && !rows(112..128), "{id}: the artwork leaves the 4:3 band");
                let image = band(source, look, 240).unwrap_or_else(|| panic!("{id}: no band"));
                assert_eq!(image.resolution(), [240, 180]);
            }
        }
    }

    #[test]
    fn a_picture_follows_the_workspace_accent_and_keeps_its_shape() {
        crate::test_support::host_data();
        let alpha = |image: &egui::ColorImage| image.pixels().iter().map(|c| c.a()).collect::<Vec<_>>();
        for (id, source) in ILLUSTRATIONS {
            for dark in [false, true] {
                let look = |accent| Look { dark, accent, vision: solidcraft_theme::ColorVision::Off, palette: None };
                let blue = band(source, look(None), 240).unwrap_or_else(|| panic!("{id}: no band"));
                for name in ["surface", "form", "mesh", "sketch"] {
                    let accent = icon_svg::accent_index(name).unwrap_or_else(|| panic!("accent {name}"));
                    let image = band(source, look(Some(accent)), 240).unwrap_or_else(|| panic!("{id}: no band"));
                    assert_ne!(image.pixels(), blue.pixels(), "{id}: the {name} accent changes the colours");
                    assert_eq!(alpha(&image), alpha(&blue), "{id}: the {name} accent keeps the shape");
                }
            }
        }
    }

    #[test]
    fn the_picture_takes_the_accent_of_the_active_tab() {
        let ctx = crate::fonts::test_context();
        let id = |ctx: &egui::Context| picture(ctx, "solid.loft").map(|t| t.id());
        let blue = id(&ctx);
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_tab_icon_accent"), Some("surface")));
        let orange = id(&ctx);
        assert!(blue.is_some() && orange.is_some() && blue != orange, "a tab accent gets its own texture");
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("sc_tab_icon_accent"), None::<&'static str>));
        assert_eq!(id(&ctx), blue, "the base blue texture is reused");
    }

    #[test]
    fn a_picture_is_drawn_for_an_illustrated_command_only() {
        let ctx = crate::fonts::test_context();
        assert!(picture(&ctx, "solid.sweep").is_some_and(|t| t.resolution() == [240, 180]));
        assert!(picture(&ctx, "solid.extrude").is_none());
    }

    #[test]
    fn a_documented_command_has_help_and_others_do_not() {
        crate::i18n::install();
        for id in DOCUMENTED {
            assert!(help(id).is_some_and(|text| !text.is_empty()), "{id}");
        }
        assert!(help("sketch.drag").is_none());
    }

    #[test]
    fn a_drop_down_row_has_a_tip_only_for_a_reason_or_help() {
        crate::i18n::install();
        assert_eq!(row_tip("solid.shell", "Shell", Some("S"), None).as_deref(), Some("Shell  (S)"));
        assert_eq!(row_tip("solid.hole", "Hole", None, None).as_deref(), Some("Hole"));
        assert_eq!(row_tip("solid.hole", "Hole", None, Some("Select a face")).as_deref(), Some("Select a face"));
        assert_eq!(row_tip("sketch.drag", "Drag Sketch Geometry", None, None), None);
        assert_eq!(row_tip("sketch.drag", "Drag Sketch Geometry", None, Some("No body")).as_deref(), Some("No body"));
    }
}

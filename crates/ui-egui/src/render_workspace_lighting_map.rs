//! The lighting inspector's Export Lighting as HDR: what the map takes in and from where, its 360°
//! preview and the file. `render.environment.export` writes it; nothing here changes the design.
use std::sync::mpsc::{Receiver, TryRecvError, sync_channel};

use serde_json::json;
use solidcraft_engine::doc::render_settings::RenderSetup;
use solidcraft_engine::render::job::CancelToken;
use solidcraft_engine::render::lighting::panorama::Orientation;
use solidcraft_engine::schema::render_lighting_map::{Include, LeftOutReason, LightShown, LightingMapInfo, MapOrientation, NotInMap};
use solidcraft_engine::schema::render_lights::Visibility;
use solidcraft_engine::{Lighting, LightingMap};

use super::setups;
use crate::ui_kit::BackingTooltipExt as _;
use crate::{SolveApp, ui_kit};

/// The section's id, for [`super::inspector::reveal`].
pub(super) const SECTION: &str = "render:lighting:map";
/// The preview picture's width in pixels: the inspector is narrower than twice this.
const PREVIEW_WIDTH: usize = 256;
const WIDTHS: [u32; 4] = [256, 512, 1024, 2048];
/// The furthest an origin may be, as the command has it.
const FURTHEST_MM: f64 = 1e9;

/// What a map is taken from: a preview stays while this does.
#[derive(Clone, PartialEq)]
struct Source {
    revision: u64,
    setup: RenderSetup,
    include: Include,
    visibility: Visibility,
    origin_mm: [f64; 3],
    orientation: MapOrientation,
    width: u32,
}

type Made = Result<(egui::ColorImage, LightingMapInfo), String>;

struct Pending {
    source: Source,
    cancel: CancelToken,
    made: Receiver<Made>,
}

pub(super) struct Panel {
    include: Include,
    /// The point given here; `None` is the middle of the visible product.
    origin_mm: Option<[f64; 3]>,
    orientation: MapOrientation,
    width: u32,
    pending: Option<Pending>,
    shown: Option<(Source, Result<(egui::TextureHandle, LightingMapInfo), String>)>,
}

impl Default for Panel {
    fn default() -> Self {
        Self { include: Include::default(), origin_mm: None, orientation: MapOrientation::default(), width: 1024, pending: None, shown: None }
    }
}

#[cfg(test)]
impl Panel {
    /// Whether a preview is being made.
    pub(super) fn waits(&self) -> bool {
        self.pending.is_some()
    }

    /// What the preview shown holds.
    pub(super) fn info(&self) -> Option<&LightingMapInfo> {
        self.shown.as_ref().and_then(|(_, shown)| shown.as_ref().ok()).map(|(_, info)| info)
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(pending) = &self.pending {
            pending.cancel.cancel();
        }
    }
}

/// The preview as a picture, each of its pixels the mean of the map's there. It stops at 1, as a
/// screen does, and the file goes on.
fn picture(map: &LightingMap, orientation: MapOrientation) -> egui::ColorImage {
    let orientation = match orientation {
        MapOrientation::Solidcraft => Orientation::Solidcraft,
        MapOrientation::Openexr => Orientation::Openexr,
    };
    let pixels = map.panorama.oriented(orientation);
    let width = (map.panorama.width() as usize).max(1);
    let side = (width / PREVIEW_WIDTH).max(1);
    let size = [width / side, map.panorama.height() as usize / side];
    let share = 1.0 / (side * side) as f32;
    let rows: Vec<&[[f32; 3]]> = pixels.chunks(width).collect();
    let mut picture = Vec::with_capacity(size[0] * size[1]);
    for block in rows.chunks(side).take(size[1]) {
        for column in 0..size[0] {
            let mut sum = egui::Rgba::BLACK;
            for [r, g, b] in block.iter().flat_map(|row| row.iter().skip(column * side).take(side)) {
                sum = sum + egui::Rgba::from_rgb(r * share, g * share, b * share);
            }
            picture.push(egui::Rgba::from_rgb(sum.r(), sum.g(), sum.b()).into());
        }
    }
    egui::ColorImage::new(size, picture)
}

/// The map as it would be exported, so that what is said of it is true of the file.
fn make(lighting: &Lighting, orientation: MapOrientation, width: u32, cancel: &CancelToken) -> Made {
    let map = lighting.map(width, &|| cancel.is_cancelled()).map_err(|e| e.to_string())?;
    Ok((picture(&map, orientation), map.info))
}

/// Takes a finished preview and starts the one now wanted. One worker at a time: a source that goes
/// on changing stops it, and the next starts when it has ended.
fn refresh(app: &mut SolveApp, ctx: &egui::Context, source: &Source) {
    if let Some(pending) = &app.render_workspace.lighting_map.pending {
        if pending.source != *source {
            pending.cancel.cancel();
        }
        let made = match pending.made.try_recv() {
            Ok(made) => made,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
                return;
            }
            Err(TryRecvError::Disconnected) => Err(crate::tr!(app, "render.map_no_preview").to_string()),
        };
        if let Some(pending) = app.render_workspace.lighting_map.pending.take()
            && pending.source == *source
        {
            let shown = made.map(|(image, info)| (ctx.load_texture("sc_lighting_map", image, egui::TextureOptions::LINEAR), info));
            app.render_workspace.lighting_map.shown = Some((pending.source, shown));
        }
    }
    if app.render_workspace.lighting_map.shown.as_ref().is_some_and(|(shown, _)| shown == source) {
        return;
    }
    if cfg!(target_arch = "wasm32") && ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    let lighting = match Lighting::of(&app.session, &source.setup, source.include, None, &source.visibility, Some(source.origin_mm)) {
        Ok(lighting) => lighting,
        Err(error) => {
            app.render_workspace.lighting_map.shown = Some((source.clone(), Err(error.to_string())));
            return;
        }
    };
    let (send, made) = sync_channel(1);
    let cancel = CancelToken::default();
    let (orientation, width, stop) = (source.orientation, source.width, cancel.clone());
    let work = move || {
        // The panel may be gone by then: nobody waits for the preview.
        let _ = send.send(make(&lighting, orientation, width, &stop));
    };
    #[cfg(not(target_arch = "wasm32"))]
    let started = std::thread::Builder::new().name("solidcraft-lighting-map".into()).spawn(work).is_ok();
    // A browser page has no threads: the map is made here, and not before a drag has ended.
    #[cfg(target_arch = "wasm32")]
    let started = {
        work();
        true
    };
    if started {
        app.render_workspace.lighting_map.pending = Some(Pending { source: source.clone(), cancel, made });
        ctx.request_repaint();
    } else {
        let error = crate::tr!(app, "render.map_no_preview").to_string();
        app.render_workspace.lighting_map.shown = Some((source.clone(), Err(error)));
    }
}

/// Where the lights that are not in the map as they are seen went, one line each.
fn told(app: &SolveApp, info: &LightingMapInfo) -> Vec<String> {
    let mut lines = Vec::new();
    for light in &info.lights {
        match (light.shown, light.reason, light.disc_radius_deg) {
            (LightShown::Disc, _, Some(radius)) => {
                lines.push(crate::tr!(app, "render.map_light_disc", light = &light.name, angle = &format!("{:.1}°", 2.0 * radius)).to_string());
            }
            // Chosen above, so no news.
            (LightShown::LeftOut, Some(LeftOutReason::EnvironmentOnly), _) => {}
            (LightShown::LeftOut, Some(reason), _) => {
                let reason = app.tr_by_id(match reason {
                    LeftOutReason::EnvironmentOnly | LeftOutReason::NotChosen => "render.map_reason_not_chosen",
                    LeftOutReason::Muted => "render.map_reason_muted",
                    LeftOutReason::Dark => "render.map_reason_dark",
                    LeftOutReason::AtOrigin => "render.map_reason_at_origin",
                    LeftOutReason::TooClose => "render.map_reason_too_close",
                    LeftOutReason::OutsideCone => "render.map_reason_outside_cone",
                    LeftOutReason::FacesAway => "render.map_reason_faces_away",
                    LeftOutReason::Hidden => "render.map_reason_hidden",
                    LeftOutReason::TooBright => "render.map_reason_too_bright",
                });
                lines.push(crate::tr!(app, "render.map_light_left_out", light = &light.name, reason = reason).to_string());
            }
            _ => {}
        }
    }
    for what in &info.not_in_map {
        lines.push(
            app.tr_by_id(match what {
                NotInMap::Atmosphere => "render.map_without_atmosphere",
                NotInMap::Stage => "render.map_without_stage",
            })
            .to_string(),
        );
    }
    lines
}

pub(super) fn section(app: &mut SolveApp, ui: &mut egui::Ui) {
    super::inspector::reveal_section(app, ui, SECTION);
    let title = crate::tr!(app, "render.map_section").to_string();
    ui_kit::section(ui, SECTION, &title, false, |ui| body(app, ui));
}

fn body(app: &mut SolveApp, ui: &mut egui::Ui) {
    let labels = [crate::tr!(app, "render.map_with_lights").to_string(), crate::tr!(app, "render.map_environment_only").to_string()];
    let mut chosen = usize::from(app.render_workspace.lighting_map.include == Include::Environment);
    ui_kit::row(ui, crate::tr!(app, "render.map_include"), |ui| {
        let labels = labels.iter().map(String::as_str).collect::<Vec<_>>();
        let config =
            ui_kit::Segments { compact: true, targets: &["render:lighting:map:all", "render:lighting:map:environment"], ..Default::default() };
        if ui_kit::segmented(ui, &mut chosen, &labels, config) {
            app.render_workspace.lighting_map.include = if chosen == 0 { Include::EnvironmentAndLights } else { Include::Environment };
        }
    });
    let centre = super::light::product_centre(app);
    origin(app, ui, centre);
    let orientations = [(MapOrientation::Solidcraft, "render.map_for_solidcraft"), (MapOrientation::Openexr, "render.map_for_others")];
    let now = app.render_workspace.lighting_map.orientation;
    let current = orientations.iter().find(|(o, _)| *o == now).map_or("", |(_, key)| app.tr_by_id(key)).to_string();
    let help = crate::tr!(app, "render.map_orientation_help").to_string();
    let shown = ui.scope(|ui| {
        ui_kit::row(ui, crate::tr!(app, "render.map_orientation"), |ui| {
            ui_kit::dropdown_menu(ui, "render:lighting:map:orientation", &current, |ui| {
                for (orientation, key) in orientations {
                    if ui_kit::list_picker(ui, key, app.tr_by_id(key), orientation == now).clicked() {
                        app.render_workspace.lighting_map.orientation = orientation;
                        ui.close();
                    }
                }
            });
        });
    });
    shown.response.backing_on_hover_text(help);
    let size = |width: u32| format!("{width} × {}", width / 2);
    let now = app.render_workspace.lighting_map.width;
    ui_kit::row(ui, crate::tr!(app, "render.map_size"), |ui| {
        ui_kit::dropdown_menu(ui, "render:lighting:map:size", &size(now), |ui| {
            for width in WIDTHS {
                if ui_kit::list_picker(ui, &format!("render:lighting:map:{width}"), &size(width), width == now).clicked() {
                    app.render_workspace.lighting_map.width = width;
                    ui.close();
                }
            }
        });
    });
    let setup = match setups::snapshot(app) {
        Ok(setup) => setup,
        Err(reason) => {
            ui_kit::text(ui, &reason, ui_kit::Text::Note("render:lighting:map:refused"));
            return;
        }
    };
    let panel = &app.render_workspace.lighting_map;
    let source = Source {
        revision: app.session.revision,
        setup,
        include: panel.include,
        visibility: app.render_workspace.view.lights.visibility.clone(),
        origin_mm: panel.origin_mm.unwrap_or(centre),
        orientation: panel.orientation,
        width: panel.width,
    };
    refresh(app, ui.ctx(), &source);
    let ready = preview(app, ui);
    let clicked = ui_kit::button(ui, crate::tr!(app, "render.map_export"), ui_kit::Button::Enabled(ready));
    crate::scenario::publish_target("render:lighting:map:export", clicked.rect);
    if clicked.clicked() {
        export(app, source);
    }
    note(app, ui, "render.map_one_point");
}

fn note(app: &SolveApp, ui: &mut egui::Ui, key: &'static str) {
    ui_kit::text(ui, app.tr_by_id(key), ui_kit::Text::Note(key));
}

/// The point the light is taken at: the product's middle, what is selected or typed.
fn origin(app: &mut SolveApp, ui: &mut egui::Ui, centre: [f64; 3]) {
    let selected = (!app.session.selection.is_empty())
        .then(|| crate::viewport::selection_bounds(app))
        .flatten()
        .map(|bounds| <[f64; 3]>::from(bounds.center()))
        .filter(|point| point.iter().all(|v| v.abs() <= FURTHEST_MM));
    let given = app.render_workspace.lighting_map.origin_mm;
    let current = app.tr_by_id(if given.is_none() { "render.light_product_centre" } else { "render.lighting_point" }).to_string();
    ui_kit::row(ui, crate::tr!(app, "render.map_origin"), |ui| {
        let menu = ui_kit::dropdown_menu(ui, "render:lighting:map:origin", &current, |ui| {
            let pick = |ui: &mut egui::Ui, key: &'static str, enabled: bool, point: Option<[f64; 3]>, app: &mut SolveApp| {
                let row = ui.add_enabled_ui(enabled, |ui| ui_kit::list_picker(ui, key, app.tr_by_id(key), enabled && point == given)).inner;
                crate::scenario::publish_target(&format!("render:lighting:map:origin:{key}"), row.rect);
                if row.clicked() {
                    app.render_workspace.lighting_map.origin_mm = point;
                    ui.close();
                }
            };
            pick(ui, "render.light_product_centre", true, None, app);
            pick(ui, "render.map_selection_middle", selected.is_some(), selected, app);
            pick(ui, "render.light_world_origin", true, Some([0.0; 3]), app);
        });
        crate::scenario::publish_target("render:lighting:map:origin", menu.rect);
    });
    let (units, decimals) = (app.session.doc.units.clone(), app.preferences.length_decimals);
    let mut point = given.unwrap_or(centre);
    for (index, (value, axis)) in point.iter_mut().zip(["X", "Y", "Z"]).enumerate() {
        let label = format!("{} {axis}", crate::tr!(app, "render.map_origin"));
        ui_kit::row(ui, &label, |ui| {
            let response = ui_kit::bounded_length_field(ui, value, &units, decimals, -FURTHEST_MM..=FURTHEST_MM, 1.0);
            crate::scenario::publish_target(&format!("render:lighting:map:origin:{index}"), response.rect);
            if response.changed() && value.is_finite() {
                let mut moved = given.unwrap_or(centre);
                if let Some(slot) = moved.get_mut(index) {
                    *slot = *value;
                }
                app.render_workspace.lighting_map.origin_mm = Some(moved);
            }
        });
    }
}

/// The 360° preview and what it leaves out. The last one stays until the next is there. Returns
/// whether there is a map to export.
fn preview(app: &SolveApp, ui: &mut egui::Ui) -> bool {
    match &app.render_workspace.lighting_map.shown {
        None => {
            note(app, ui, "render.map_preparing");
            false
        }
        Some((_, Err(reason))) => {
            ui_kit::text(ui, reason, ui_kit::Text::Note("render:lighting:map:refused"));
            false
        }
        Some((_, Ok((texture, info)))) => {
            let width = ui.available_width();
            let picture = ui.add(egui::Image::new(texture).fit_to_exact_size(egui::vec2(width, width * 0.5)));
            crate::scenario::publish_target("render:lighting:map:preview", picture.rect);
            picture.backing_on_hover_text(crate::tr!(app, "render.map_preview_help"));
            let peak = info.peak_radiance.into_iter().fold(0.0_f32, f32::max);
            ui_kit::text(ui, &crate::tr!(app, "render.map_peak", value = &format!("{peak:.4}")), ui_kit::Text::Note("render.map_peak"));
            for (index, line) in told(app, info).iter().enumerate() {
                ui_kit::text(ui, line, ui_kit::Text::Note(&format!("render:lighting:map:told:{index}")));
            }
            true
        }
    }
}

/// Asks where the map goes and writes it on the file worker, where it can be cancelled. The
/// lighting stays as it was when the button was pressed; the name's ending is the format.
fn export(app: &mut SolveApp, source: Source) {
    let origin = app.session.doc.clone();
    app.pick_save("lighting.hdr", &["hdr", "exr"], move |app, path| {
        let Some(path) = path else { return };
        if !std::sync::Arc::ptr_eq(&origin, &app.session.doc) {
            app.set_status(crate::tr!("render.error_export_document"), true);
            return;
        }
        // The save dialog has asked before it gives the name of a file that is there.
        let params = json!({
            "path": path, "overwrite": true, "settings": source.setup, "width": source.width, "origin_mm": source.origin_mm,
            "include": source.include, "visibility": source.visibility, "orientation": source.orientation,
        });
        crate::file_load::export_command(app, &path, "render.environment.export", params, true, crate::file_load::ExportReport::File);
    });
}

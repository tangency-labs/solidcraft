//! Thin file/provenance controls. Native codecs run once on a scratch-session worker;
//! only a complete, still-current command transaction reaches the displayed design.
use super::*;
use cad_geom::det::DetMath;
use solidcraft_engine::render::texture_input::MapRole;

// Keep the command field, the saved role and its label together. The original
// picker handle still selects the base color.
const MAPS: [(MapRole, &str, &str, &str); 5] = [
    (MapRole::BaseColor, "base_color_srgb", "render.material_color_map", "render:surface-import:choose"),
    (MapRole::NormalOpenGl, "normal_opengl", "render.material_normal_map", "render:surface-import:normal"),
    (MapRole::Roughness, "roughness_linear", "render.material_roughness_map", "render:surface-import:roughness"),
    (MapRole::Metallic, "metallic_linear", "render.material_metallic_map", "render:surface-import:metallic"),
    (MapRole::AmbientOcclusion, "occlusion_linear", "ui.ambient_occlusion", "render:surface-import:occlusion"),
];

const ORM: [(&str, usize); 3] = [("occlusion_linear", 0), ("roughness_linear", 1), ("metallic_linear", 2)];
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Options {
    channels: BTreeMap<&'static str, (usize, bool)>,
    directx: bool,
    flip_v: bool,
}
type Paths = BTreeMap<&'static str, String>;

#[derive(Clone, Debug)]
pub(super) struct View {
    pub(super) paths: Paths,
    pub(super) options: Options,
    pub(super) checked: Value,
    pub(super) unresolved: Vec<String>,
    #[cfg(not(target_arch = "wasm32"))]
    drop_area: Option<(u64, egui::Rect)>,
    pub(super) author: String,
    pub(super) source: String,
    pub(super) license: String,
    pub(super) repeat_mm: [f64; 2],
    pub(super) reveal: bool,
    pub(super) pending: Option<Pending>,
}
impl Default for View {
    fn default() -> Self {
        Self {
            paths: Paths::new(),
            options: Options::default(),
            unresolved: Vec::new(),
            checked: Value::Null,
            #[cfg(not(target_arch = "wasm32"))]
            drop_area: None,
            author: String::new(),
            source: String::new(),
            license: String::new(),
            repeat_mm: [100.0; 2],
            reveal: false,
            pending: None,
        }
    }
}

type Imported = Result<solidcraft_engine::ComputedCommands, String>;
#[derive(Clone)]
pub(super) struct Pending {
    pub(super) result: Arc<std::sync::Mutex<std::sync::mpsc::Receiver<Imported>>>,
    pub(super) document: Weak<Document>,
    pub(super) revision: u64,
    pub(super) shot: String,
    pub(super) method: ImageMethod,
    pub(super) snapshot: Value,
    pub(super) check: bool,
    pub(super) paths: Paths,
    pub(super) options: Options,
}
impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingSurfaceImport").field("revision", &self.revision).field("shot", &self.shot).finish_non_exhaustive()
    }
}

#[cfg(not(target_arch = "wasm32"))]
static WORKER_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(not(target_arch = "wasm32"))]
struct WorkerPermit;
#[cfg(not(target_arch = "wasm32"))]
impl Drop for WorkerPermit {
    fn drop(&mut self) {
        WORKER_ACTIVE.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Suggest only unambiguous file names. Numbered tiles need an explicit choice.
#[cfg(any(test, not(target_arch = "wasm32")))]
fn suggested_role(path: &str) -> Option<(&'static str, bool)> {
    let name = std::path::Path::new(path).file_stem()?.to_str()?.to_ascii_lowercase();
    let mut role = None;
    let mut directx = false;
    for word in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        if word.parse::<u16>().is_ok_and(|n| (1001..=1999).contains(&n)) {
            return None;
        }
        directx |= matches!(word, "normaldx" | "directx" | "dx");
        let field = match word {
            "albedo" | "diffuse" | "basecolor" | "color" => "base_color_srgb",
            "normal" | "normalgl" | "normaldx" | "nrm" => "normal_opengl",
            "rough" | "roughness" => "roughness_linear",
            "metal" | "metallic" | "metalness" => "metallic_linear",
            "ao" | "occlusion" => "occlusion_linear",
            "orm" => "orm",
            _ => continue,
        };
        if role.replace(field).is_some() {
            return None;
        }
    }
    Some((role?, directx))
}

impl View {
    fn assign(&mut self, field: &'static str, path: String) {
        if let Some(info) = self.checked.as_object_mut() {
            info.retain(|name, _| name != field && !(field == "orm" && ORM.iter().any(|(key, _)| name == *key)));
        }
        if field == "orm" {
            for (name, channel) in ORM {
                self.paths.insert(name, path.clone());
                self.options.channels.insert(name, (channel, false));
            }
        } else {
            self.options.channels.remove(field);
            if field == "normal_opengl" {
                self.options.directx = false;
            }
            self.paths.insert(field, path);
        }
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    pub(super) fn suggest(&mut self, paths: Vec<String>) {
        for path in paths {
            if let Some((field, directx)) = suggested_role(&path)
                && !self.paths.contains_key(field)
                && (field != "orm" || ORM.iter().all(|(key, _)| !self.paths.contains_key(key)))
            {
                self.assign(field, path);
                if field == "normal_opengl" {
                    self.options.directx = directx;
                }
            } else {
                self.unresolved.push(path);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn take_drops(app: &mut SolveApp, ctx: &egui::Context) {
    let input = &mut app.render_workspace.view.library.imported;
    let Some((frame, rect)) = input.drop_area else { return };
    if input.pending.is_some()
        || ctx.cumulative_frame_nr().saturating_sub(frame) > 1
        || !ctx.input(|i| !i.raw.dropped_files.is_empty() && i.pointer.latest_pos().is_some_and(|p| rect.contains(p)))
    {
        return;
    }
    let files = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
    if files.len() + input.unresolved.len() > 5 || files.iter().any(|f| f.path().to_str().is_none_or(|p| p.len() > 4096)) {
        app.set_status(tr!(app, "render.surface_import.limit").to_string(), true);
        return;
    }
    input.suggest(files.iter().map(|f| f.path().to_string_lossy().into_owned()).collect());
}

pub(super) fn pick(app: &mut SolveApp, field: &'static str) {
    let previous = app.render_workspace.view.library.imported.paths.clone();
    let document = Arc::downgrade(&app.session.doc);
    let revision = app.session.revision;
    let shot = app.render_workspace.view.name.clone();
    let method = app.render_workspace.view.method;
    let extensions: &[&str] = &["png", "jpg", "jpeg"];
    app.pick_open_for(extensions, move |app, path| {
        if app.session.revision != revision
            || !Weak::ptr_eq(&document, &Arc::downgrade(&app.session.doc))
            || app.render_workspace.view.name != shot
            || app.render_workspace.view.method != method
            || app.render_workspace.view.library.imported.pending.is_some()
            || app.render_workspace.view.library.imported.paths != previous
        {
            return;
        }
        if let Some(path) = path.filter(|path| !path.trim().is_empty()) {
            app.render_workspace.view.library.imported.assign(field, path);
        }
    });
}

pub(super) fn request(app: &mut SolveApp, view: &super::View) -> Result<Value, String> {
    if app.render_workspace.view.method == ImageMethod::Raster {
        return Err(tr!(app, "render.surface_import.raytrace_required").into());
    }
    if !current_target(app, view) {
        return Err(tr!(app, "render.material_revalidate_needed").into());
    }
    let input = &view.imported;
    if !input.unresolved.is_empty()
        || input.paths.is_empty()
        || [&input.author, &input.source, &input.license].into_iter().any(|text| text.trim().is_empty())
    {
        return Err(tr!(app, "render.surface_import.complete").into());
    }
    let target = view.target.as_ref().ok_or_else(|| tr!(app, "render.material_choose_body").to_string())?;
    let scene = app.run("render.scene", json!({}))?;
    let body = scene["bodies"]
        .get(target.ordinal)
        .filter(|body| body["name"].as_str() == Some(target.name.as_str()))
        .ok_or_else(|| tr!(app, "render.material_revalidate_needed").to_string())?;
    let min: Vec3 = serde_json::from_value(body["bounds"]["min"].clone()).map_err(|e| e.to_string())?;
    let max: Vec3 = serde_json::from_value(body["bounds"]["max"].clone()).map_err(|e| e.to_string())?;
    let center = (min + max) * 0.5;
    let [width, height] = input.repeat_mm;
    let (sin, cos) = view.mapping_angle_deg.to_radians().det_sin_cos();
    let (u, v) = match view.mapping_plane {
        1 => ([0.0, cos * width, sin * width], [0.0, -sin * height, cos * height]),
        2 => ([sin * width, 0.0, cos * width], [cos * height, 0.0, -sin * height]),
        _ => ([cos * width, sin * width, 0.0], [-sin * height, cos * height, 0.0]),
    };
    let frame = solidcraft_engine::render::job::textures::PlanarFrame { origin: [center.x, center.y, center.z], u, v };
    frame.validate().map_err(|e| e.to_string())?;
    let mut maps = json!({});
    for (&field, path) in &input.paths {
        maps[field] = json!({"path":path});
        if let Some(digest) = input.checked[field]["sha256"].as_str() {
            maps[field]["expected_sha256"] = json!(digest);
        }
        if let Some(&(index, invert)) = input.options.channels.get(field) {
            let channel = "rgba".chars().nth(index).ok_or_else(|| tr!(app, "render.material_map_invalid").to_string())?;
            maps[field]["channel"] = json!(channel);
            maps[field]["invert"] = json!(invert);
        }
        if field == "normal_opengl" && input.options.directx {
            maps[field]["directx"] = json!(true);
        }
        if path.to_ascii_lowercase().ends_with(".jpg") || path.to_ascii_lowercase().ends_with(".jpeg") {
            maps[field]["portable_png"] = json!(true);
        }
    }
    Ok(json!({"name":app.render_workspace.view.name,"set":patch(app)?,"body_index":target.ordinal,"body_name":target.name,
        "frame":frame,"maps":maps,
        "provenance":{"author":input.author,"source":input.source,"license":input.license},
        "normal_strength":1.0,"flip_v":input.options.flip_v,"replace":true}))
}

fn finish(app: &mut SolveApp, imported: Imported) -> Result<(), String> {
    if app.file_load.busy() || app.file_picker_busy() {
        return Err("a file operation is in progress".into());
    }
    let replies = app.session.accept_commands(imported?).map_err(|e| e.to_string())?;
    for (id, reply) in replies {
        super::super::apply_command(app, &id, &reply)?;
        app.command_completed(&id, Ok(reply))?;
    }
    setups::load(app);
    Ok(())
}

fn inspect(input: &mut View, result: Imported) -> Result<(), String> {
    let computed = result?;
    let (_, reply) = computed.replies().next().ok_or("missing image inspection")?;
    input.checked = reply["inputs"].clone();
    Ok(())
}

fn begin(app: &mut SolveApp, view: &mut super::View, ctx: &egui::Context, check: bool) -> Result<(), String> {
    let params = request(app, view)?;
    let session = app.session.scratch();
    let commands = vec![("render.surface.import".into(), params)];
    #[cfg(not(target_arch = "wasm32"))]
    {
        if WORKER_ACTIVE.compare_exchange(false, true, std::sync::atomic::Ordering::AcqRel, std::sync::atomic::Ordering::Acquire).is_err() {
            return Err(tr!(app, "render.surface_import.busy").into());
        }
        let permit = WorkerPermit;
        let (sender, receiver) = std::sync::mpsc::channel();
        let pending = Pending {
            result: Arc::new(std::sync::Mutex::new(receiver)),
            document: Arc::downgrade(&app.session.doc),
            revision: app.session.revision,
            shot: app.render_workspace.view.name.clone(),
            method: app.render_workspace.view.method,
            snapshot: patch(app)?,
            check,
            paths: view.imported.paths.clone(),
            options: view.imported.options.clone(),
        };
        let repaint = ctx.clone();
        solidcraft_engine::kernel::kernel_thread("surface import")
            .spawn(move || {
                let _permit = permit;
                let result = session.compute_commands(&commands, None).map_err(|e| e.to_string());
                let _ = sender.send(result);
                repaint.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        view.imported.pending = Some(pending);
        ctx.request_repaint();
        Ok(())
    }
    #[cfg(target_arch = "wasm32")]
    {
        // The browser host has no Rust worker threads. Codec validation is bounded
        // by the same 1024-square resource admission; the async picker uses its VFS.
        let _ = ctx;
        let result = session.compute_commands(&commands, None).map_err(|e| e.to_string());
        if check { inspect(&mut view.imported, result) } else { finish(app, result) }
    }
}

pub(super) fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(pending) = app.render_workspace.view.library.imported.pending.as_ref() else { return };
    let current = pending.revision == app.session.revision
        && Weak::ptr_eq(&pending.document, &Arc::downgrade(&app.session.doc))
        && pending.shot == app.render_workspace.view.name
        && pending.method == app.render_workspace.view.method
        && pending.paths == app.render_workspace.view.library.imported.paths
        && pending.options == app.render_workspace.view.library.imported.options
        && patch(app).ok().as_ref() == Some(&pending.snapshot);
    if !current {
        app.render_workspace.view.library.imported.pending = None;
        return;
    }
    let result = match pending.result.lock() {
        Ok(receiver) => match receiver.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(tr!(app, "render.surface_import.failed").into())),
        },
        Err(_) => Some(Err(tr!(app, "render.surface_import.failed").into())),
    };
    let Some(result) = result else {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        return;
    };
    let check = pending.check;
    app.render_workspace.view.library.imported.pending = None;
    let outcome = if check { inspect(&mut app.render_workspace.view.library.imported, result) } else { finish(app, result) };
    if let Err(error) = outcome {
        app.set_status(error, true);
    }
}

pub(super) fn saved_maps(app: &SolveApp, ui: &mut egui::Ui, source: &solidcraft_engine::doc::render_surface::EmbeddedSurfaceSource) {
    use ui_kit::BackingTooltipExt as _;
    if source.occlusion.is_some() {
        ui_kit::text(ui, tr!(app, "render.surface_import.support"), ui_kit::Text::Note("surface_saved_support"));
    }
    // The design owns the image bytes, not the original path. Show the same
    // resource identity that render.texture.list reports, including shared uses.
    for (role, id) in source.role_resources() {
        if let Some(&(_, _, key, _)) = MAPS.iter().find(|entry| entry.0 == role) {
            let recipe = source.recipes.iter().find(|r| r.role == role);
            let digest = recipe.map_or(id, |r| r.original).to_string();
            let prefix = digest.get(..12).unwrap_or(&digest);
            let mut label = prefix.to_string();
            if let Some(r) = recipe {
                if let Some(c) = r.channel {
                    label = format!("{}{} · {prefix}", if r.invert { "1 − " } else { "" }, c.to_ascii_uppercase());
                } else if r.directx {
                    label = format!("−Y → +Y · {prefix}");
                }
            }
            ui_kit::value_row(ui, app.tr_by_id(key), &label).backing_on_hover_text(digest);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn unresolved(app: &SolveApp, ui: &mut egui::Ui, input: &mut View) {
    let mut choice = None;
    for (i, path) in input.unresolved.iter().enumerate() {
        let name = std::path::Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path);
        ui_kit::row(ui, name, |ui| {
            ui_kit::dropdown_menu(ui, &format!("map_choice_{i}"), tr!(app, "render.surface_import.assign"), |ui| {
                for (field, label) in MAPS.map(|(_, f, k, _)| (f, app.tr_by_id(k))).into_iter().chain([("orm", "ORM"), ("", tr!(app, "ui.clear"))]) {
                    if ui_kit::list_picker(ui, &format!("choice_{i}_{field}"), label, false).clicked() {
                        choice = Some((i, field));
                        ui.close();
                    }
                }
            });
        });
    }
    if let Some((i, field)) = choice {
        let path = input.unresolved.remove(i);
        if !field.is_empty() {
            input.assign(field, path);
        }
    }
}

fn image_rows(app: &SolveApp, ui: &mut egui::Ui, input: &mut View) -> Option<&'static str> {
    use ui_kit::BackingTooltipExt as _;
    let mut choose_field = None;
    #[cfg(not(target_arch = "wasm32"))]
    {
        let response = ui_kit::text(ui, tr!(app, "render.surface_import.drop"), ui_kit::Text::Note("surface_drop"));
        input.drop_area = Some((ui.ctx().cumulative_frame_nr(), response.rect.intersect(ui.clip_rect())));
        unresolved(app, ui, input);
    }
    if ui_kit::button(ui, tr!(app, "render.surface_import.orm"), ui_kit::Button::Normal).clicked() {
        choose_field = Some("orm");
    }
    for (_, field, key, handle) in MAPS {
        ui_kit::row(ui, app.tr_by_id(key), |ui| {
            if input.paths.contains_key(field) {
                let clear = ui_kit::compact_button(ui, "×", tr!(app, "ui.clear"), true, false);
                crate::scenario::publish_target(&format!("{handle}:clear"), clear.rect);
                #[cfg(not(target_arch = "wasm32"))]
                let reassign = ui_kit::compact_button(ui, "↔", tr!(app, "render.surface_import.assign"), input.unresolved.len() < 5, false).clicked();
                #[cfg(target_arch = "wasm32")]
                let reassign = false;
                if clear.clicked() || reassign {
                    if let Some(path) = input.paths.remove(field)
                        && reassign
                    {
                        input.unresolved.push(path);
                    }
                    if let Some(info) = input.checked.as_object_mut() {
                        info.remove(field);
                    }
                    input.options.channels.remove(field);
                    if field == "normal_opengl" {
                        input.options.directx = false;
                    }
                }
            }
            let path = input.paths.get(field);
            let name = path
                .and_then(|path| std::path::Path::new(path).file_name())
                .and_then(|name| name.to_str())
                .unwrap_or_else(|| tr!(app, "render.appearance_editor.choose_image"));
            let width = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
            let short = ui_kit::ellipsize_middle(ui, name, egui::TextStyle::Button.resolve(ui.style()), width);
            let rect = ui.available_rect_before_wrap();
            let choose = ui_kit::button_at(ui, handle, rect, short, ui_kit::Button::Normal);
            crate::scenario::publish_target(handle, choose.rect);
            if choose.backing_on_hover_text(path.map_or(name, String::as_str)).clicked() {
                choose_field = Some(field);
            }
        });
        if input.paths.contains_key(field) {
            let info = &input.checked[field];
            if let Some(channels) = info["channels"].as_str() {
                ui_kit::value_row(ui, &channels.to_ascii_uppercase(), &format!("{} × {} px", info["width"], info["height"]));
            }
            if field == "normal_opengl" {
                ui_kit::checkbox(ui, tr!(app, "render.surface_import.directx"), &mut input.options.directx);
            } else if ORM.iter().any(|(name, _)| *name == field) {
                ui.push_id(field, |ui| {
                    let (channel, invert) = input.options.channels.entry(field).or_default();
                    ui_kit::segmented(ui, channel, &["R", "G", "B", "A"], ui_kit::Segments { compact: true, ..Default::default() });
                    ui_kit::checkbox(ui, tr!(app, "render.surface_import.invert"), invert);
                });
            }
        }
    }
    ui_kit::text(ui, tr!(app, "render.surface_import.support"), ui_kit::Text::Note("surface_support"));
    choose_field
}

pub(super) fn controls(app: &mut SolveApp, ui: &mut egui::Ui, view: &mut super::View) -> Option<&'static str> {
    let mut choose = None;
    let title = tr!(app, "render.surface_import.title").to_string();
    if std::mem::take(&mut view.imported.reveal) {
        let section = ui.make_persistent_id("surface_import");
        ui.ctx().data_mut(|data| data.insert_persisted(section, true));
        ui.scroll_to_cursor(Some(egui::Align::Min));
    }
    ui_kit::section(ui, "surface_import", &title, false, |ui| {
        if view.imported.pending.is_some() {
            ui_kit::text(ui, tr!(app, "render.surface_import.busy"), ui_kit::Text::Note("surface_import:busy"));
            if ui_kit::button(ui, tr!(app, "ui.cancel"), ui_kit::Button::Normal).clicked() {
                view.imported.pending = None;
            }
            return;
        }
        if !current_target(app, view) {
            let previous = view.target.clone();
            if let Err(error) = refresh_targets(app, view) {
                app.set_status(error, true);
            } else {
                view.target = previous.filter(|target| view.targets.contains(target));
            }
        }
        let picked = app.session.selection.iter().find_map(|sel| match sel {
            solidcraft_engine::Sel::Body { name } | solidcraft_engine::Sel::Face { body: name, .. } => Some(name),
            _ => None,
        });
        if view.target.is_none() {
            view.target = view.targets.iter().find(|target| picked.is_some_and(|name| target.name == *name)).cloned();
        }
        ui_kit::row(ui, tr!(app, "render.stage_panels.target"), |ui| {
            let name = view.target.as_ref().map_or(tr!(app, "render.material_choose_body"), |target| target.name.as_str()).to_string();
            ui_kit::dropdown_menu(ui, "surface_import_target", &name, |ui| {
                for target in &view.targets {
                    if ui_kit::list_picker(ui, &target.name, &target.name, view.target.as_ref() == Some(target)).clicked() {
                        view.target = Some(target.clone());
                        ui.close();
                    }
                }
            });
        });
        choose = image_rows(app, ui, &mut view.imported);
        for (key, value, maximum) in [
            ("render.surface_import.author", &mut view.imported.author, 512),
            ("render.surface_import.source", &mut view.imported.source, 2048),
            ("render.surface_import.license", &mut view.imported.license, 4096),
        ] {
            ui_kit::row(ui, app.tr_by_id(key), |ui| {
                let editor = ui_kit::bounded_cell_editor(ui, ui.scope_id().with(key), value, "", false, maximum);
                crate::panel_runtime::register_content_focus(ui.ctx(), &editor);
            });
        }
        ui_kit::row(ui, tr!(app, "render.stage_panels.plane"), |ui| {
            ui_kit::segmented(ui, &mut view.mapping_plane, &["xy", "yz", "zx"], ui_kit::Segments { compact: true, ..Default::default() });
        });
        for (key, value) in ["render.surface_import.repeat_u", "render.surface_import.repeat_v"].into_iter().zip(&mut view.imported.repeat_mm) {
            ui_kit::row(ui, app.tr_by_id(key), |ui| {
                ui_kit::number_field(ui, value, 0.001..=1e6, 1.0, " mm");
            });
        }
        ui_kit::row(ui, tr!(app, "render.stage_panels.grain_angle"), |ui| {
            ui_kit::number_field(ui, &mut view.mapping_angle_deg, -180.0..=180.0, 1.0, "°");
        });
        ui_kit::checkbox(ui, tr!(app, "ui.morph_flip_v"), &mut view.imported.options.flip_v);
        let raytrace = app.render_workspace.view.method != ImageMethod::Raster;
        let ready = raytrace
            && current_target(app, view)
            && view.imported.unresolved.is_empty()
            && !view.imported.paths.is_empty()
            && [&view.imported.author, &view.imported.source, &view.imported.license].into_iter().all(|text| !text.trim().is_empty());
        if ui_kit::button(ui, tr!(app, "render.output_check"), ui_kit::Button::Enabled(ready)).clicked()
            && let Err(error) = begin(app, view, ui.ctx(), true)
        {
            app.set_status(error, true);
        }
        let save_label = if view.imported.paths.len() > 1 { tr!(app, "render.library_save_maps") } else { tr!(app, "render.surface_import.save") };
        let save = ui_kit::button(ui, save_label, ui_kit::Button::Enabled(ready));
        crate::scenario::publish_target("render:surface-import:save", save.rect);
        if save.clicked()
            && let Err(error) = begin(app, view, ui.ctx(), false)
        {
            app.set_status(error, true);
        }
        if !raytrace {
            ui_kit::text(ui, tr!(app, "render.surface_import.raytrace_required"), ui_kit::Text::Note("surface_import:raytrace"));
        }
    });
    choose
}

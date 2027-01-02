//! Existing Render-panel library browser. Engine commands own catalog resolution,
//! assignments and saved resources; this view owns only search and request drafts.
use cad_geom::det::DetMath;

#[path = "render_workspace_library_review.rs"]
pub(super) mod review;
#[path = "render_workspace_surface_import.rs"]
mod surface_import;

use super::{ImageMethod, materials, setups};
use crate::ui_kit::BackingTooltipExt as _;
use crate::{SolveApp, ui_kit};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::{
    Sel,
    doc::{Document, ModelState},
};
use solidcraft_theme::Tokens;
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};

#[derive(Clone, Debug)]
pub(super) struct View {
    kind: String,
    query: String,
    entries: Vec<Value>,
    selected: Option<String>,
    details: Option<Value>,
    loaded: bool,
    offset: usize,
    total: usize,
    next: Option<usize>,
    target_query: String,
    targets: Vec<materials::Target>,
    profiles: BTreeMap<String, String>,
    target: Option<materials::Target>,
    picked_target: Option<String>,
    target_revision: Option<u64>,
    target_document: Option<Weak<Document>>,
    pub(super) review: Option<review::Draft>,
    removal: Option<review::Removal>,
    look_tab: usize,
    light_scope: usize,
    physical_name: String,

    center: [f64; 3],
    extent: f64,
    availability: String,
    collection: usize,
    collection_query: String,
    navigation: BTreeMap<String, Navigation>,
    category: String,
    layout: usize,
    looks: DesignLooks,
    labels: BTreeMap<(String, String), String>,
    statuses: BTreeMap<(String, String), String>,
    preview: Option<SourcePreview>,
    preview_error: Option<String>,
    mapping_plane: usize,
    mapping_scale: f64,
    mapping_angle_deg: f64,
    imported: surface_import::View,
}
/// `appearance.list` and `appearance.chain` read both the document and its evaluated bodies.
/// Weak identities let a closed document and its geometry go; selection affects only the chains.
#[derive(Clone, Debug, Default)]
struct DesignLooks {
    document: Weak<Document>,
    model: Weak<ModelState>,
    in_design: Option<Arc<[Value]>>,
    selection: Option<Vec<Sel>>,
    selected: Vec<Value>,
}

impl View {
    fn follow_design(&mut self, app: &SolveApp) {
        let model = app.session.model.state();
        if self.looks.document.as_ptr() != Arc::as_ptr(&app.session.doc) || self.looks.model.as_ptr() != Arc::as_ptr(&model) {
            self.looks = DesignLooks { document: Arc::downgrade(&app.session.doc), model: Arc::downgrade(&model), ..Default::default() };
            self.loaded = false;
        }
    }

    fn in_design(&mut self, app: &mut SolveApp) -> Result<Arc<[Value]>, String> {
        self.follow_design(app);
        if let Some(looks) = &self.looks.in_design {
            return Ok(looks.clone());
        }
        let mut reply = app.run("appearance.list", json!({}))?;
        let Some(Value::Array(looks)) = reply.as_object_mut().and_then(|fields| fields.remove("in_design")) else {
            return Err(tr!("render.error_library_reply").into());
        };
        // A model-reading command can finish a pending evaluation before it answers.
        self.follow_design(app);
        Ok(self.looks.in_design.insert(looks.into()).clone())
    }
}

#[derive(Clone, Debug)]
struct Navigation {
    query: String,
    offset: usize,
    selected: Option<String>,
    details: Option<Value>,
    availability: String,
}
#[derive(Clone)]
struct SourcePreview {
    id: String,
    sha256: String,
    texture: egui::TextureHandle,
}

#[cfg(test)]
pub(super) fn clear_preview_texture(app: &mut SolveApp) {
    app.render_workspace.view.library.preview = None;
}
impl std::fmt::Debug for SourcePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourcePreview").field("id", &self.id).field("sha256", &self.sha256).finish()
    }
}
impl Default for View {
    fn default() -> Self {
        Self {
            kind: "appearances".into(),
            query: String::new(),
            entries: Vec::new(),
            selected: None,
            details: None,
            loaded: false,
            offset: 0,
            total: 0,
            next: None,
            target_query: String::new(),
            targets: Vec::new(),
            profiles: BTreeMap::new(),
            target: None,
            picked_target: None,
            target_revision: None,
            target_document: None,
            review: None,
            removal: None,
            look_tab: 0,
            light_scope: 0,
            physical_name: "Reference material".into(),

            center: [0.0; 3],
            extent: 1000.0,
            availability: "all".into(),
            collection: 0,
            collection_query: String::new(),
            navigation: Default::default(),
            category: String::new(),
            layout: 0,
            looks: Default::default(),
            labels: Default::default(),
            statuses: Default::default(),
            preview: None,
            preview_error: None,
            mapping_plane: 0,
            mapping_scale: 1.0,
            mapping_angle_deg: 0.0,
            imported: surface_import::View::default(),
        }
    }
}

fn refresh(app: &mut SolveApp, view: &mut View) -> Result<(), String> {
    if matches!(view.collection, 1 | 2) {
        let keys: Vec<_> = if view.collection == 1 {
            app.preferences.render_library_favorites.iter().take(256).cloned().collect()
        } else {
            app.preferences.render_library_recent.iter().take(32).cloned().collect()
        };
        view.entries = keys
            .into_iter()
            .filter_map(|(kind, id)| {
                let detail = describe(app, view, &kind, &id).ok()?;
                let mut entry = detail["resource"].clone();
                entry["resource"] = detail["resource"].clone();
                entry["projection"] = detail["projection"].clone();
                entry["library_kind"] = json!(kind);
                entry["catalog_identity"] = json!(id);
                Some(entry)
            })
            .collect();
        view.total = view.entries.len();
        view.next = None;
    } else if view.collection == 3 || matches!(view.kind.as_str(), "appearances" | "selene_appearances" | "materials") && view.look_tab == 0 {
        view.entries = if view.collection == 3 {
            view.in_design(app)?.to_vec()
        } else {
            look_up(app, "appearance.library", json!({}))?["appearances"].as_array().cloned().unwrap_or_default()
        };
        for entry in &mut view.entries {
            entry["library_kind"] = json!("appearances");
        }
        if view.collection == 0 {
            for kind in ["selene_appearances", "materials"] {
                let reply = look_up(app, "render.library.list", json!({"kind":kind,"limit":128}))?;
                for mut entry in reply["items"].as_array().cloned().unwrap_or_default() {
                    let detail = look_up(app, "render.library.describe", json!({"kind":kind,"id":entry["id"]}))?;
                    entry["resource"] = detail["resource"].clone();
                    entry["projection"] = detail["projection"].clone();
                    entry["library_kind"] = json!(kind);
                    view.entries.push(entry);
                }
            }
        }
        view.total = view.entries.len();
        view.next = None;
    } else if view.light_scope == 3 && matches!(view.kind.as_str(), "scenes" | "selene_shots" | "lighting" | "environments") {
        view.entries.clear();
        for kind in ["scenes", "selene_shots", "lighting", "environments"] {
            let reply = look_up(app, "render.library.list", json!({"kind":kind,"query":view.query,"limit":128}))?;
            for mut entry in reply["items"].as_array().cloned().unwrap_or_default() {
                entry["library_kind"] = json!(kind);
                view.entries.push(entry);
            }
        }
        view.total = view.entries.len();
        view.next = None;
    } else {
        let reply = look_up(
            app,
            "render.library.list",
            json!({"kind":view.kind,"query":view.query,"offset":view.offset,"limit":48,"availability":if view.kind=="physical_profiles" {"all"} else {&view.availability}}),
        )?;
        view.entries = reply["items"].as_array().cloned().ok_or_else(|| tr!("render.error_library_reply").to_string())?;
        // Capture authored optical parameters once per page; selection remains read-only.
        for entry in &mut view.entries {
            if let Some(id) = entry["id"].as_str() {
                let detail = look_up(app, "render.library.describe", json!({"kind":view.kind,"id":id}))?;
                entry["resource"] = detail["resource"].clone();
            }
        }
        view.total = reply["total"].as_u64().and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
        view.next = reply["next_offset"].as_u64().and_then(|n| usize::try_from(n).ok());
    }
    view.loaded = true;
    // Search/page changes preserve the independently inspected resource.
    Ok(())
}

fn refresh_if_needed(app: &mut SolveApp, view: &mut View) {
    view.follow_design(app);
    if !view.loaded
        && let Err(error) = refresh(app, view)
    {
        view.entries.clear();
        view.total = 0;
        view.next = None;
        app.set_status(error, true);
    }
}

fn current_target(app: &SolveApp, view: &View) -> bool {
    view.target.is_some()
        && view.target_revision == Some(app.session.revision)
        && view.target_document.as_ref().is_some_and(|d| Weak::ptr_eq(d, &Arc::downgrade(&app.session.doc)))
        && !app.session.model.is_stale()
}
fn refresh_targets(app: &mut SolveApp, view: &mut View) -> Result<(), String> {
    let reply = app.run("render.library.targets", json!({"query":view.target_query,"limit":128}))?;
    view.targets = serde_json::from_value(reply["items"].clone()).map_err(|e| e.to_string())?;
    view.profiles = reply["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["name"].as_str()?.to_owned(), row["physical_profile"].as_str()?.to_owned())))
        .collect();
    view.target = None;
    view.target_revision = Some(app.session.revision);
    view.target_document = Some(Arc::downgrade(&app.session.doc));
    if let (Ok(min), Ok(max)) =
        (serde_json::from_value::<Vec3>(reply["bounds"]["min"].clone()), serde_json::from_value::<Vec3>(reply["bounds"]["max"].clone()))
    {
        let c = (min + max) * 0.5;
        let size = max - min;
        let extent = size.x.max(size.y).max(size.z);
        if extent.is_finite() && (0.001..=1e6).contains(&extent) {
            view.center = [c.x, c.y, c.z];
            view.extent = extent;
        }
    }
    Ok(())
}
fn target_controls(app: &mut SolveApp, ui: &mut egui::Ui, view: &mut View) {
    ui.label(tr!(app, "render.library_target"));
    let search = ui_kit::bounded_cell_editor(
        ui,
        ui.scope_id().with("render_library_target_search"),
        &mut view.target_query,
        tr!(app, "render.material_filter"),
        false,
        128,
    );
    crate::panel_runtime::register_content_focus(ui.ctx(), &search);
    if ui_kit::button(ui, tr!(app, "render.material_refresh"), ui_kit::Button::Normal).clicked()
        && let Err(e) = refresh_targets(app, view)
    {
        app.set_status(e, true);
    }
    let label = view.target.as_ref().map_or_else(|| tr!(app, "render.material_choose_body").to_string(), |t| t.name.clone());
    ui_kit::dropdown_menu(ui, "render_library_target", &label, |ui| {
        egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
            for target in &view.targets {
                if ui_kit::list_picker(ui, &format!("library-target:{}", target.ordinal), &target.name, view.target.as_ref() == Some(target))
                    .clicked()
                {
                    view.target = Some(target.clone());
                    ui.close();
                }
            }
        });
    });
    if view.target.is_some() && !current_target(app, view) {
        ui_kit::text(ui, tr!(app, "render.material_revalidate_needed"), ui_kit::Text::Note("render.material_revalidate_needed"));
    }
}
fn patch(app: &SolveApp) -> Result<Value, String> {
    serde_json::to_value(setups::snapshot(app)?).map_err(|e| e.to_string())
}

const KINDS: &[(&str, &str)] = &[
    ("appearances", "render.appearances"),
    ("native_scenes", "render.library_native_scenes"),
    ("surfaces", "render.library_surfaces"),
    ("hdr", "render.library_hdr"),
    ("rigs", "render.library_rigs"),
    ("selene_appearances", "render.library_selene"),
    ("physical_profiles", "render.library_physical_profiles"),
    ("scenes", "render.library_scenes"),
    ("selene_shots", "render.library_selene_shots"),
    ("materials", "render.library_material_concepts"),
    ("lighting", "render.library_light_concepts"),
    ("environments", "render.library_environment_concepts"),
    ("quality", "render.library_quality_concepts"),
    ("capabilities", "render.library_capabilities"),
];

const LOOK_KINDS: &[&str] = &["appearances", "materials", "selene_appearances"];

fn switch_kind(view: &mut View, kind: &str) {
    if view.kind == kind || !KINDS.iter().any(|(value, _)| *value == kind) {
        return;
    }
    view.navigation.insert(
        view.kind.clone(),
        Navigation {
            query: view.query.clone(),
            offset: view.offset,
            selected: view.selected.clone(),
            details: view.details.clone(),
            availability: view.availability.clone(),
        },
    );
    view.kind = kind.into();
    if let Some(saved) = view.navigation.get(kind) {
        view.query = saved.query.clone();
        view.offset = saved.offset;
        view.selected = saved.selected.clone();
        view.details = saved.details.clone();
        view.availability = saved.availability.clone();
    } else {
        view.query.clear();
        view.offset = 0;
        view.selected = None;
        view.details = None;
        view.availability = "all".into();
    }
    view.loaded = false;
    view.category.clear();
    view.preview = None;
    view.preview_error = None;
}
pub(super) fn open_category(app: &mut SolveApp, kind: &str) {
    // Explicit catalog browsing retains read-only Inspector workflows on the library stage.
    let stage = match kind {
        "native_scenes" | "rigs" | "hdr" | "scenes" | "selene_shots" | "lighting" | "environments" => "light",
        "quality" | "capabilities" => "output",
        _ => "look",
    };
    let _ = app.run("view.render_stage", json!({"stage":stage}));

    switch_kind(&mut app.render_workspace.view.library, kind);
    let view = &mut app.render_workspace.view.library;
    view.collection = 0;
    view.look_tab = usize::from(matches!(kind, "surfaces" | "physical_profiles"));
    view.light_scope = match kind {
        "rigs" => 1,
        "hdr" | "environments" => 2,
        "scenes" | "selene_shots" | "lighting" => 3,
        _ => 0,
    };
    app.render_workspace.view.library_focus_pending = true;
}
pub(super) fn choose(app: &mut SolveApp, view: &mut View, kind: &str, id: &str) -> Result<(), String> {
    let detail = describe(app, view, kind, id)?;
    switch_kind(view, kind);
    if kind == "physical_profiles" && view.look_tab == 0 {
        view.look_tab = 1;
        view.collection = 0;
    }
    let display = detail["resource"]["name"].as_str().or_else(|| detail["resource"]["designation"].as_str()).unwrap_or(id).to_string();
    let status = detail["projection"]["status"].as_str().unwrap_or("reference_only").to_string();
    view.details = Some(detail);
    view.selected = Some(id.into());
    view.preview = None;
    view.preview_error = None;
    let key = (kind.to_string(), id.to_string());
    app.preferences.render_library_recent.retain(|old| old != &key);
    app.preferences.render_library_recent.push_front(key.clone());
    app.preferences.render_library_recent.truncate(32);
    if matches!(view.collection, 1 | 2) {
        view.loaded = false;
    }
    view.statuses.insert(key.clone(), status);
    view.labels.insert(key, display);
    view.labels.retain(|key, _| app.preferences.render_library_favorites.contains(key) || app.preferences.render_library_recent.contains(key));
    view.statuses.retain(|key, _| app.preferences.render_library_favorites.contains(key) || app.preferences.render_library_recent.contains(key));
    Ok(())
}

fn choose_in_stage(app: &mut SolveApp, view: &mut View, kind: &str, id: &str) -> Result<(), String> {
    // A stage scope can combine several catalog kinds. Inspecting a tile keeps
    // that scope's search and category, rather than navigating to another catalog.
    let query = view.query.clone();
    let category = view.category.clone();
    let offset = view.offset;
    choose(app, view, kind, id)?;
    view.query = query;
    view.category = category;
    view.offset = offset;
    Ok(())
}

/// What the panel reads from the catalog to draw itself: one page takes a command per tile. They
/// are no steps of the person's, so they stay out of the log and of a problem report's recent
/// steps, which they pushed out (#18466). One that fails is written down as any failed command.
pub(super) fn look_up(app: &mut SolveApp, id: &str, params: Value) -> Result<Value, String> {
    let reply = app.session.execute(id, &params).map_err(|error| error.to_string());
    if reply.is_err() {
        app.finish_command(id, &reply);
        crate::issue_report::ticket::step_params(app, id, &params);
    }
    reply
}

/// Resolve previews and Inspector metadata through the same public catalog commands.
fn look_signature(entry: &Value) -> Value {
    // A glow is a fifth part, so the keys of looks without one stay as they were saved.
    match entry.get("emissive").filter(|glow| !glow.is_null()) {
        Some(glow) => json!([entry["name"], entry["color"], entry["opacity"], entry["pbr"], glow]),
        None => json!([entry["name"], entry["color"], entry["opacity"], entry["pbr"]]),
    }
}
pub(super) fn appearance_id(entry: &Value) -> String {
    entry["id"].as_str().map(str::to_owned).unwrap_or_else(|| look_signature(entry).to_string())
}
fn describe(app: &mut SolveApp, view: &mut View, kind: &str, id: &str) -> Result<Value, String> {
    if kind != "appearances" {
        return look_up(app, "render.library.describe", json!({"kind":kind,"id":id}));
    }
    let detail = |items: &[Value]| {
        let resource = items.iter().find(|item| appearance_id(item) == id)?;
        Some(json!({"resource":resource,"projection":{"status":if resource["available"] == false { "blocked" } else { "native_appearance" }}}))
    };
    let library = look_up(app, "appearance.library", json!({}))?;
    if let Some(found) = library["appearances"].as_array().and_then(|items| detail(items)) {
        return Ok(found);
    }
    if let Some(found) = detail(&view.in_design(app)?) {
        return Ok(found);
    }
    // Custom looks carry their complete definition in their preference key,
    // so a favourite survives closing its originating design.
    if let Ok(Value::Array(parts)) = serde_json::from_str::<Value>(id)
        && matches!(parts.len(), 4 | 5)
    {
        let mut resource = json!({"name":parts.first(),"color":parts.get(1),"opacity":parts.get(2),"pbr":parts.get(3)});
        if let Some(glow) = parts.get(4) {
            resource["emissive"] = glow.clone();
        }
        return Ok(json!({"resource":resource,"projection":{"status":"native_appearance"}}));
    }
    Err("appearance is no longer available".into())
}

fn preview_parameters(entry: &Value) -> Value {
    let source = entry.get("resource").unwrap_or(entry);
    if let Some(parameters) = source.pointer("/baseline_projection/runtime_parameters") {
        return parameters.clone();
    }
    if let (Some(low), Some(high)) = (source["base_linear_low"].as_array(), source["base_linear_high"].as_array()) {
        let color: Vec<_> = low
            .iter()
            .zip(high)
            .take(3)
            .map(|(a, b)| {
                let linear = ((a.as_f64().unwrap_or(0.0) + b.as_f64().unwrap_or(0.0)) * 0.5).clamp(0.0, 1.0);
                let encoded = if linear <= 0.0031308 { linear * 12.92 } else { 1.055 * linear.det_powf(1.0 / 2.4) - 0.055 };
                (encoded * 255.0).round() as u8
            })
            .collect();
        return json!({"color":color,"opacity":1.0,"pbr":{"metallic":source["metallic"],"roughness":source["roughness"],"dielectric_ior":1.5}});
    }
    source.clone()
}
pub(super) fn tile_sphere(entry: &Value) -> ui_kit::Sphere {
    let p = preview_parameters(entry);
    let color = crate::dialogs_appearance::parse_color(&p["color"]).map(|[r, g, b]| egui::Color32::from_rgb(r, g, b)).unwrap_or(Tokens::get().body);
    let scalar = |key: &str, default: f64| p["pbr"][key].as_f64().filter(|v| v.is_finite()).unwrap_or(default).clamp(0.0, 1.0);
    let opacity = p["opacity"].as_f64().filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 1.0);
    let kind = if opacity < 1.0 {
        ui_kit::FinishKind::Glass
    } else if scalar("metallic", if category(entry) == "metal" { 1.0 } else { 0.0 }) >= 0.5 {
        ui_kit::FinishKind::Metal
    } else if scalar("roughness", 0.5) <= 0.2 {
        ui_kit::FinishKind::Gloss
    } else if scalar("roughness", 0.5) >= 0.7 {
        ui_kit::FinishKind::Matte
    } else {
        ui_kit::FinishKind::Satin
    };
    ui_kit::Sphere { color, kind, opacity: Some(opacity as f32) }
}
fn user_count(entry: &Value) -> usize {
    crate::dialogs_appearance::IN_DESIGN_USERS.iter().filter_map(|key| entry[*key].as_array()).map(Vec::len).fold(0, usize::saturating_add)
}
/// Where a design look comes from (`assigned`, `material`, `imported`), as an `appearance.list`
/// `in_design` entry gives it; empty for a library entry the design does not use.
fn usage_sources(usage: &Value) -> Vec<String> {
    usage["sources"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}
/// A library tile's tooltip: the look's name, category, finish, its users in the design and its
/// availability, and for a look the design uses, where it comes from (#14856).
fn library_tip(app: &SolveApp, id: &str, entry: &Value, used: &[Value]) -> String {
    let p = preview_parameters(entry);
    let usage = usage_for(entry, used).unwrap_or(entry);
    let users = user_count(usage);
    let names: Vec<_> = crate::dialogs_appearance::IN_DESIGN_USERS
        .iter()
        .filter_map(|key| usage[*key].as_array())
        .flatten()
        .take(128)
        .filter_map(|user| user.as_str().or_else(|| user["body"].as_str()))
        .collect();
    let scalar = |value: &Value| value.as_f64().map(|n| format!("{n:.2}")).unwrap_or_else(|| "—".into());
    // Where the look comes from, as the Appearance dialog's In This Design shows it (#14856).
    let sources = crate::dialogs_appearance::sources_text(app, &usage_sources(usage));
    let sources = if sources.is_empty() { String::new() } else { format!("\n{sources}") };
    let tip = format!(
        "{}\n{}\n{}: {} · {}: {}\n{}: {} · {}: {}\n{}: {} {}\n{}",
        entry["name"].as_str().unwrap_or(id),
        entry["category"].as_str().or_else(|| entry["family"].as_str()).unwrap_or(tr!(app, "render.library_in_design")),
        tr!(app, "render.library_metallic"),
        scalar(&p["pbr"]["metallic"]),
        tr!(app, "render.library_roughness"),
        scalar(&p["pbr"]["roughness"]),
        tr!(app, "render.library_ior"),
        scalar(&p["pbr"]["dielectric_ior"]),
        tr!(app, "render.library_opacity"),
        scalar(&p["opacity"]),
        tr!(app, "render.library_users"),
        users,
        names.join(", "),
        availability_label(
            app,
            entry.pointer("/projection/status").and_then(Value::as_str).or(Some(if entry["available"] == false {
                "blocked"
            } else {
                "native_appearance"
            }))
        )
    );
    format!("{tip}{sources}")
}
fn usage_for<'a>(entry: &Value, used: &'a [Value]) -> Option<&'a Value> {
    let source = entry.get("resource").unwrap_or(entry);
    let parameters = preview_parameters(entry);
    let name = source["name"].as_str()?;
    let name = if source.get("base_linear_low").is_some() || source.pointer("/baseline_projection/runtime_parameters").is_some() {
        format!("{} {name}", entry["id"].as_str()?)
    } else {
        name.to_string()
    };
    let color = crate::dialogs_appearance::parse_color(&parameters["color"])?;
    let glow = |look: &Value| look.get("emissive").and_then(crate::dialogs_appearance::parse_emissive);
    used.iter().find(|look| {
        look["name"].as_str() == Some(&name)
            && crate::dialogs_appearance::parse_color(&look["color"]) == Some(color)
            && look["opacity"].as_f64() == parameters["opacity"].as_f64()
            && glow(look) == glow(source)
            && ["metallic", "roughness", "dielectric_ior"].iter().all(|key| look["pbr"][*key].as_f64() == parameters["pbr"][*key].as_f64())
    })
}
fn matches_entry(entry: &Value, query: &str, category: &str, availability: &str) -> bool {
    let state = entry.pointer("/projection/status").and_then(Value::as_str).unwrap_or(if entry["available"] == false {
        "blocked"
    } else {
        "native_appearance"
    });
    let admitted = match availability {
        "usable" => matches!(state, "native_appearance" | "native_composition" | "implemented_pending_batch_validation"),
        "blocked" => state == "blocked",
        "specification" => state == "specification_only",
        _ => true,
    };
    let source = entry.get("resource").unwrap_or(entry);
    let query = query.to_lowercase();
    admitted
        && (category.is_empty() || entry["category"].as_str() == Some(category))
        && ["id", "name", "category", "family", "description", "domains", "process", "intended_use", "tags"]
            .iter()
            .filter_map(|field| source.get(*field))
            .any(|field| field.to_string().to_lowercase().contains(&query))
}

pub(crate) fn library_title(app: &SolveApp) -> String {
    let stage = app.render_workspace.view.stage;
    let key = if stage == super::Stage::Look && app.render_workspace.view.library.look_tab == 1 {
        "render.stage_panels.surfaces_references"
    } else {
        stage_title(stage)
    };
    app.tr_by_id(key).to_string()
}

pub(crate) fn library_mode(app: &SolveApp) -> Option<usize> {
    let view = &app.render_workspace.view.library;
    (app.render_workspace.view.stage == super::Stage::Look).then_some(if view.look_tab == 1 { 2 } else { view.layout })
}

pub(crate) fn set_library_mode(app: &mut SolveApp, mode: usize) {
    if mode > 2 || app.render_workspace.view.stage != super::Stage::Look {
        return;
    }
    let view = &mut app.render_workspace.view.library;
    let look_tab = usize::from(mode == 2);
    if mode < 2 {
        view.layout = mode;
    }
    if look_tab != view.look_tab {
        switch_kind(view, if look_tab == 0 { "appearances" } else { "surfaces" });
        view.collection = 0;
        view.look_tab = look_tab;
    }
}

fn prepare_look(app: &mut SolveApp) {
    if app.render_workspace.view.stage != super::Stage::Look {
        return;
    }
    let view = &mut app.render_workspace.view.library;
    let compatible =
        if view.look_tab == 1 { matches!(view.kind.as_str(), "surfaces" | "physical_profiles") } else { LOOK_KINDS.contains(&view.kind.as_str()) };
    if !compatible {
        let kind = if view.look_tab == 1 { "surfaces" } else { "appearances" };
        switch_kind(view, kind);
        view.collection = 0;
    }
}

fn stage_contents(app: &mut SolveApp, ui: &mut egui::Ui, stage: super::Stage) {
    match stage {
        super::Stage::Look => ui_kit::catalog_scope(ui, |ui| {
            if app.render_workspace.view.library.look_tab == 0 {
                browse_contents(app, ui, true);
            } else {
                surface_panel(app, ui);
            }
        }),
        super::Stage::Light => light_panel(app, ui),
        super::Stage::Frame => super::shot::presets(app, ui),
        super::Stage::Output => super::inspector::size_presets(app, ui),
    }
}

/// The shared host owns placement and the header. The library owns its catalog and drafts.
pub(crate) fn shared_library(app: &mut SolveApp, ui: &mut egui::Ui) {
    prepare_look(app);
    let stage = app.render_workspace.view.stage;
    ui_kit::scope(ui, |ui| {
        if matches!(stage, super::Stage::Frame | super::Stage::Output) {
            let top = ui.cursor().top();
            let scroll = egui::ScrollArea::vertical()
                .id_salt(("render_library_presets", stage.key()))
                .min_scrolled_height(0.0)
                .auto_shrink([false, true])
                .show(ui, |ui| stage_contents(app, ui, stage));
            crate::panel_runtime::report_content_extent(ui, top, scroll.content_size.y, false);
        } else {
            stage_contents(app, ui, stage);
        }
    });
}

fn stage_title(stage: super::Stage) -> &'static str {
    match stage {
        super::Stage::Look => "render.appearances",
        super::Stage::Light => "render.studios_environments",
        super::Stage::Frame => "render.stage_frame",
        super::Stage::Output => "render.size_presets",
    }
}

fn restore_view(app: &mut SolveApp, mut view: View) {
    if let Some(review) = app.render_workspace.view.library.review.take() {
        view.review = Some(review);
    }
    if let Some(removal) = app.render_workspace.view.library.removal.take() {
        view.removal = Some(removal);
    }
    app.render_workspace.view.library = view;
}

const LIGHT_SCOPES: &[(&str, &str)] = &[
    ("native_scenes", "render.stage_panels.studios"),
    ("rigs", "render.stage_panels.rigs"),
    ("hdr", "render.stage_panels.environments"),
    ("scenes", "render.stage_panels.specifications"),
    ("mine", "render.stage_panels.mine"),
];

fn light_panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let top = ui.cursor().top();
    let mut view = std::mem::take(&mut app.render_workspace.view.library);
    let previous = view.light_scope;
    let labels: Vec<_> = LIGHT_SCOPES.iter().map(|(_, key)| app.tr_by_id(key)).collect();
    ui_kit::choice_row(ui, tr!(app, "render.stage_panels.scope"), "render_light_scope", &mut view.light_scope, &labels);
    let compatible = match view.light_scope {
        0 => view.kind == "native_scenes",
        1 => view.kind == "rigs",
        2 => view.kind == "hdr",
        3 => matches!(view.kind.as_str(), "scenes" | "selene_shots" | "lighting" | "environments"),
        4 => true,
        _ => false,
    };
    if previous != view.light_scope || !compatible {
        if let Some((kind, _)) = LIGHT_SCOPES.get(view.light_scope)
            && *kind != "mine"
        {
            switch_kind(&mut view, kind);
        }
        view.collection = 0;
    }
    if view.light_scope == 4 {
        ui.add_enabled_ui(false, |ui| {
            ui_kit::search_field(ui, ui.scope_id().with("render_mine_search"), &mut view.query, tr!(app, "render.stage_panels.search_studios"));
            ui_kit::button(ui, tr!(app, "render.stage_panels.apply"), ui_kit::Button::Normal);
        });
        ui_kit::text(ui, tr!(app, "render.stage_panels.mine_pending"), ui_kit::Text::Note("render:mine:reason"));
        crate::panel_runtime::report_content_extent(ui, top, ui.cursor().top() - top, false);
        restore_view(app, view);
        return;
    }
    catalog_search(app, ui, &mut view, "render.stage_panels.search_studios");
    let reason =
        if view.light_scope == 3 { Some(tr!(app, "render.library_specification_only").to_string()) } else { selected_light_reason(app, &view) };
    let layout = ui_kit::CatalogLayout::new(ui, "render:light:catalog", 0);
    let body_top = ui.cursor().top();
    let body_height = layout.body(ui, |ui| {
        let identities: Vec<_> = view.entries.iter().map(|e| format!("render:light:{}", e["id"].as_str().unwrap_or(""))).collect();
        let tiles: Vec<_> = view
            .entries
            .iter()
            .zip(&identities)
            .map(|(entry, identity)| ui_kit::SphereTile {
                id: identity,
                name: entry["name"].as_str().unwrap_or(""),
                sphere: ui_kit::Sphere { color: Tokens::get().body, kind: ui_kit::FinishKind::Metal, opacity: None },
                selected: view.selected.as_deref() == entry["id"].as_str(),
                users: 0,
                tip: entry["name"].as_str().unwrap_or(""),
                badge: Some(tile_badge(app, entry)),
            })
            .collect();
        if let Some(entry) = ui_kit::sphere_grid(ui, &tiles).and_then(|index| view.entries.get(index)).cloned()
            && let Some(id) = entry["id"].as_str()
        {
            let kind = entry["library_kind"].as_str().unwrap_or(&view.kind).to_string();
            if let Err(error) = choose_in_stage(app, &mut view, &kind, id) {
                app.set_status(error, true);
            }
        }
        if view.light_scope == 3
            && let Some(detail) = &view.details
        {
            ui_kit::text(ui, detail["resource"]["description"].as_str().unwrap_or(""), ui_kit::Text::Note("render:specification"));
        }
        ui.min_size().y
    });
    catalog_footer(&layout, ui, body_top, body_height, |ui| {
        catalog_pages(app, ui, &mut view);
        if let Some(reason) = &reason {
            ui_kit::text(ui, reason, ui_kit::Text::Note("render:light:reason"));
        }
        if view.kind == "hdr"
            && view.details.as_ref().is_some_and(|d| d["projection"]["status"] != "blocked")
            && let Some(id) = view.selected.clone()
        {
            source_preview(app, ui, &mut view, &id);
        }
        let apply = ui_kit::button(ui, tr!(app, "render.stage_panels.apply"), ui_kit::Button::Enabled(view.selected.is_some() && reason.is_none()));
        crate::scenario::publish_target("render:light:review", apply.rect);
        if apply.clicked()
            && let Some(id) = view.selected.clone()
            && let Err(error) = refresh_targets(app, &mut view).and_then(|()| review::light(app, &view, &id))
        {
            app.set_status(error, true);
        }
        ui_kit::catalog_footer_with_tip(ui, tr!(app, "render.stage_layout.studio_note"), tr!(app, "render.stage_panels.studio_note"));
    });
    restore_view(app, view);
}

fn catalog_footer(layout: &ui_kit::CatalogLayout, ui: &mut egui::Ui, body_top: f32, body_height: f32, draw: impl FnOnce(&mut egui::Ui)) {
    // The catalog allocates a filling scroll body. Use its actual content height
    // and the footer's content height for a sole side panel's preferred size.
    let mut footer_height = 0.0;
    layout.footer(ui, |ui| {
        draw(ui);
        footer_height = ui.min_size().y;
    });
    let gap = if footer_height > 0.0 { ui.spacing().item_spacing.y } else { 0.0 };
    crate::panel_runtime::report_content_extent(ui, body_top, body_height + gap + footer_height, false);
}

fn catalog_search(app: &mut SolveApp, ui: &mut egui::Ui, view: &mut View, hint: &str) {
    let search = ui_kit::search_field(ui, ui.scope_id().with("render_stage_catalog_search"), &mut view.query, app.tr_by_id(hint));
    crate::panel_runtime::register_content_focus(ui.ctx(), &search);
    crate::scenario::publish_target("render:library-search", search.rect);
    let end = view.query.char_indices().nth(128).map_or(view.query.len(), |(at, _)| at);
    view.query.truncate(end);
    if search.changed() {
        view.offset = 0;
        view.loaded = false;
    }
    refresh_if_needed(app, view);
}
fn catalog_pages(app: &SolveApp, ui: &mut egui::Ui, view: &mut View) {
    if view.offset > 0 || view.next.is_some() {
        ui.horizontal(|ui| {
            if ui_kit::button(ui, tr!(app, "render.library_previous"), ui_kit::Button::Enabled(view.offset > 0)).clicked() {
                view.offset = view.offset.saturating_sub(48);
                view.loaded = false;
            }
            if ui_kit::button(ui, tr!(app, "render.library_next"), ui_kit::Button::Enabled(view.next.is_some())).clicked() {
                view.offset = view.next.unwrap_or(view.offset);
                view.loaded = false;
            }
        });
    }
}
fn surface_panel(app: &mut SolveApp, ui: &mut egui::Ui) {
    let mut view = std::mem::take(&mut app.render_workspace.view.library);
    let shared = crate::panel_runtime::shared_content_measurement(ui.ctx());
    let mut scope = usize::from(view.kind == "physical_profiles");
    if ui_kit::segmented(
        ui,
        &mut scope,
        &[tr!(app, "render.stage_panels.surfaces"), tr!(app, "render.stage_panels.references")],
        ui_kit::Segments { compact: true, proportional: true, targets: &["render:surfaces", "render:references"], ..Default::default() },
    ) {
        switch_kind(&mut view, if scope == 0 { "surfaces" } else { "physical_profiles" });
    }
    if scope == 0 && !shared {
        surface_import::controls(app, ui, &mut view);
    }
    catalog_search(app, ui, &mut view, "render.stage_panels.search_surfaces");
    let layout = ui_kit::CatalogLayout::new(ui, "render:surface:catalog", 3);
    let body_top = ui.cursor().top();
    let body_height = layout.body(ui, |ui| {
        if scope == 0 && shared {
            surface_import::controls(app, ui, &mut view);
        }
        for entry in view.entries.clone() {
            let id = entry["id"].as_str().unwrap_or("");
            let label = entry["name"].as_str().or_else(|| entry["resource"]["designation"].as_str()).unwrap_or(id);
            let mut item = ui_kit::MenuItem::new(id, label, "grid");
            item.highlighted = view.selected.as_deref() == Some(id);
            let status = if scope == 0 {
                SurfaceVariants::read(&entry).label(app)
            } else {
                short_availability(app, entry.pointer("/projection/status").and_then(Value::as_str))
            };
            let response = item.search_row(ui, &view.query, status, None);
            crate::scenario::publish_target(&format!("render:library:{id}"), response.rect);
            if response.clicked() {
                let kind = view.kind.clone();
                if let Err(error) = choose_in_stage(app, &mut view, &kind, id) {
                    app.set_status(error, true);
                }
            }
        }
        ui.min_size().y
    });
    catalog_footer(&layout, ui, body_top, body_height, |ui| {
        catalog_pages(app, ui, &mut view);
        if let Some(id) = view.selected.clone() {
            if scope == 0 {
                ui_kit::divider(ui, "surface:rule");
                if SurfaceVariants::selected(&view).has_maps() {
                    ui_kit::text(ui, tr!(app, "render.stage_panels.source_note"), ui_kit::Text::Note("surface:note"));
                    source_preview(app, ui, &mut view, &id);
                }
                surface_controls(app, ui, &mut view, &id);
                if let Some(detail) = view.details.clone() {
                    let title = tr!(app, "render.library_details").to_string();
                    ui_kit::section(ui, ("surface:inspect", &id), &title, false, |ui| {
                        if let Some(description) = detail["resource"]["description"].as_str() {
                            ui_kit::text(ui, description, ui_kit::Text::Note("surface:description"));
                        }
                        for source in detail["sources"].as_array().into_iter().flatten().take(128) {
                            if let Some(url) = source["url"].as_str() {
                                ui.hyperlink_to(source["title"].as_str().unwrap_or(url), url);
                            }
                        }
                        if ui_kit::button(ui, tr!(app, "render.copy_request"), ui_kit::Button::Normal).clicked() {
                            ui.ctx().copy_text(serde_json::to_string_pretty(&detail).unwrap_or_default());
                        }
                    });
                }
            } else if let Some(detail) = view.details.clone() {
                physical_controls(app, ui, &mut view, &id, &detail);
            }
        }
    });
    restore_view(app, view);
}
fn light_reason(app: &SolveApp, _kind: &str) -> Option<String> {
    if app.render_workspace.view.method == ImageMethod::Raster {
        return Some(tr!(app, "render.environment_tiles_require_raytrace").into());
    }
    patch(app).err()
}

/// Catalogue availability only; the typed engine projection remains authoritative.
fn selected_light_reason(app: &SolveApp, view: &View) -> Option<String> {
    if let Some(reason) = light_reason(app, &view.kind) {
        return Some(reason);
    }
    if app.render_workspace.view.method == ImageMethod::CpuRaytrace && view.kind == "rigs" {
        let maximum = view
            .details
            .as_ref()
            .and_then(|detail| detail["resource"]["lights"].as_array())
            .into_iter()
            .flatten()
            .filter(|light| light["type"] == "rectangular_area")
            .filter_map(|light| light["emission"]["rgb"].as_array())
            .flatten()
            .filter_map(Value::as_f64)
            .fold(0.0, f64::max);
        if maximum > 64.0 {
            return Some(tr!("render.cpu_studio_radiance_limit", radiance = &maximum.to_string()));
        }
    }
    None
}

/// List and describe report the same projection. A supported finish can still
/// have only a uniform approximation, for example without the bundled maps.
#[derive(Default)]
struct SurfaceVariants {
    uniform: bool,
    gpu_maps: bool,
    cpu_saved_maps: bool,
}

impl SurfaceVariants {
    fn selected(view: &View) -> Self {
        view.details.as_ref().map(Self::read).unwrap_or_default()
    }

    fn read(entry: &Value) -> Self {
        let projection = &entry["projection"];
        if projection["status"] != "implemented_pending_batch_validation" || entry["available"] == false || entry["resource"]["available"] == false {
            return Self::default();
        }
        let variants = projection["variants"].as_array();
        let has = |name: &str| variants.is_some_and(|items| items.iter().any(|item| item == name));
        Self { uniform: has("uniform_opaque"), gpu_maps: has("gpu_planar_maps"), cpu_saved_maps: has("cpu_saved_planar_maps") }
    }

    fn has_maps(&self) -> bool {
        self.gpu_maps || self.cpu_saved_maps
    }

    fn map_restriction(&self, method: ImageMethod) -> Option<&'static str> {
        match (self.cpu_saved_maps, self.gpu_maps, method) {
            (false, false, _) => Some(if self.uniform { "render.library_no_maps" } else { "render.library_short_blocked" }),
            (true, _, ImageMethod::CpuRaytrace) | (_, true, ImageMethod::GpuRaytrace) => None,
            (true, false, _) => Some("render.library_maps_cpu_only"),
            (false, true, _) => Some("render.library_maps_gpu_only"),
            (true, true, ImageMethod::Raster) => Some("render.surface_import.raytrace_required"),
        }
    }

    fn label<'a>(&self, app: &'a SolveApp) -> &'a str {
        let method = app.render_workspace.view.method;
        if self.map_restriction(method).is_none() {
            if method == ImageMethod::CpuRaytrace { tr!(app, "render.library_saved_maps") } else { tr!(app, "render.library_gpu_maps") }
        } else if self.uniform {
            tr!(app, "render.library_uniform_only")
        } else {
            tr!(app, "render.library_short_blocked")
        }
    }
}

/// The button uses the same portable numerical validator as saving. Stable
/// identities distinguish an unrelated optical body from this map target.
fn cpu_maps_supported(app: &SolveApp, view: &View) -> bool {
    let Some(target) = view.target.as_ref().and_then(|target| target.stable_target.as_ref()) else { return false };
    let Ok(setup) = setups::snapshot(app) else { return false };
    let Some(solidcraft_engine::doc::render_settings::RenderJob::CpuRaytrace { options, .. }) = &setup.job else { return false };
    (setup.optics.is_empty() || options.path.is_some())
        && !setup.optics.iter().any(|optical| &optical.target == target)
        && options.validate_surface_maps(setup.exposure_ev).is_ok()
}

fn surface_controls(app: &mut SolveApp, ui: &mut egui::Ui, view: &mut View, id: &str) {
    let picked = app.session.selection.iter().find_map(|selection| match selection {
        solidcraft_engine::Sel::Body { name } | solidcraft_engine::Sel::Face { body: name, .. } => Some(name.clone()),
        _ => None,
    });
    if !current_target(app, view) {
        let previous = view.target.clone();
        match refresh_targets(app, view) {
            Ok(()) => view.target = previous.filter(|target| view.targets.contains(target)),
            Err(error) => app.set_status(error, true),
        }
    }
    if picked != view.picked_target || view.target.is_none() {
        if let Some(name) = &picked {
            view.target = view.targets.iter().find(|target| target.name == *name).cloned();
        }
        view.picked_target = picked;
    }
    let target_row = ui_kit::row(ui, tr!(app, "render.stage_panels.target"), |ui| {
        let label = view.target.as_ref().map_or(tr!(app, "render.material_choose_body"), |target| target.name.as_str());
        let label = label.to_string();
        ui_kit::dropdown_menu(ui, "render_surface_target", &label, |ui| {
            for target in &view.targets {
                if ui_kit::list_picker(ui, &target.name, &target.name, view.target.as_ref() == Some(target)).clicked() {
                    view.target = Some(target.clone());
                    ui.close();
                }
            }
        })
    });
    crate::scenario::publish_target("render:surface:target", target_row.rect);
    if current_target(app, view)
        && let Some(profile) = view.target.as_ref().and_then(|t| view.profiles.get(&t.name)).cloned()
        && ui_kit::button(ui, format!("{} · {profile}", tr!(app, "render.library_surfaces")), ui_kit::Button::Normal).clicked()
    {
        if let Err(error) = choose(app, view, "physical_profiles", &profile) {
            app.set_status(error, true);
        }
        return;
    }
    ui_kit::row(ui, tr!(app, "render.stage_panels.plane"), |ui| {
        ui_kit::segmented(
            ui,
            &mut view.mapping_plane,
            &["xy", "yz", "zx"],
            ui_kit::Segments { compact: true, targets: &["render:surface:xy", "render:surface:yz", "render:surface:zx"], ..Default::default() },
        );
    });
    ui_kit::row(ui, tr!(app, "render.stage_panels.repeat"), |ui| {
        let repeat = ui_kit::number_field(ui, &mut view.mapping_scale, 0.001..=1000.0, 0.01, " ×");
        crate::scenario::publish_target("render:surface:repeat", repeat.rect);
    });
    ui_kit::row(ui, tr!(app, "render.stage_panels.grain_angle"), |ui| {
        let angle = ui_kit::number_field(ui, &mut view.mapping_angle_deg, -180.0..=180.0, 1.0, "°");
        crate::scenario::publish_target("render:surface:grain-angle", angle.rect);
    });
    let variants = SurfaceVariants::selected(view);
    let method = app.render_workspace.view.method;
    let target_ready = current_target(app, view);
    let restriction = variants.map_restriction(method);
    let maps = target_ready && restriction.is_none();
    let gpu = method == ImageMethod::GpuRaytrace;
    let cpu = method == ImageMethod::CpuRaytrace;
    let mut requested = None;
    ui.horizontal(|ui| {
        let uniform = ui_kit::button(ui, tr!(app, "render.stage_panels.use_uniform"), ui_kit::Button::Enabled(target_ready && variants.uniform));
        crate::scenario::publish_target("render:surface:use-uniform", uniform.rect);
        if uniform.clicked() {
            requested = Some(0);
        }
        let temporary = ui_kit::button(ui, tr!(app, "render.stage_panels.use_maps"), ui_kit::Button::Enabled(maps && gpu));
        crate::scenario::publish_target("render:surface:use-maps", temporary.rect);
        if temporary.clicked() {
            requested = Some(1);
        }
    });
    let can_bind = maps && (gpu || cpu_maps_supported(app, view));
    let save_error = if can_bind { patch(app).err() } else { None };
    let save = ui_kit::button(ui, tr!(app, "render.stage_panels.save_maps"), ui_kit::Button::Enabled(can_bind && save_error.is_none()));
    crate::scenario::publish_target("render:surface:save-maps", save.rect);
    if save.clicked() {
        requested = Some(2);
    }
    if let Some(reason) = restriction {
        ui_kit::text(ui, app.tr_by_id(reason), ui_kit::Text::Note("surface:gpu:reason"));
    } else if !target_ready {
        ui_kit::text(ui, tr!(app, "render.material_choose_body"), ui_kit::Text::Note("surface:target:reason"));
    } else if let Some(error) = save_error {
        ui_kit::text(ui, &error, ui_kit::Text::Note("surface:save:reason"));
    } else if cpu {
        ui_kit::text(ui, tr!(app, "render.cpu_maps_saved_help"), ui_kit::Text::Note("render.cpu_maps_saved_help"));
    }
    // A shot can be authored offline. Recheck the live host here since it can
    // finish starting after the catalog was loaded.
    if let Err(reason) = super::image_host(app, method) {
        ui_kit::text(ui, &reason, ui_kit::Text::Note("surface:host"));
    }
    let title = tr!(app, "render.library_status").to_string();
    ui_kit::section(ui, ("finish_methods", id), &title, false, |ui| {
        let approximate = tr!(app, "render.library_approximate");
        let unavailable = tr!(app, "render.library_short_blocked");
        let viewport = match app.session.render_viewport().map(|host| &host.availability) {
            Some(super::Availability::Available) if variants.uniform => approximate,
            Some(super::Availability::Unavailable { reason }) => reason.as_str(),
            _ => unavailable,
        };
        ui.label(format!("{} · {viewport}", tr!(app, "perf.viewport")));
        for (method, label) in [
            (ImageMethod::Raster, "render.method_raster"),
            (ImageMethod::CpuRaytrace, "render.method_cpu"),
            (ImageMethod::GpuRaytrace, "render.method_gpu"),
        ] {
            ui.small(app.tr_by_id(label));
            if let Err(reason) = super::image_host(app, method) {
                ui.label(format!("{unavailable} · {reason}"));
                continue;
            }
            ui.label(format!("{} · {}", tr!(app, "scale.uniform"), if variants.uniform { approximate } else { unavailable }));
            let maps = variants.map_restriction(method).map_or_else(|| tr!(app, "ui.workspace_available"), |key| app.tr_by_id(key));
            ui.label(format!("{} · {maps}", tr!(app, "render.appearance_editor.maps")));
        }
        ui.small(tr!(app, "render.library_check_maps"));
        ui.small(tr!(app, "render.base_opaque_only"));
    });
    if let (Some(mode), Some(target)) = (requested, view.target.clone()) {
        let result = (|| -> Result<(), String> {
            let label = view.details.as_ref().and_then(|d| d["resource"]["name"].as_str()).unwrap_or(id).to_string();
            let plane = ["xy", "yz", "zx"].get(view.mapping_plane).copied().unwrap_or("xy");
            let (plan, action) = if mode == 0 {
                (
                    view.details.clone().unwrap_or_default(),
                    review::Apply::Command {
                        id: "render.library.appearance.apply".into(),
                        params: json!({"id":id,"variant":"uniform_opaque","bodies":[target.name]}),
                    },
                )
            } else {
                let rotation_rad = view.mapping_angle_deg.to_radians();
                let surface = json!({"id":id,"body_index":target.ordinal,"body_name":target.name,"scale":view.mapping_scale,"plane":plane,"rotation_rad":rotation_rad});
                let plan = app.run("render.library.surface.prepare", surface.clone())?;
                let action = if mode == 2 {
                    let mut set = patch(app)?;
                    if (cpu || app.session.doc.render.setups.contains_key(&app.render_workspace.view.name))
                        && let Some(fields) = set.as_object_mut()
                    {
                        // Binding maps saves full visible numerical/job intent, but
                        // camera navigation remains an explicit shot-camera action.
                        fields.remove("camera");
                    }
                    review::Apply::Command {
                        id: "render.library.surface.bind".into(),
                        params: json!({"name":app.render_workspace.view.name,"set":set,"surface":surface,"replace":true}),
                    }
                } else {
                    review::Apply::Maps { id: id.into(), target, plane: plane.into(), scale: view.mapping_scale, rotation_rad }
                };
                (plan, action)
            };
            review::open(
                app,
                if mode == 0 {
                    "uniform"
                } else if mode == 2 {
                    "saved_maps"
                } else {
                    "maps"
                },
                label,
                plan,
                action,
            )
        })();
        if let Err(error) = result {
            app.set_status(error, true);
        }
    }
}

fn selected_looks<'a>(app: &mut SolveApp, looks: &'a mut DesignLooks) -> &'a [Value] {
    if looks.selection.as_ref() == Some(&app.session.selection) {
        return &looks.selected;
    }
    let targets: Vec<_> = app
        .session
        .selection
        .iter()
        .filter_map(|sel| match sel {
            Sel::Body { name } => Some(json!({"body":name})),
            Sel::Face { body, index, .. } => Some(json!({"body":body,"face":index})),
            Sel::Occurrence { path } => {
                path.last().and_then(|id| app.session.doc.occurrences.iter().find(|o| o.id == *id)).map(|o| json!({"component":o.component}))
            }
            _ => None,
        })
        .collect();
    looks.selected.clear();
    let mut complete = true;
    for target in targets {
        if let Ok(chain) = app.run("appearance.chain", json!({"target":target}))
            && let Some(steps) = chain["steps"].as_array()
        {
            if chain.get("active") == Some(&Value::Null) {
                continue; // An unpainted target is a successful, empty chain.
            }
            if let Some(active) = chain["active"].as_str()
                && let Some(step) = steps.iter().find(|s| s["step"] == active && s["look"].is_object())
            {
                looks.selected.push(step["look"].clone());
                continue;
            }
        }
        complete = false;
    }
    // Keep showing the successful targets, but retry a partial result on the next draw.
    looks.selection = complete.then(|| app.session.selection.clone());
    &looks.selected
}

fn category(entry: &Value) -> &'static str {
    let source = entry.get("resource").unwrap_or(entry);
    let label = source["category"].as_str().or_else(|| source["name"].as_str()).unwrap_or("").to_lowercase();
    if label.contains("wood") {
        "wood"
    } else if label.contains("paint") || label.contains("coating") {
        "paint"
    } else if label.contains("plastic") || label.contains("abs") || label.contains("rubber") || label.contains("polymer") {
        "plastic"
    } else if ["metal", "alumin", "steel", "iron", "brass", "copper", "titanium", "chrome"].iter().any(|word| label.contains(word)) {
        "metal"
    } else {
        "other"
    }
}

fn applicable(entry: &Value, selected: &[Value], used: &[Value]) -> bool {
    usage_for(entry, used).is_some()
        || user_count(entry) > 0
        || selected.iter().any(|look| {
            let same_category = category(entry) != "other" && category(entry) == category(look);
            same_category || tile_sphere(entry).kind == tile_sphere(look).kind
        })
}

fn browse_contents(app: &mut SolveApp, ui: &mut egui::Ui, stage_card: bool) {
    let mut view = std::mem::take(&mut app.render_workspace.view.library);
    refresh_if_needed(app, &mut view);
    let count = if stage_card && matches!(view.collection, 1 | 2) {
        view.entries.iter().filter(|entry| LOOK_KINDS.contains(&entry["library_kind"].as_str().unwrap_or("appearances"))).count()
    } else {
        view.total
    };
    let hint = tr!("render.search_appearances", count = &count.to_string());
    let query = if view.collection == 0 { &mut view.query } else { &mut view.collection_query };
    let search = ui_kit::search_field(ui, ui.scope_id().with("render_library_search"), query, &hint);
    crate::panel_runtime::register_content_focus(ui.ctx(), &search);
    query.truncate(query.char_indices().nth(128).map_or(query.len(), |(at, _)| at));
    crate::scenario::publish_target("render:library-search", search.rect);
    if search.changed() {
        view.offset = 0;
        view.loaded = false;
    }
    let labels = [
        tr!(app, "render.library_in_design").to_string(),
        tr!(app, "render.browser_library").to_string(),
        tr!(app, "render.library_recent").to_string(),
        "★".to_string(),
    ];
    let mut scope = match view.collection {
        3 => 0,
        0 => 1,
        2 => 2,
        _ => 3,
    };
    let scope_changed = ui_kit::segmented(
        ui,
        &mut scope,
        &labels.iter().map(String::as_str).collect::<Vec<_>>(),
        ui_kit::Segments {
            compact: true,
            proportional: true,
            workspace_accent: true,
            targets: &[
                "render:library-scope:in-design",
                "render:library-scope:library",
                "render:library-scope:recent",
                "render:library-scope:favorites",
            ],
            ..Default::default()
        },
    );
    if scope_changed {
        view.collection = [3, 0, 2, 1].get(scope).copied().unwrap_or(0);
        view.loaded = false;
        view.offset = 0;
        view.category.clear();
    }
    if search.changed() || scope_changed {
        refresh_if_needed(app, &mut view);
    }
    let mut entries: Vec<(String, String, Value)> = view
        .entries
        .iter()
        .map(|entry| {
            let appearance = view.collection == 3 || view.kind == "appearances";
            (
                entry["library_kind"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| if appearance { "appearances".into() } else { view.kind.clone() }),
                entry["catalog_identity"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| if appearance { appearance_id(entry) } else { entry["id"].as_str().unwrap_or("").to_string() }),
                entry.clone(),
            )
        })
        .collect();
    if stage_card {
        entries.retain(|(kind, _, _)| LOOK_KINDS.contains(&kind.as_str()));
    }
    egui::ScrollArea::horizontal().id_salt("render_library_chips").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(
        ui,
        |ui| {
            ui.horizontal(|ui| {
                for (id, label) in
                    [("", "ui.all"), ("metal", "render.category_metal"), ("plastic", "render.category_plastic"), ("paint", "render.category_paint")]
                {
                    if ui_kit::choice_chip(ui, &format!("render-library-{id}"), app.tr_by_id(label), view.category == id).clicked() {
                        view.category = id.into();
                    }
                }
            });
        },
    );
    let used = view.in_design(app).unwrap_or_default();
    let selected = selected_looks(app, &mut view.looks);
    let query = if view.collection == 0 { &view.query } else { &view.collection_query };
    entries.retain(|(_, _, entry)| {
        matches_entry(entry, query, "", &view.availability) && (view.category.is_empty() || category(entry) == view.category)
    });
    entries.sort_by_key(|(_, _, entry)| !applicable(entry, selected, &used));
    let applicable_count = entries.iter().take_while(|(_, _, entry)| applicable(entry, selected, &used)).count();
    let tips: Vec<_> = entries.iter().map(|(_, id, entry)| library_tip(app, id, entry, &used)).collect();
    let identities: Vec<_> = entries.iter().map(|(_, id, _)| format!("render:library:{id}")).collect();
    let layout = ui_kit::CatalogLayout::new(ui, "render:library:catalog", 0);
    let mut selected = None;
    let mut dragged = None;
    let body_top = ui.cursor().top();
    // Keep each catalog/collection's independent scroll position.
    let body_height = ui
        .push_id((&view.kind, view.collection), |ui| {
            layout.body(ui, |ui| {
                if entries.is_empty() {
                    ui_kit::text(ui, tr!(app, "render.library_empty"), ui_kit::Text::Note("render.library_empty"));
                }
                if view.layout == 0 {
                    let tiles: Vec<_> = entries
                        .iter()
                        .zip(&identities)
                        .zip(&tips)
                        .map(|(((kind, id, entry), identity), tip)| ui_kit::SphereTile {
                            id: identity,
                            name: entry["name"].as_str().unwrap_or(id),
                            sphere: tile_sphere(entry),
                            selected: view.kind == *kind && view.selected.as_ref() == Some(id),
                            users: usage_for(entry, &used).map_or_else(|| user_count(entry), user_count),
                            tip,
                            badge: Some(tile_badge(app, entry)),
                        })
                        .collect();
                    if applicable_count > 0 {
                        ui_kit::text(ui, tr!(app, "render.library_applicable"), ui_kit::Text::Inline);
                        (selected, dragged) = ui_kit::sphere_grid_drag(ui, tiles.get(..applicable_count).unwrap_or_default());
                    }
                    if applicable_count < tiles.len() {
                        if applicable_count > 0 {
                            ui_kit::text(ui, tr!(app, "render.library_other"), ui_kit::Text::Inline);
                        }
                        let (other, other_drag) = ui_kit::sphere_grid_drag(ui, tiles.get(applicable_count..).unwrap_or_default());
                        selected = selected.or(other.map(|i| i + applicable_count));
                        dragged = dragged.or(other_drag.map(|i| i + applicable_count));
                    }
                } else {
                    for (index, ((kind, id, entry), tip)) in entries.iter().zip(&tips).enumerate() {
                        if index == 0 && applicable_count > 0 {
                            ui_kit::text(ui, tr!(app, "render.library_applicable"), ui_kit::Text::Inline);
                        } else if index == applicable_count && applicable_count > 0 {
                            ui_kit::text(ui, tr!(app, "render.library_other"), ui_kit::Text::Inline);
                        }
                        let mut item = ui_kit::MenuItem::new(id, entry["name"].as_str().unwrap_or(id), "appearance");
                        item.highlighted = view.kind == *kind && view.selected.as_ref() == Some(id);
                        let r = item.search_row(
                            ui,
                            query,
                            &format!(
                                "{} / {}",
                                if kind == "appearances" { entry["category"].as_str().unwrap_or(tr!(app, "render.library_in_design")) } else { id },
                                if kind == "selene_appearances" {
                                    SurfaceVariants::read(entry).label(app)
                                } else {
                                    short_availability(app, entry.pointer("/projection/status").and_then(Value::as_str))
                                }
                            ),
                            None,
                        );
                        crate::scenario::publish_target(identities.get(index).map(String::as_str).unwrap_or("render:library:item"), r.rect);
                        if r.backing_on_hover_text(tip).clicked() {
                            selected = Some(index);
                        }
                    }
                }
                ui.min_size().y
            })
        })
        .inner;
    catalog_footer(&layout, ui, body_top, body_height, |ui| {
        if !stage_card {
            let menu = ui_kit::dropdown_menu(ui, "render_library_filters", tr!(app, "render.library_filters"), |ui| {
                if view.collection == 0 {
                    for &(kind, key) in KINDS {
                        let r = ui_kit::list_picker(ui, kind, app.tr_by_id(key), view.kind == kind);
                        crate::scenario::publish_target(&format!("render:library-kind:{kind}"), r.rect);
                        if r.clicked() {
                            switch_kind(&mut view, kind);
                            ui.close();
                        }
                    }
                    ui_kit::divider(ui, "render-library-availability");
                }
                for (id, key) in [
                    ("all", "render.library_all_states"),
                    ("usable", "render.library_usable"),
                    ("specification", "render.library_specs"),
                    ("blocked", "render.library_blocked"),
                ] {
                    if ui_kit::list_picker(ui, id, app.tr_by_id(key), view.availability == id).clicked() {
                        view.availability = id.into();
                        view.offset = 0;
                        view.loaded = false;
                        ui.close();
                    }
                }
            });
            crate::scenario::publish_target("render:library-category", menu.rect);
            if view.collection == 0 && view.kind != "appearances" {
                ui.horizontal(|ui| {
                    if ui_kit::button(ui, tr!(app, "render.library_previous"), ui_kit::Button::Enabled(view.offset > 0)).clicked() {
                        view.offset = view.offset.saturating_sub(48);
                        view.loaded = false;
                    }
                    if ui_kit::button(ui, tr!(app, "render.library_next"), ui_kit::Button::Enabled(view.next.is_some())).clicked() {
                        view.offset = view.next.unwrap_or(view.offset);
                        view.loaded = false;
                    }
                });
            }
        }
        for (index, drag) in [(selected, false), (dragged, true)] {
            if let Some((kind, id, entry)) = index.and_then(|index| entries.get(index)) {
                let result = if stage_card { choose_in_stage(app, &mut view, kind, id) } else { choose(app, &mut view, kind, id) }.and_then(|()| {
                    if !stage_card {
                        return Ok(());
                    }
                    if kind == "appearances" {
                        if entry["available"] == false {
                            return Err(tr!(app, "render.library_blocked").to_string());
                        }
                        let params = if let Some(id) = entry["id"].as_str() { json!({"appearance":id}) } else { preview_parameters(entry) };
                        return super::assign::tile(app, params, drag);
                    }
                    if kind == "selene_appearances" && !drag {
                        if !SurfaceVariants::selected(&view).uniform {
                            return Err(tr!(app, "render.library_short_blocked").to_string());
                        }
                        let bodies: Vec<_> = app
                            .session
                            .selected_items()
                            .unwrap_or_default()
                            .into_iter()
                            .filter_map(|selection| match selection {
                                solidcraft_engine::Sel::Body { name } => Some(name),
                                _ => None,
                            })
                            .collect();
                        if !bodies.is_empty() {
                            return review::open(
                                app,
                                "uniform",
                                entry["name"].as_str().unwrap_or(id).into(),
                                view.details.clone().unwrap_or_default(),
                                review::Apply::Command {
                                    id: "render.library.appearance.apply".into(),
                                    params: json!({"id":id,"variant":"uniform_opaque","bodies":bodies}),
                                },
                            );
                        }
                        if app.session.has_selection() {
                            return Err(tr!(app, "render.material_choose_body").to_string());
                        }
                    }
                    Ok(())
                });
                if let Err(error) = result {
                    app.set_status(error, true);
                }
            }
        }
        if stage_card {
            ui_kit::catalog_footer_with_tip(ui, tr!(app, "render.stage_layout.appearance_note"), tr!(app, "render.assign_help"));
            if view.kind == "materials" {
                ui_kit::text(ui, tr!(app, "render.library_specification_only"), ui_kit::Text::Note("appearance:reference:reason"));
            }
        } else {
            ui_kit::text(ui, tr!(app, "render.library_inspect_only"), ui_kit::Text::Note("render.library_inspect_only"));
        }
    });
    restore_view(app, view);
}

pub(super) fn selected_kind(app: &SolveApp, kind: &str) -> bool {
    let view = &app.render_workspace.view.library;
    view.kind == kind && view.selected.is_some()
}

pub(super) fn inspect_kinds(app: &mut SolveApp, ui: &mut egui::Ui, kinds: &[&str]) {
    if kinds.contains(&app.render_workspace.view.library.kind.as_str())
        || (kinds.contains(&"surfaces") && app.render_workspace.view.library.kind == "appearances")
    {
        inspect(app, ui);
    } else {
        ui_kit::text(ui, tr!(app, "render.library_select_hint"), ui_kit::Text::Note("render.library_select_hint"));
    }
}

/// Interactive command activation can review the specification selected by S5.
pub(super) fn review_selected_quality(app: &mut SolveApp) -> Result<(), String> {
    let id = app.render_workspace.view.library.selected.clone().filter(|_| app.render_workspace.view.library.kind == "quality");
    if let Some(id) = id {
        super::review_resource(app, "render.quality.prepare", &id)?;
    }
    Ok(())
}

pub(super) fn review_open(app: &SolveApp) -> bool {
    let view = &app.render_workspace.view.library;
    view.review.is_some() || view.removal.is_some()
}
pub(super) fn inspect(app: &mut SolveApp, ui: &mut egui::Ui) {
    let mut view = std::mem::take(&mut app.render_workspace.view.library);
    if let Some(id) = view.selected.clone() {
        ui.strong(view.details.as_ref().and_then(|d| d["resource"]["name"].as_str()).unwrap_or(&id));
        if view.kind != "appearances" {
            ui.small(&id);
        }
        // Native composition is an actionable review, not a long specification
        // reader: keep Resolve/consent/Apply ahead of ancillary resource metadata.
        let native_composition = view.kind == "native_scenes";
        if native_composition {
            super::inspector::scene_resource(app, ui, &id);
        }
        let key = (view.kind.clone(), id.clone());
        let favorite = app.preferences.render_library_favorites.contains(&key);
        if ui_kit::button(
            ui,
            if favorite { tr!(app, "render.library_unfavorite") } else { tr!(app, "render.library_favorite") },
            ui_kit::Button::Enabled(favorite || app.preferences.render_library_favorites.len() < 256),
        )
        .clicked()
        {
            if favorite {
                app.preferences.render_library_favorites.remove(&key);
            } else {
                app.preferences.render_library_favorites.insert(key);
            }
            view.loaded = false;
        }
        if let Some(detail) = &view.details {
            ui.small(format!("{}: {}", tr!(app, "render.library_status"), availability_label(app, detail["projection"]["status"].as_str())));
            if let Some(description) = detail["resource"]["description"].as_str() {
                ui.label(description);
            }
            if let Some(family) = detail["resource"]["family"].as_str() {
                ui.small(family);
            }
            if let Some(omitted) = detail["projection"]["omitted"].as_array() {
                for item in omitted {
                    ui.small(format!("{}: {}", tr!(app, "render.library_omitted"), item.as_str().unwrap_or(tr!("render.property_unknown"))));
                }
            }
        }
        if view.kind == "hdr" || (view.kind == "surfaces" && SurfaceVariants::selected(&view).has_maps()) {
            source_preview(app, ui, &mut view, &id);
        }
        if !native_composition {
            resource_controls(app, ui, &mut view, &id);
        }
        if let Some(detail) = &view.details {
            let title = tr!(app, "render.library_details").to_string();
            ui_kit::section(ui, ("render_library_detail", &id), &title, false, |ui| {
                let text = serde_json::to_string_pretty(detail).unwrap_or_default();
                if ui_kit::button(ui, tr!(app, "render.copy_request"), ui_kit::Button::Normal).clicked() {
                    ui.ctx().copy_text(text.clone());
                }
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    ui.monospace(text);
                });
            });
        }
    } else {
        ui_kit::text(ui, tr!(app, "render.library_select_hint"), ui_kit::Text::Note("render.library_select_hint"));
    }
    restore_view(app, view);
}
fn source_preview(app: &mut SolveApp, ui: &mut egui::Ui, view: &mut View, id: &str) {
    if view.preview.as_ref().is_none_or(|preview| preview.id != id) && view.preview_error.is_none() {
        view.preview = None;
        let result = (|| -> Result<SourcePreview, String> {
            let reply = app.run("render.library.preview", json!({"id":id}))?;
            let bytes: Vec<u8> = serde_json::from_value(reply["bytes"].clone()).map_err(|e| e.to_string())?;
            if bytes.len() > 2 * 1024 * 1024 {
                return Err(tr!("render.error_source_preview").into());
            }
            let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(1024);
            limits.max_image_height = Some(1024);
            limits.max_alloc = Some(16 * 1024 * 1024);
            reader.limits(limits);
            let pixels = reader.decode().map_err(|e| e.to_string())?.to_rgba8();
            let size = [pixels.width() as usize, pixels.height() as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_raw());
            Ok(SourcePreview {
                id: id.into(),
                sha256: reply["sha256"].as_str().unwrap_or("").into(),
                texture: ui.ctx().load_texture(format!("source-map-{id}"), image, egui::TextureOptions::LINEAR),
            })
        })();
        match result {
            Ok(preview) => view.preview = Some(preview),
            Err(e) => view.preview_error = Some(e),
        }
    }
    if let Some(preview) = &view.preview {
        let height = if view.kind == "hdr" { 128.0 } else { 64.0 };
        ui.add(egui::Image::new(&preview.texture).max_size(egui::vec2(ui.available_width(), height)).shrink_to_fit());
    }
    if let Some(error) = &view.preview_error {
        ui.small(error);
    }
}
#[cfg(test)]
pub(super) fn controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    stage_controls(app, ui);
    saved_surface_controls(app, ui);
    let title = tr!(app, "render.library_title").to_string();
    ui_kit::section(ui, "render_resource_library", &title, false, |ui| {
        browse_contents(app, ui, false);
        inspect(app, ui);
    });
}

fn resource_controls(app: &mut SolveApp, ui: &mut egui::Ui, view: &mut View, id: &str) {
    let Some(detail) = view.details.clone() else { return };
    let source = &detail["resource"];
    if let Some(description) = source["description"].as_str().or_else(|| source["purpose"].as_str()) {
        ui.small(description);
    }
    let mut linked_profile = None;
    if let Some(specifications) = detail["physical_references"]["specifications"].as_array() {
        let title = tr!(app, "render.physical_associations").to_string();
        ui_kit::section(ui, ("physical_associations", id), &title, false, |ui| {
            ui_kit::text(ui, tr!(app, "render.physical_separate"), ui_kit::Text::Note("render.physical_separate"));
            for spec in specifications {
                ui.label(format!("{}: {}", spec["catalog_id"].as_str().unwrap_or(""), spec["physical_role"].as_str().unwrap_or("")));
                ui.small(spec["reason"].as_str().unwrap_or(""));
                if let Some(references) = spec["references"].as_array() {
                    for reference in references {
                        ui.label(format!("{} - {}", reference["profile_id"].as_str().unwrap_or(""), reference["relation"].as_str().unwrap_or("")));
                    }
                }
            }
            if let Some(profiles) = detail["physical_references"]["candidate_profiles"].as_array() {
                if profiles.is_empty() {
                    ui_kit::text(ui, tr!(app, "render.physical_unknown"), ui_kit::Text::Note("render.physical_unknown"));
                }
                for profile in profiles {
                    let profile_id = profile["id"].as_str().unwrap_or("");
                    if ui_kit::button(ui, profile["name"].as_str().unwrap_or(profile_id), ui_kit::Button::Normal).clicked() {
                        linked_profile = Some(profile_id.to_string());
                    }
                }
            }
        });
    }
    if let Some(profile_id) = linked_profile {
        if let Err(error) = choose(app, view, "physical_profiles", &profile_id) {
            app.set_status(error, true);
        }
        // The next frame uses the newly captured resource. Do not combine the
        // previous surface's detail with the newly selected physical profile.
        return;
    }
    if view.kind != "appearances" {
        ui_kit::text(ui, tr!(app, "render.library_authored_help"), ui_kit::Text::Note("render.library_authored_help"));
    }
    match view.kind.as_str() {
        "appearances" => {
            if let Some(note) = source["preview_note"].as_str() {
                ui.small(note);
            }
            if source["available"] == false
                || (source["finish"]["kind"] == "opacity_preview" && app.render_workspace.view.method != ImageMethod::Raster)
            {
                ui_kit::text(ui, tr!(app, "render.base_opaque_only"), ui_kit::Text::Note("finish:optics"));
            } else if let Err(reason) = super::image_host(app, app.render_workspace.view.method) {
                ui_kit::text(ui, &reason, ui_kit::Text::Note("finish:host"));
            } else if matches!(source["finish"]["kind"].as_str(), Some("flat_color" | "opacity_preview")) {
                ui.small(format!("{} · {}", tr!(app, "render.library_approximate"), tr!(app, "render.inspector_opaque_help")));
            }
            target_controls(app, ui, view);
            if ui_kit::button(
                ui,
                tr!(app, "render.library_apply_appearance"),
                ui_kit::Button::Enabled(current_target(app, view) && source["available"] != false),
            )
            .clicked()
                && let Some(target) = &view.target
            {
                let params = if let Some(preset) = source["id"].as_str() {
                    json!({"bodies":[target.name],"appearance":preset})
                } else {
                    json!({"bodies":[target.name],"name":source["name"],"color":source["color"],"opacity":source["opacity"],"pbr":source["pbr"],"emissive":source["emissive"]})
                };
                match app.run("appearance.assign", params) {
                    Ok(_) => {
                        view.target_revision = None;
                        view.loaded = false;
                        app.set_status(tr!(app, "render.library_applied").to_string(), false);
                    }
                    Err(error) => app.set_status(error, true),
                }
            }
        }
        "native_scenes" => super::inspector::scene_resource(app, ui, id),
        "quality" => super::inspector::quality_resource(app, ui, id),
        "physical_profiles" => physical_controls(app, ui, view, id, &detail),
        "surfaces" | "selene_appearances" => surface_controls(app, ui, view, id),
        "hdr" | "rigs" => {
            let reason = selected_light_reason(app, view);
            if let Some(reason) = &reason {
                ui_kit::text(ui, reason, ui_kit::Text::Note("render:light:reason"));
            }
            if ui_kit::button(ui, tr!(app, "render.stage_panels.apply"), ui_kit::Button::Enabled(reason.is_none())).clicked()
                && let Err(error) = review::light(app, view, id)
            {
                app.set_status(error, true);
            }
        }
        _ => {
            ui.colored_label(Tokens::get().warning, tr!(app, "render.library_specification_only"));
        }
    }
}

#[cfg(test)]
pub(super) fn saved_surface_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let title = tr!(app, "render.saved_surfaces").to_string();
    ui_kit::section(ui, "render_saved_surfaces", &title, false, |ui| saved_surface_content(app, ui, None));
}

pub(super) fn saved_surface_target_controls(
    app: &mut SolveApp,
    ui: &mut egui::Ui,
    target: Option<&solidcraft_engine::doc::render_surface::RenderBodyTarget>,
) {
    if let Some(target) = target {
        saved_surface_content(app, ui, Some(target));
    }
}

fn saved_surface_content(app: &mut SolveApp, ui: &mut egui::Ui, target: Option<&solidcraft_engine::doc::render_surface::RenderBodyTarget>) {
    let bindings = app.render_workspace.view.draft.surfaces.clone();
    if !bindings.iter().any(|b| target.is_none_or(|t| t == &b.target)) {
        return;
    }
    {
        ui_kit::text(ui, tr!(app, "render.saved_surfaces_help"), ui_kit::Text::Note("render.saved_surfaces_help"));
        if !app.render_workspace.view.materials.bindings.is_empty() {
            ui_kit::text(ui, tr!(app, "render.saved_maps_runtime_conflict"), ui_kit::Text::Note("render.saved_maps_runtime_conflict"));
        }
        for (index, binding) in bindings.iter().enumerate().filter(|(_, b)| target.is_none_or(|t| t == &b.target)) {
            let source = match &binding.source {
                solidcraft_engine::doc::render_surface::SurfaceSource::Builtin(source) => source.id.as_str(),
                solidcraft_engine::doc::render_surface::SurfaceSource::Embedded(_) => tr!(app, "render.surface_import.embedded"),
            };
            ui.label(format!("{} - {} ({}): {:?}", source, binding.target.definition, binding.target.feature, binding.target.occurrence_path));
            if ui_kit::button(ui, tr!(app, "render.inspector_replace"), ui_kit::Button::Normal).clicked() {
                open_category(app, "surfaces");
            }
            let response = ui_kit::button(ui, tr!(app, "render.saved_surface_remove"), ui_kit::Button::Normal);
            crate::scenario::publish_handle(&format!("render:saved-surface-remove:{index}"), response.rect.center());
            if response.clicked() {
                let name = app.render_workspace.view.name.clone();
                // Remove from the saved authority without attempting to save an
                // incompatible draft (for example a deliberate CPU method change).
                match app.run("render.library.surface.unbind", json!({"name":name,"target":binding.target})) {
                    Ok(_) => setups::load(app),
                    Err(e) => app.set_status(e, true),
                }
            }
        }
    }
}

#[cfg(test)]
pub(super) fn stage_controls(app: &mut SolveApp, ui: &mut egui::Ui) {
    let title = tr!(app, "render.passive_stage").to_string();
    ui_kit::section(ui, "render_passive_stage", &title, false, |ui| stage_content(app, ui));
}
#[cfg(test)]
pub(super) fn stage_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    ui_kit::text(ui, tr!(app, "render.passive_stage_help"), ui_kit::Text::Note("render.passive_stage_help"));
    let stage = &app.render_workspace.view.draft.stage;
    ui.label(format!("{}: {}", tr!(app, "render.stage_panel_count"), stage.len()));
    let empty = stage.is_empty();
    let candidate = patch(app);
    if ui_kit::button(
        ui,
        tr!(app, "render.add_ground"),
        ui_kit::Button::Enabled(empty && candidate.is_ok() && app.render_workspace.view.method != ImageMethod::Raster),
    )
    .clicked()
        && let Ok(set) = candidate
    {
        let name = app.render_workspace.view.name.clone();
        review::command(app, "render.stage.ground", json!({"name":name,"set":set,"replace_stage":true}));
    }
    let clear = ui_kit::button(ui, tr!(app, "render.clear_stage"), ui_kit::Button::Enabled(!empty && patch(app).is_ok()));
    crate::scenario::publish_target("render:stage-clear", clear.rect);
    if clear.clicked() {
        let name = app.render_workspace.view.name.clone();
        match patch(app) {
            Ok(set) => review::remove(app, "render.stage.clear", json!({"name":name,"set":set})),
            Err(error) => app.set_status(error, true),
        }
    }
}

fn physical_controls(app: &mut SolveApp, ui: &mut egui::Ui, view: &mut View, id: &str, detail: &Value) {
    ui_kit::text(ui, tr!(app, "render.physical_separate"), ui_kit::Text::Note("render.physical_separate"));
    if let Some(candidates) = detail["projection"]["candidate_surfaces"].as_array()
        && !candidates.is_empty()
    {
        ui.small(tr!(app, "render.library_surfaces"));
        for surface in candidates {
            if let Some(key) = surface["id"].as_str()
                && ui_kit::button(ui, surface["name"].as_str().unwrap_or(key), ui_kit::Button::Normal).clicked()
            {
                if let Err(error) = choose(app, view, "surfaces", key) {
                    app.set_status(error, true);
                }
                return;
            }
        }
    }
    let resource = &detail["resource"];
    ui.strong(resource["designation"].as_str().unwrap_or(id));
    ui.small(resource["reference_state"].as_str().unwrap_or(""));
    if let Some(properties) = resource["properties"].as_array() {
        for (index, property) in properties.iter().enumerate() {
            let name = property["quantity"].as_str().unwrap_or(tr!("render.property_fallback"));
            let title = format!("{}: {} {}", name, property["value"], property["unit"].as_str().unwrap_or(""));
            ui_kit::section(ui, ("physical_property", id, index), &title, false, |ui| {
                ui.small(tr!(
                    "render.property_source",
                    id = property["source_id"].as_str().unwrap_or(""),
                    locator = property["source_locator"].as_str().unwrap_or("")
                ));
                ui.small(tr!("render.property_qualifier", value = property["qualifier"].as_str().unwrap_or(tr!("render.property_unknown"))));
                ui.small(tr!("render.property_conditions", value = &property["conditions"].to_string()));
                ui.small(tr!("render.property_uncertainty", value = &property["uncertainty"].to_string()));
                ui.small(property["note"].as_str().unwrap_or(""));
            });
        }
    }
    if let Some(omissions) = detail["native_projection"]["not_projected"].as_array() {
        let title = tr!(app, "render.physical_omissions").to_string();
        ui_kit::section(ui, ("physical_omissions", id), &title, false, |ui| {
            for item in omissions {
                ui.small(format!("{}: {}", item["quantity"].as_str().unwrap_or(""), item["reason"].as_str().unwrap_or("")));
            }
        });
    }
    if let Some(sources) = detail["sources"].as_array() {
        for source in sources {
            if let Some(url) = source["url"].as_str() {
                ui.hyperlink_to(source["title"].as_str().unwrap_or(url), url);
            }
        }
    }
    ui.label(tr!(app, "render.physical_material_name"));
    let name = ui_kit::bounded_cell_editor(ui, ui.scope_id().with("physical_reference_name"), &mut view.physical_name, "", false, 128);
    crate::panel_runtime::register_content_focus(ui.ctx(), &name);
    if ui_kit::button(ui, tr!(app, "render.stage_panels.prepare_plan"), ui_kit::Button::Normal).clicked() {
        let result =
            app.run("render.library.physical.prepare", json!({"id":id,"name":view.physical_name,"acknowledge_reference":true})).and_then(|plan| {
                review::open(app, "physical", resource["designation"].as_str().unwrap_or(id).into(), plan.clone(), review::Apply::Physical(plan))
            });
        if let Err(error) = result {
            app.set_status(error, true);
        }
    }
}

fn short_availability<'a>(app: &'a SolveApp, status: Option<&str>) -> &'a str {
    app.tr_by_id(match status {
        Some("native_appearance") => "render.library_appearance_available",
        Some("native_composition") => "render.library_short_native",
        Some("implemented_pending_batch_validation") => "render.library_short_projection",
        Some("blocked") => "render.library_short_blocked",
        Some("specification_only") => "render.library_short_specification",
        _ => "render.library_short_reference",
    })
}

fn tile_badge<'a>(app: &'a SolveApp, entry: &Value) -> &'a str {
    if entry["library_kind"] == "selene_appearances" {
        return SurfaceVariants::read(entry).label(app);
    }
    app.tr_by_id(match entry.pointer("/projection/status").and_then(Value::as_str) {
        Some("native_appearance" | "native_composition") => "render.stage_panels.badge_native",
        Some("implemented_pending_batch_validation") => "render.stage_panels.badge_projection",
        Some("blocked") => "render.stage_panels.badge_blocked",
        Some("specification_only") => "render.stage_panels.badge_specification",
        None if entry["library_kind"] == "appearances" && entry["available"] != false => "render.stage_panels.badge_native",
        _ => "render.stage_panels.badge_reference",
    })
}

fn availability_label<'a>(app: &'a SolveApp, status: Option<&str>) -> &'a str {
    app.tr_by_id(match status {
        Some("native_appearance") => "render.library_appearance_available",
        Some("native_composition") => "render.availability_native",
        Some("implemented_pending_batch_validation") => "render.availability_projection",
        Some("blocked") => "render.library_blocked",
        Some("specification_only") => "render.library_specs",
        _ => "render.availability_reference",
    })
}

/// Focus the existing library card from the viewport Appearance menu.
pub(super) fn focus_library(app: &mut SolveApp) {
    app.render_workspace.view.library_focus_pending = true;
    let _ = app.run("view.render_stage", json!({"stage":"look"}));
    let view = &mut app.render_workspace.view.library;
    view.collection = 0;
    view.look_tab = 0;
    switch_kind(view, "appearances");
}

/// A command changed the favourites: the Render library of every open design lists them again.
pub(crate) fn favorites_changed(app: &mut SolveApp) {
    for view in crate::documents::render_views(app) {
        view.library.loaded = false;
    }
}

pub(super) fn poll_import(app: &mut SolveApp, ctx: &egui::Context) {
    surface_import::poll(app, ctx);
}

pub(super) fn reveal_import(app: &mut SolveApp) {
    app.render_workspace.view.library.imported.reveal = true;
}

#[cfg(test)]
mod studio_browser_tests {
    use super::*;
    use crate::scenario::Harness;

    fn image_import_fixture() -> (Harness, View) {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":10,"height":5,"body_name":"Board"})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
        h.app.render_workspace.view.name = "Imported wood".into();
        let path = h.dir.join("original-wood.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([180, 110, 60, 255])).save(&path).unwrap();
        let mut view = std::mem::take(&mut h.app.render_workspace.view.library);
        refresh_targets(&mut h.app, &mut view).unwrap();
        view.target = view.targets.first().cloned();
        view.mapping_plane = 1;
        view.mapping_angle_deg = 90.0;
        view.imported.path = path.to_string_lossy().into_owned();
        view.imported.author = "Original test author".into();
        view.imported.source = "Original synthetic fixture".into();
        view.imported.license = "CC0-1.0".into();
        view.imported.repeat_mm = [20.0, 40.0];
        (h, view)
    }

    fn prepared_image_import(h: &mut Harness, view: View) -> surface_import::Pending {
        let request = surface_import::request(&mut h.app, &view).unwrap();
        let prepared = h.app.session.scratch().compute_commands(&[("render.surface.import".into(), request)], None).unwrap();
        h.app.render_workspace.view.library = view;
        let (sender, receiver) = std::sync::mpsc::channel();
        assert!(sender.send(Ok(prepared)).is_ok());
        surface_import::Pending {
            result: Arc::new(std::sync::Mutex::new(receiver)),
            document: Arc::downgrade(&h.app.session.doc),
            revision: h.app.session.revision,
            shot: h.app.render_workspace.view.name.clone(),
            method: h.app.render_workspace.view.method,
            snapshot: patch(&h.app).unwrap(),
        }
    }

    fn click_mode(h: &mut crate::scenario::Harness, action: &str) {
        let panel = super::super::test_panel(&h.app, "render-library").unwrap();
        let rect = panel.actions.iter().find(|(id, _)| id.0 == action).unwrap().1;
        let at = crate::panel_runtime::egui_rect(rect).center();
        h.step(&json!({"click":[at.x, at.y]})).unwrap();
    }

    #[test]
    fn image_import_controls_keep_physical_grain_and_adopt_without_reading_source_again() {
        let (mut h, view) = image_import_fixture();
        let request = surface_import::request(&mut h.app, &view).unwrap();
        let frame: solidcraft_engine::render::job::textures::PlanarFrame = serde_json::from_value(request["frame"].clone()).unwrap();
        assert!((frame.u[2] - 20.0).abs() < 1e-10 && frame.u[1].abs() < 1e-10);
        assert!((frame.v[1] + 40.0).abs() < 1e-10 && frame.v[2].abs() < 1e-10);
        assert_eq!(request["provenance"]["author"], "Original test author");
        assert_eq!(request["provenance"]["source"], "Original synthetic fixture");
        let before = h.app.session.doc.to_json();
        let physical = (h.app.session.doc.features.clone(), h.app.session.doc.materials.clone());
        let undo = h.app.session.undo.len();
        let pending = prepared_image_import(&mut h, view);
        std::fs::remove_file(h.dir.join("original-wood.png")).unwrap();
        h.app.render_workspace.view.library.imported.pending = Some(pending);
        poll_import(&mut h.app, &crate::fonts::test_context());
        assert!(h.app.render_workspace.view.library.imported.pending.is_none());
        assert_eq!(h.app.session.doc.render.texture_resources.len(), 1);
        assert_eq!(h.app.session.doc.render.setups["Imported wood"].surfaces.len(), 1);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert_eq!((h.app.session.doc.features.clone(), h.app.session.doc.materials.clone()), physical);
        assert!(!h.app.session.doc.to_json().contains("original-wood.png"));
        assert_eq!(h.app.render_workspace.view.draft.surfaces.len(), 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
    }

    #[test]
    fn image_import_completion_cannot_replace_a_changed_document_shot_method_or_draft() {
        for change in ["document", "shot", "method", "draft"] {
            let (mut h, view) = image_import_fixture();
            let pending = prepared_image_import(&mut h, view);
            h.app.render_workspace.view.library.imported.pending = Some(pending);
            match change {
                "document" => {
                    h.app.run("appearance.assign", json!({"bodies":["Board"],"color":"#208040"})).unwrap();
                }
                "shot" => h.app.render_workspace.view.name = "Other shot".into(),
                "method" => h.app.render_workspace.view.method = ImageMethod::Raster,
                _ => h.app.render_workspace.view.draft.width = 96,
            }
            let before = h.app.session.doc.clone();
            poll_import(&mut h.app, &crate::fonts::test_context());
            assert!(Arc::ptr_eq(&before, &h.app.session.doc), "{change}");
            assert!(h.app.render_workspace.view.library.imported.pending.is_none());
            assert!(h.app.session.doc.render.texture_resources.is_empty());
        }
    }

    #[test]
    fn image_picker_cancellation_and_late_answers_keep_the_current_selection() {
        use crate::picker_test_support::{Slot, open};
        for change in ["cancel", "document", "shot", "method", "input"] {
            let mut h = Harness::new();
            h.app.render_workspace.view.library.imported.path = "original.png".into();
            let slot: Slot = Default::default();
            open(&mut h.app, &slot);
            surface_import::pick(&mut h.app, "original.png".into());
            match change {
                "document" => {
                    h.app.session.execute("file.new", &json!({})).unwrap();
                }
                "shot" => h.app.render_workspace.view.name = "Other shot".into(),
                "method" => h.app.render_workspace.view.method = ImageMethod::CpuRaytrace,
                "input" => h.app.render_workspace.view.library.imported.path = "newer.png".into(),
                _ => {}
            }
            let before = h.app.render_workspace.view.library.imported.path.clone();
            let document = h.app.session.doc.clone();
            *slot.borrow_mut() = Some(if change == "cancel" { None } else { Some("never-opened-late.png".into()) });
            crate::file_picker::tick(&mut h.app, &crate::fonts::test_context());
            assert_eq!(h.app.render_workspace.view.library.imported.path, before, "{change}");
            assert!(Arc::ptr_eq(&document, &h.app.session.doc));
        }
    }

    #[test]
    fn starting_image_import_reveals_file_controls_without_changing_the_design() {
        let (mut h, view) = image_import_fixture();
        h.app.render_workspace.view.library = view;
        h.call("ui.resize", json!({"width":1440,"height":1800}));
        let before = h.app.session.doc.to_json();
        h.app.start("render.surface.import");
        h.frames(3);
        assert!(crate::scenario::rect_of("render:surface-import:choose").is_some());
        assert!(crate::scenario::rect_of("render:surface-import:save").is_some());
        assert_eq!(h.app.session.doc.to_json(), before);
        assert!(!h.app.file_picker_busy());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cpu_path_surface_pointer_save_accepts_an_unrelated_glass_target_and_preserves_targeted_aging_without_paint_writes() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1440,"height":3000}));
        h.app.preferences.render_legacy_image_defaults = false;
        for (name, corner) in [("Glass", [0, 0, 0]), ("Panel", [20, 0, 0])] {
            h.app.run("solid.box", json!({"body_name":name,"length":10,"width":10,"height":5,"corner":corner,"operation":"new"})).unwrap();
        }
        let targets = materials::read_targets(&mut h.app).unwrap();
        let glass = targets.iter().find(|target| target.name == "Glass").unwrap().clone();
        let panel = targets.iter().find(|target| target.name == "Panel").unwrap().clone();
        h.app
            .run(
                "render.settings.set",
                json!({"name":"Studio","set":{"width":8,"height":8,"job":{"method":"cpu_raytrace","options":{
                    "progressive":{"samples_per_pixel":4,"seed":9},"path":{"max_depth":4},
                    "aging":[{"kind":"dust","target":panel.stable_target}]
                }}}}),
            )
            .unwrap();
        h.app
            .run(
                "render.optics.bind",
                json!({"name":"Studio","body_index":glass.ordinal,"body_name":glass.name,"expected_revision":h.app.session.revision,
            "optics":{"ior":1.5,"boundary":"closed_mesh"}}),
            )
            .unwrap();
        h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body{name:"Glass".into()}]})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.app.render_workspace.view.live_paused = true;
        let before = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        let camera = before.render.setups["Studio"].camera;
        // Surface source controls live in the explicit Surfaces/References
        // catalog mode; merely changing a captured resource does not navigate UI.
        h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
        h.frames(3);
        click_mode(&mut h, "references");
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.library.look_tab, 1);
        let mut view = std::mem::take(&mut h.app.render_workspace.view.library);
        choose(&mut h.app, &mut view, "surfaces", "SURF-001").unwrap();
        refresh_targets(&mut h.app, &mut view).unwrap();
        view.target = view.targets.iter().find(|target| target.name == "Glass").cloned();
        assert!(view.target.as_ref().unwrap().stable_target.is_some());
        assert!(!cpu_maps_supported(&h.app, &view), "a map cannot share the Glass target");
        h.app.render_workspace.view.library = view;
        h.frames(4);
        h.step(&json!({"click":{"handle":"render:surface:save-maps"}})).unwrap();
        assert!(h.app.render_workspace.view.library.review.is_none(), "the actual same-target button stays disabled");
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        let model = h.app.session.model.state();
        h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body{name:"Panel".into()}]})).unwrap();
        let selected = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        assert_eq!(selected, (history.0 + 1, history.1, history.2), "explicit selection advances only the transient display revision");
        assert_eq!(h.app.session.selection, vec![solidcraft_engine::Sel::Body { name: "Panel".into() }]);
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert!(Arc::ptr_eq(&model, &h.app.session.model.state()));
        h.frames(4);
        assert!(cpu_maps_supported(&h.app, &h.app.render_workspace.view.library));
        assert!(Arc::ptr_eq(&before, &h.app.session.doc), "selection, hydration and repeated paint cannot save a binding");
        assert!(Arc::ptr_eq(&model, &h.app.session.model.state()), "target hydration and repeated paint cannot replace geometry");
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), selected);
        h.frames(4);
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert!(Arc::ptr_eq(&model, &h.app.session.model.state()));
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), selected);
        assert!(h.app.render_workspace.view.job.is_none());
        // The catalogue is below Scene in the same column. Give its footer room
        // for the source preview and mapping controls before pressing Save.
        h.call("ui.resize", json!({"width":1600,"height":1800}));
        h.frames(3);
        let footer = crate::scenario::rect_of("render:surface:catalog:footer").unwrap();
        h.frame_with(vec![
            egui::Event::PointerMoved(footer.center()),
            egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -1000.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            },
        ]);
        h.frames(12);
        h.step(&json!({"move":{"handle":"render:surface:save-maps"}})).unwrap();
        h.step(&json!({"click":{"handle":"render:surface:save-maps"}})).unwrap();
        assert!(h.app.render_workspace.view.library.review.is_some(), "the actual different-target button opens review: {:?}", h.app.status);
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        assert_eq!(h.app.session.undo.len(), history.1 + 1);
        let saved = h.app.session.doc.clone();
        let setup = &saved.render.setups["Studio"];
        assert_eq!(setup.surfaces.len(), 1);
        assert_eq!(setup.surfaces.iter().next().unwrap().target, panel.stable_target.unwrap());
        assert_eq!(setup.optics, before.render.setups["Studio"].optics);
        assert_eq!(setup.job, before.render.setups["Studio"].job, "targeted aging and all visible numerical intent survive map binding");
        assert_eq!(setup.camera, camera, "map editing cannot silently save viewport navigation");
        assert_eq!(saved.features, before.features);
        assert_eq!(saved.materials, before.materials);
        assert_eq!(saved.appearances, before.appearances);
        assert!(h.app.render_workspace.view.job.is_none());
        assert_eq!(solidcraft_engine::doc::Document::from_json(&saved.to_json()).unwrap(), *saved);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, before);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, saved);
    }
    fn library_camera_fixture(method: ImageMethod, saved: bool) -> Harness {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1440,"height":3000}));
        h.app.run("solid.box", json!({"length":20,"width":15,"height":10,"body_name":"Sample"})).unwrap();
        h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body{name:"Sample".into()}]})).unwrap();
        let camera = solidcraft_viewport::Camera {
            distance: 73.0,
            target: cad_values::Vec3::new(10.0, 7.5, 5.0),
            yaw: 0.3,
            pitch: -0.2,
            ..Default::default()
        };
        if saved {
            let job = match method {
                ImageMethod::CpuRaytrace => {
                    Some(json!({"method":"cpu_raytrace","options":{"progressive":{"samples_per_pixel":2,"seed":47},"area_samples":4,"seed":731}}))
                }
                ImageMethod::GpuRaytrace => Some(json!({"method":"gpu_path","options":{"samples":17,"seed":731}})),
                ImageMethod::Raster => None,
            }
            .unwrap();
            h.app
                .run(
                    "render.settings.set",
                    json!({"name":"Studio","set":{"width":16,"height":12,"background":[17,31,47],"exposure_ev":0.375,"camera":camera,"job":job}}),
                )
                .unwrap();
        }
        super::super::enter(&mut h.app, true).unwrap();
        h.app.render_workspace.view.live_paused = true;
        super::super::select_image_method(&mut h.app, method);
        h.app.render_workspace.view.draft.width = 16;
        h.app.render_workspace.view.draft.height = 12;
        h.frames(4);
        let navigation = solidcraft_viewport::Camera { distance: 92.0, yaw: 0.75, ..camera };
        h.app.cam = navigation;
        h.frames(2);
        assert_eq!(h.app.cam, navigation);
        assert_eq!(h.app.session.doc.render.setups.contains_key("Studio"), saved);
        assert_eq!(h.app.render_workspace.view.method, method);
        assert_eq!(h.app.render_workspace.view.name, "Studio");
        assert!(super::super::setups::snapshot(&h.app).is_ok());
        h
    }

    fn library_nonlighting_intent(setup: &solidcraft_engine::doc::render_settings::RenderSetup) -> Value {
        let mut value = serde_json::to_value(setup).unwrap();
        for field in ["camera", "stage", "exposure_ev"] {
            value.as_object_mut().unwrap().remove(field);
        }
        for field in ["lighting", "hdr", "environment", "sky", "preset", "lights", "punctual_lights", "area_lights", "sun"] {
            value["job"]["options"].as_object_mut().unwrap().remove(field);
        }
        value
    }

    fn assert_library_camera_transaction(mut h: Harness, kind: &str, id: &str, saved: bool) {
        let before = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        let navigation = h.app.cam;
        let expected_camera = if saved { before.render.setups["Studio"].camera } else { navigation };
        if saved {
            assert_ne!(navigation, expected_camera, "the fixture must navigate away from the saved shot");
        }
        let prospective = super::super::setups::snapshot(&h.app).unwrap();
        if kind == "surfaces" {
            h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
            h.frames(3);
            click_mode(&mut h, "references");
            let mut view = std::mem::take(&mut h.app.render_workspace.view.library);
            choose(&mut h.app, &mut view, kind, id).unwrap();
            refresh_targets(&mut h.app, &mut view).unwrap();
            view.target = view.targets.iter().find(|target| target.name == "Sample").cloned();
            assert!(current_target(&h.app, &view));
            h.app.render_workspace.view.library = view;
            h.frames(4);
            h.step(&json!({"click":{"handle":"render:surface:save-maps"}})).unwrap();
        } else {
            let mut view = View::default();
            choose(&mut h.app, &mut view, kind, id).unwrap();
            refresh_targets(&mut h.app, &mut view).unwrap();
            review::light(&mut h.app, &view, id).unwrap();
            h.frames(2);
        }
        assert!(h.app.render_workspace.view.library.review.is_some(), "{kind}/{id}");
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert_eq!(h.app.session.undo.len(), undo);
        h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        assert!(h.app.render_workspace.view.library.review.is_none(), "{kind}/{id}");
        let after = h.app.session.doc.clone();
        let setup = &after.render.setups["Studio"];
        assert_eq!(setup.camera, expected_camera, "{kind}/{id}: a review must not implicitly save navigation over an existing shot");
        assert_eq!(h.app.cam, navigation, "{kind}/{id}: applying must leave the live camera alone");
        assert_eq!(h.app.session.undo.len(), undo + 1);
        if kind == "surfaces" {
            let mut expected = prospective.clone();
            expected.camera = expected_camera;
            expected.surfaces = setup.surfaces.clone();
            assert_eq!(*setup, expected, "only the reviewed maps and the existing camera policy may differ");
            assert_eq!(setup.surfaces.len(), 1);
        } else {
            assert_eq!(library_nonlighting_intent(setup), library_nonlighting_intent(&prospective));
            if kind == "hdr" {
                assert_eq!(setup.stage, prospective.stage);
            } else {
                assert!(!setup.stage.is_empty());
            }
            if kind != "native_scenes" {
                assert_eq!(setup.exposure_ev, prospective.exposure_ev);
            }
        }
        assert_eq!(after.features, before.features);
        assert_eq!(after.materials, before.materials);
        assert_eq!(after.appearances, before.appearances);
        assert!(h.app.render_workspace.view.job.is_none());
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, before);
        assert_eq!(h.app.cam, navigation);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, after);
        assert_eq!(h.app.cam, navigation);
    }

    #[test]
    fn cpu_hdr_library_review_keeps_saved_and_live_cameras_independent() {
        assert_library_camera_transaction(library_camera_fixture(ImageMethod::CpuRaytrace, true), "hdr", "HDR-001", true);
    }

    #[test]
    fn gpu_native_studio_review_keeps_saved_and_live_cameras_independent() {
        assert_library_camera_transaction(library_camera_fixture(ImageMethod::GpuRaytrace, true), "native_scenes", "NATIVE-STUDIO-001", true);
    }

    #[test]
    fn gpu_rig_review_keeps_saved_and_live_cameras_independent() {
        assert_library_camera_transaction(library_camera_fixture(ImageMethod::GpuRaytrace, true), "rigs", "RIG-001", true);
    }

    #[test]
    fn gpu_hdr_library_review_keeps_saved_and_live_cameras_independent() {
        assert_library_camera_transaction(library_camera_fixture(ImageMethod::GpuRaytrace, true), "hdr", "HDR-001", true);
    }

    #[test]
    fn gpu_saved_maps_review_keeps_saved_and_live_cameras_independent() {
        assert_library_camera_transaction(library_camera_fixture(ImageMethod::GpuRaytrace, true), "surfaces", "SURF-001", true);
    }

    #[test]
    fn library_reviews_keep_new_setup_camera_creation_policy() {
        for (method, kind, id) in [
            (ImageMethod::CpuRaytrace, "hdr", "HDR-001"),
            (ImageMethod::GpuRaytrace, "native_scenes", "NATIVE-STUDIO-001"),
            (ImageMethod::GpuRaytrace, "rigs", "RIG-001"),
            (ImageMethod::GpuRaytrace, "hdr", "HDR-001"),
            (ImageMethod::GpuRaytrace, "surfaces", "SURF-001"),
        ] {
            assert_library_camera_transaction(library_camera_fixture(method, false), kind, id, false);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cpu_saved_builtin_maps_use_real_review_pointer_save_undo_reopen_and_native_render() {
        use solidcraft_engine::doc::render_settings::{RenderJob, RenderSetup};
        use solidcraft_engine::render::job::{CpuHost, Integrator, Phase};
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1440,"height":3000}));
        let host = CpuHost::for_platform().unwrap();
        let available = host.descriptor_for(Integrator::Raytrace).is_ok();
        h.app.session.set_render_job_host(Some(host.clone())).unwrap();
        h.app.preferences.render_legacy_image_defaults = false;
        h.app.run("solid.box", json!({"length":10,"width":10,"height":5,"body_name":"Sample"})).unwrap();
        h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body{name:"Sample".into()}]})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.app.render_workspace.view.live_paused = true;
        super::super::select_image_method(&mut h.app, ImageMethod::CpuRaytrace);
        h.app.render_workspace.view.draft.width = 8;
        h.app.render_workspace.view.draft.height = 8;
        h.app.render_workspace.view.studio.linear_exr = true;
        h.frames(4);
        let before = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        let old_camera = h.app.session.doc.render.setups.get("Studio").map_or(RenderSetup::default().camera, |s| s.camera);
        // Surface source controls live in the explicit Surfaces/References
        // catalog mode; merely changing a captured resource does not navigate UI.
        h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
        h.frames(3);
        click_mode(&mut h, "references");
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.library.look_tab, 1);
        let mut view = std::mem::take(&mut h.app.render_workspace.view.library);
        choose(&mut h.app, &mut view, "surfaces", "SURF-001").unwrap();
        refresh_targets(&mut h.app, &mut view).unwrap();
        view.target = view.targets.iter().find(|target| target.name == "Sample").cloned();
        assert!(current_target(&h.app, &view));
        h.app.render_workspace.view.library = view;
        h.frames(4);
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert!(h.app.render_workspace.view.job.is_none());
        h.step(&json!({"click":{"handle":"render:surface:save-maps"}})).unwrap();
        assert!(h.app.render_workspace.view.library.review.is_some());
        assert_eq!(h.app.session.undo.len(), undo);
        h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let saved = h.app.session.doc.clone();
        let setup = &saved.render.setups["Studio"];
        assert_eq!(setup.surfaces.len(), 1);
        assert_eq!(setup.camera, old_camera, "binding maps cannot silently save viewport navigation");
        assert!(
            matches!(&setup.job,Some(RenderJob::CpuRaytrace{options,..})if options.progressive.is_some()&&options.output.as_ref().is_some_and(|o|o.linear_exr))
        );
        assert_eq!(saved.features, before.features);
        assert_eq!(saved.materials, before.materials);
        assert_eq!(saved.appearances, before.appearances);
        assert!(h.app.render_workspace.view.job.is_none());
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, before);
        h.app.run("edit.redo", json!({})).unwrap();
        super::super::setups::load(&mut h.app);
        assert_eq!(h.app.session.doc, saved);
        let reopened = solidcraft_engine::doc::Document::from_json(&saved.to_json()).unwrap();
        h.app.session = solidcraft_engine::Session::new(reopened);
        h.app.session.set_render_job_host(Some(host)).unwrap();
        super::super::reset_document(&mut h.app);
        h.app.render_workspace.view.live_paused = true;
        h.app.render_workspace.view.name = "Studio".into();
        super::super::setups::load(&mut h.app);
        super::super::enter(&mut h.app, true).unwrap();
        h.app.render_workspace.view.live_paused = true;
        h.frames(4);
        assert_eq!(h.app.render_workspace.view.draft.surfaces, setup.surfaces);
        let doc = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        let request = super::super::image_request(&h.app).unwrap();
        if available {
            let checked = h.app.session.execute("render.preflight", &request).unwrap();
            assert_eq!(checked["textures"]["bodies"], 1);
            h.step(&json!({"click":{"handle":"render:stage:render.start"}})).unwrap();
            let handle = h.app.session.render_job_handle(h.app.render_workspace.view.job.unwrap()).unwrap();
            let status = handle.wait_timeout(std::time::Duration::from_secs(60)).unwrap();
            assert_eq!(status.progress.phase, Phase::Completed, "{:?}", status.error);
            let frame = handle.frame().unwrap().unwrap();
            assert!(frame.linear_exr().is_some());
            assert!(!frame.png().is_empty());
        } else {
            assert!(h.app.session.execute("render.preflight", &request).is_err(), "offline drafts cannot falsely claim a CPU producer");
        }
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn cpu_native_studio_review_pointer_preserves_camera_and_cold_capture_for_hdr_and_area_rigs() {
        use solidcraft_engine::doc::render_settings::{RenderJob, RenderSetup};
        use solidcraft_engine::render::job::{CpuHost, Integrator, Phase};
        for id in ["NATIVE-STUDIO-001", "NATIVE-STUDIO-004"] {
            let mut h = Harness::new();
            let host = CpuHost::for_platform().unwrap();
            let available = host.descriptor_for(Integrator::Raytrace).is_ok();
            h.app.session.set_render_job_host(Some(host.clone())).unwrap();
            h.app.run("solid.box", json!({"length":20,"width":15,"height":10,"body_name":"Sample"})).unwrap();
            let saved_camera = solidcraft_viewport::Camera { distance: 60.0, target: cad_values::Vec3::new(10.0, 7.5, 5.0), ..Default::default() };
            h.app.run("render.settings.set",json!({"name":"Studio","set":{"width":8,"height":8,"camera":saved_camera,"job":{"method":"cpu_raytrace","options":{"progressive":{"samples_per_pixel":2,"seed":47},"area_samples":4,"seed":731,"output":{"linear_exr":true}}}}})).unwrap();
            super::super::enter(&mut h.app, true).unwrap();
            h.app.render_workspace.view.live_paused = true;
            h.app.run("view.render_stage", json!({"stage":"light"})).unwrap();
            h.frames(4);
            h.app.cam.distance += 7.0;
            let old_camera = h.app.session.doc.render.setups["Studio"].camera;
            let navigation = h.app.cam;
            let before = h.app.session.doc.clone();
            let undo = h.app.session.undo.len();
            assert!(light_reason(&h.app, "native_scenes").is_none());
            let mut view = View::default();
            choose(&mut h.app, &mut view, "native_scenes", id).unwrap();
            review::light(&mut h.app, &view, id).unwrap();
            h.frames(2);
            assert!(Arc::ptr_eq(&before, &h.app.session.doc));
            assert_eq!(h.app.session.undo.len(), undo);
            assert!(h.app.render_workspace.view.job.is_none());
            h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
            h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
            assert!(h.app.render_workspace.view.library.review.is_none());
            assert_eq!(h.app.session.undo.len(), undo + 1);
            assert_eq!(h.app.cam, navigation);
            let saved = h.app.session.doc.clone();
            let setup = &saved.render.setups["Studio"];
            assert_eq!(setup.camera, old_camera);
            assert_eq!(setup.width, 8);
            assert_eq!(setup.height, 8);
            let Some(RenderJob::CpuRaytrace { options, .. }) = &setup.job else { panic!("CPU method lost") };
            assert_eq!((options.progressive.unwrap().samples_per_pixel, options.progressive.unwrap().seed), (2, 47));
            assert_eq!((options.area_samples, options.seed), (Some(4), Some(731)));
            assert!(options.output.as_ref().unwrap().linear_exr);
            assert!(options.hdr.is_some());
            assert_eq!(options.area_lights.as_ref().unwrap().len(), if id.ends_with("004") { 3 } else { 0 });
            assert_eq!(saved.features, before.features);
            assert_eq!(saved.materials, before.materials);
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(h.app.session.doc, before);
            h.app.run("edit.redo", json!({})).unwrap();
            assert_eq!(h.app.session.doc, saved);
            let reopened = solidcraft_engine::io::read_design(&solidcraft_engine::io::write_design_container(&saved).unwrap()).unwrap();
            h.app.session = solidcraft_engine::Session::new(reopened);
            h.app.session.set_render_job_host(Some(host.clone())).unwrap();
            super::super::reset_document(&mut h.app);
            h.app.render_workspace.view.name = "Studio".into();
            super::super::setups::load(&mut h.app);
            super::super::enter(&mut h.app, true).unwrap();
            h.app.render_workspace.view.live_paused = true;
            h.frames(4);
            let doc = h.app.session.doc.clone();
            let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
            let request = super::super::image_request(&h.app).unwrap();
            let captured: RenderSetup = serde_json::from_value(request["settings"].clone()).unwrap();
            assert_eq!(captured.job, setup.job);
            assert_eq!(captured.stage, setup.stage);
            assert_eq!(captured.camera, setup.camera);
            if available {
                h.app.session.execute("render.preflight", &request).unwrap();
                h.step(&json!({"click":{"handle":"render:stage:render.start"}})).unwrap();
                let handle = h.app.session.render_job_handle(h.app.render_workspace.view.job.unwrap()).unwrap();
                let status = handle.wait_timeout(std::time::Duration::from_secs(60)).unwrap();
                assert_eq!(status.progress.phase, Phase::Completed, "{:?}", status.error);
                assert_eq!(status.resolved.executor.as_str(), "cpu-raytrace");
                let frame = handle.frame().unwrap().unwrap();
                assert!(frame.png().starts_with(b"\x89PNG\r\n\x1a\n"));
                assert!(frame.linear_exr().unwrap().starts_with(&[0x76, 0x2f, 0x31, 0x01]));
            } else {
                assert!(h.app.session.execute("render.preflight", &request).is_err());
            }
            assert!(Arc::ptr_eq(&doc, &h.app.session.doc));
            assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        }
    }

    #[test]
    fn cpu_sun_rig_review_requires_explicit_adoption_pointer_and_preserves_authored_budget() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({"width":1440,"height":1600}));
        h.app.run("render.settings.set",json!({"name":"Studio","set":{"width":8,"height":8,"job":{"method":"cpu_raytrace","options":{"primary_samples":4,"shadows":false,"area_samples":64,"seed":731}}}})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.app.render_workspace.view.live_paused = true;
        super::super::setups::load(&mut h.app);
        let before = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        let camera = h.app.cam;
        let mut view = View::default();
        choose(&mut h.app, &mut view, "rigs", "RIG-020").unwrap();
        let source = &view.details.as_ref().unwrap()["resource"]["lights"][0];
        assert_eq!(source["type"], "uniform_distant_disk");
        let expected_sun = solidcraft_engine::render::job::Sun {
            direction: std::array::from_fn(|i| -source["incoming_photon_direction"][i].as_f64().unwrap()),
            angular_radius_rad: source["angular_diameter_rad"].as_f64().unwrap() * 0.5,
            radiance: serde_json::from_value(source["emission"]["rgb"].clone()).unwrap(),
        };
        assert_eq!(expected_sun.radiance, [14721.3402896; 3], "the authored finite Sun is above the unrelated rectangle limit");
        expected_sun.validate().unwrap();
        assert!(selected_light_reason(&h.app, &view).is_none(), "a valid Sun keeps its own shared radiance domain");
        review::light(&mut h.app, &view, "RIG-020").unwrap();
        h.frames(3);
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
        h.frames(2);
        assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(0.0));
        h.step(&json!({"click":{"handle":"render:review:enable-indirect"}})).unwrap();
        h.frames(2);
        assert_eq!(crate::scenario::count_of("dialog:ok:enabled"), Some(1.0));
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert_eq!(h.app.cam, camera);
        let job = h.app.render_workspace.view.raytrace.clone();
        assert_eq!(job.path.unwrap().max_depth, 8);
        assert_eq!(job.progressive.unwrap().samples_per_pixel, 16);
        assert_eq!(job.primary_samples, 1);
        assert!(job.shadows);
        assert_eq!((job.area_samples, job.seed), (Some(64), Some(731)), "explicit GI adoption preserves authored unrelated sampling fields");
        assert_eq!(job.sun.as_deref(), Some(&expected_sun), "review applies the exact Sun radiance/direction/radius without clamping or splitting");
        let Some(solidcraft_engine::doc::render_settings::RenderJob::CpuRaytrace { options, .. }) = &h.app.session.doc.render.setups["Studio"].job
        else {
            panic!("CPU method lost");
        };
        assert_eq!(options.sun, Some(expected_sun));
        assert!(options.area_lights.as_ref().unwrap().is_empty(), "a finite Sun is not reinterpreted as rectangle intensity");
        assert!(h.app.render_workspace.view.studio.sun_enabled);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, before);
        super::super::setups::load(&mut h.app);
        h.app.render_workspace.view.draft.width = 2048;
        h.app.render_workspace.view.draft.height = 2048;
        // The fixed Compact image is valid; prospective progressive16 adoption
        // crosses its pixel limit. The refusal offers Studio, never adopts it.
        use solidcraft_engine::render::job::{CpuBudget, CpuProgressiveOptions};
        let sampling = CpuProgressiveOptions::default();
        assert_eq!(sampling.samples_per_pixel, 16);
        let sampling = Some(sampling);
        assert!(CpuBudget::Compact.validate_image(2048, 2048, None).is_ok());
        assert_eq!(CpuBudget::Compact.limits().max_progressive_pixels, 1_048_576);
        assert!(CpuBudget::Compact.validate_image(2048, 2048, sampling).is_err());
        assert!(CpuBudget::Studio.validate_image(2048, 2048, sampling).is_ok());
        let draft = super::super::setups::draft(&h.app).unwrap();
        let options = h.app.render_workspace.view.raytrace.clone();
        assert_eq!(options.budget, CpuBudget::Compact);
        assert!(options.path.is_none() && options.progressive.is_none());
        let model = h.app.session.model.state();
        let state = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        let error = review::light(&mut h.app, &view, "RIG-020").unwrap_err();
        assert!(error.contains("render output 2048 × 2048 exceeds the image limits"), "{error}");
        assert!(error.contains("1048576 pixels in all"), "{error}");
        assert!(error.contains("largest image at this aspect is 1024 × 1024"), "{error}");
        assert!(error.contains("choose the Studio CPU resource profile, or a smaller size"), "{error}");
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert_eq!(h.app.session.undo.len(), undo);
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), state);
        assert!(Arc::ptr_eq(&h.app.session.model.state(), &model), "refusal must retain the exact evaluated model");
        assert_eq!(super::super::setups::draft(&h.app).unwrap(), draft);
        assert_eq!(h.app.render_workspace.view.raytrace, options);
        assert_eq!(h.app.cam, camera);
        assert!(h.app.render_workspace.view.library.review.is_none());
    }

    #[test]
    fn cpu_authored_rig_over_domain_is_visible_and_cannot_open_an_apply_review() {
        let mut h = Harness::new();
        h.app.run("render.settings.set", json!({"name":"Studio","set":{"job":{"method":"cpu_raytrace","options":{}}}})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.app.render_workspace.view.live_paused = true;
        h.app.run("view.render_stage", json!({"stage":"light"})).unwrap();
        let before = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        let mut view = View::default();
        choose(&mut h.app, &mut view, "rigs", "RIG-006").unwrap();
        view.light_scope = 1;
        assert!(selected_light_reason(&h.app, &view).unwrap().contains("994.052329239"));
        h.app.render_workspace.view.library = view;
        h.frames(4);
        h.step(&json!({"click":{"handle":"render:light:review"}})).unwrap();
        assert!(h.app.render_workspace.view.library.review.is_none());
        assert!(h.app.render_workspace.view.job.is_none());
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert_eq!(h.app.session.undo.len(), undo);
    }

    #[test]
    fn appearance_cards_select_inspect_switch_layout_and_keep_explicit_apply() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Sample"})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Sample"],"appearance":"ABS - Red"})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        let before = h.app.session.doc.to_json();
        h.step(&json!({"click":{"handle":"render:library-scope:in-design"}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.library.collection, 3);
        let id = appearance_id(&h.app.render_workspace.view.library.entries[0]);
        h.step(&json!({"click":{"handle":format!("render:library:{id}")}})).unwrap();
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.library.selected.as_deref(), Some(id.as_str()));
        assert_eq!(super::super::inspector::selected_editor(&h.app), super::super::inspector::Editor::Scene);
        assert_eq!(h.app.session.doc.to_json(), before, "browsing and selection must not apply appearances");
        // Browsing keeps Scene selected until an object is picked.
        h.app.run("select.clear", json!({})).unwrap();
        h.frames(3);
        // Clearing model selection opens Scene overview; inspect the resource again.
        h.step(&json!({"click":{"handle":format!("render:library:{id}")}})).unwrap();
        h.frames(3);
        assert_eq!(super::super::inspector::selected_editor(&h.app), super::super::inspector::Editor::Scene);
        let look = h.app.session.doc.appearances.bodies.get("Sample").unwrap().clone();
        h.app.run("appearance.favorite", json!({"look":look,"favorite":true})).unwrap();
        assert!(h.app.preferences.render_library_favorites.contains(&("appearances".into(), id.clone())));
        click_mode(&mut h, "list");
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.library.layout, 1);
        click_mode(&mut h, "grid");
        h.frames(3);
        assert_eq!(h.app.render_workspace.view.library.layout, 0);
        assert_eq!(h.app.session.doc.to_json(), before);
        let catalog = h.app.run("appearance.library", json!({})).unwrap();
        let blue = catalog["appearances"].as_array().unwrap().iter().find(|entry| entry["name"] == "ABS - Blue").unwrap();
        h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body { name: "Sample".into() }]})).unwrap();
        h.app.render_workspace.view.library.collection = 0;
        h.app.render_workspace.view.library.loaded = false;
        h.frames(3);
        assert_eq!(h.app.session.doc.to_json(), before);
        let undo = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":format!("render:library:{}", appearance_id(blue))}})).unwrap();
        assert_eq!(h.app.session.doc.appearances.bodies.get("Sample").unwrap().name, "ABS - Blue");
        assert_eq!(h.app.session.undo.len(), undo + 1);
        if let Some(dir) = std::env::var_os("SOLIDCRAFT_LIBRARY_EVIDENCE") {
            std::fs::create_dir_all(&dir).unwrap();
            h.app.run("appearance.assign", json!({"bodies":["Sample"],"appearance":"Aluminum - Anodized Blue"})).unwrap();
            h.app.run("select.set", json!({"items":[solidcraft_engine::Sel::Body {name:"Sample".into()}]})).unwrap();
            h.app.render_workspace.view.library.collection = 0;
            h.app.render_workspace.view.library.loaded = false;
            let aluminum = h.app.run("appearance.library", json!({})).unwrap()["appearances"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["name"] == "Aluminum - Anodized Blue")
                .unwrap()
                .clone();
            let mut view = std::mem::take(&mut h.app.render_workspace.view.library);
            choose(&mut h.app, &mut view, "appearances", &appearance_id(&aluminum)).unwrap();
            h.app.render_workspace.view.library = view;
            for dark in [false, true] {
                h.app.preferences.theme = if dark { "dark" } else { "light" }.into();
                h.app.ui.dark = dark;
                let ctx = egui::Context::default();
                crate::fonts::setup_bundled_fonts(&ctx);
                let mut textures = std::collections::HashMap::new();
                let mut final_frame = None;
                for frame in 0..10 {
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))),
                            time: Some(frame as f64 / 10.0),
                            focused: true,
                            ..Default::default()
                        },
                        |ui| {
                            h.app.logic(ui.ctx());
                            h.app.ui(ui);
                        },
                    );
                    ui_kit::update_test_textures(&mut textures, &output.textures_delta);
                    output.textures_delta.clear();
                    final_frame = Some(output);
                }
                let output = final_frame.unwrap();
                let image = ui_kit::raster_ui(&ctx, output.shapes, output.pixels_per_point, ctx.content_rect(), &textures);
                image.save(std::path::Path::new(&dir).join(if dark { "appearances-dark.png" } else { "appearances-light.png" })).unwrap();
                let section = super::super::test_panel(&h.app, "render-library").unwrap();
                let card = crate::panel_runtime::egui_rect(section.outer);
                let card_image = image::imageops::crop_imm(
                    &image,
                    card.left().round() as u32,
                    card.top().round() as u32,
                    card.width().round() as u32,
                    card.height().round() as u32,
                )
                .to_image();
                card_image.save(std::path::Path::new(&dir).join(if dark { "card-dark.png" } else { "card-light.png" })).unwrap();
                if let Some(reference) = std::env::var_os("SOLIDCRAFT_LIBRARY_REFERENCE") {
                    let reference = image::open(reference).unwrap().to_rgba8();
                    let reference = image::imageops::crop_imm(&reference, 8, 487, 266, 356).to_image();
                    let mut pair = image::RgbaImage::new(reference.width() + card_image.width(), card_image.height().max(reference.height()));
                    image::imageops::overlay(&mut pair, &reference, 0, 0);
                    image::imageops::overlay(&mut pair, &card_image, i64::from(reference.width()), 0);
                    pair.save(std::path::Path::new(&dir).join(if dark {
                        "reference-left-current-right-dark.png"
                    } else {
                        "reference-left-current-right-light.png"
                    }))
                    .unwrap();
                }
            }
        }
    }
    #[test]
    fn stage_panel_titles_follow_stage_without_mutating_the_design() {
        let mut h = Harness::new();
        super::super::enter(&mut h.app, true).unwrap();
        let before = h.app.session.doc.to_json();
        for (stage, key) in [
            ("look", "render.appearances"),
            ("light", "render.studios_environments"),
            ("frame", "render.stage_frame"),
            ("output", "render.size_presets"),
        ] {
            h.app.run("view.render_stage", json!({"stage":stage})).unwrap();
            h.frames(3);
            assert_eq!(stage_title(h.app.render_workspace.view.stage), key);
            use crate::panel_runtime::{HostControlTarget, HostPointerTarget, egui_rect};
            let browser = super::super::test_panel(&h.app, "render-browser").unwrap();
            let library = super::super::test_panel(&h.app, "render-library").unwrap();
            let shots = super::super::test_panel(&h.app, "render-shots").unwrap();
            assert_eq!(browser.zone, library.zone);
            assert!(shots.inline && shots.zone == solidcraft_engine::panels::Zone::Bottom);
            let browser = egui_rect(browser.outer);
            let panel = egui_rect(library.outer);
            let strip = egui_rect(shots.outer);
            assert!(browser.bottom() <= panel.top() && panel.bottom() <= strip.top(), "{stage}: {browser:?} {panel:?} {strip:?}");
            let controls = &h.app.universal_panel_frame().unwrap().controls;
            assert!(
                controls.iter().any(|control| {
                    matches!(&control.target, HostControlTarget::Pointer(HostPointerTarget::Header { instance }) if *instance == library.instance)
                        && control.accessible_name == h.app.tr_by_id(key)
                }),
                "missing library title for {stage}"
            );
        }
        assert_eq!(h.app.session.doc.to_json(), before);
    }

    #[test]
    fn appearance_library_redraws_only_query_changed_looks() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Sample"})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Sample"],"appearance":"ABS - Red"})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        h.app.run("select.set", json!({"items":[{"type":"body","name":"Sample"}]})).unwrap();
        h.frames(4);
        assert!(h.app.render_workspace.view.library.loaded);

        // Count the panel's commands as they would appear in a user's issue report.
        let queries =
            |h: &Harness| ["appearance.list", "appearance.chain"].map(|id| h.app.issue_report.steps.iter().filter(|s| s["command"] == id).count());
        let rect = crate::scenario::rect_of("render:product:frame").unwrap();
        let at = crate::viewport::projection(&h.app, rect).to_screen(Vec3::new(5.0, 5.0, 5.0)).unwrap();
        h.app.issue_report.steps.clear();
        // Run this test in isolation with SOLIDCRAFT_PROFILE=1 to also count the Inspector
        // and hover tooltip's direct engine calls. The process-wide counts are not assertions.
        let mark = solidcraft_engine::timing::profile_from_env().then(solidcraft_engine::profile::mark);
        h.frames(4);
        for dx in [0.0, 1.0, 2.0, 3.0] {
            h.frame_with(vec![egui::Event::PointerMoved(at + egui::vec2(dx, 0.0))]);
        }
        if let Some(mark) = mark {
            let report = mark.report();
            let counts = ["appearance.list", "appearance.chain", "appearance.pick_up"]
                .map(|id| report.rows.iter().find(|r| r.category == "command" && r.name == id).map_or(0, |r| r.count));
            eprintln!("eight frames, engine calls [list, chain, pick_up]: {counts:?}; panel steps: {:?}", queries(&h));
        }
        assert_eq!(queries(&h), [0, 0], "four idle and four hover frames with one body selected");
        let Some(crate::viewport::Hit::Face { body, index, point }) = h.app.viewport.hover.clone() else { panic!("expected a model face") };
        assert_eq!(body, "Sample");

        let redraws = |h: &mut Harness| {
            h.app.issue_report.steps.clear();
            h.frames(2);
            queries(h)
        };
        h.app.issue_report.steps.clear();
        h.step(&json!({"click":{"handle":"render:library-scope:in-design"}})).unwrap();
        h.frames(2);
        assert_eq!(queries(&h), [0, 0], "the In Design page reuses the tile usage");
        let looks = |h: &Harness| h.app.render_workspace.view.library.entries.iter().map(|e| (e["name"].clone(), user_count(e))).collect::<Vec<_>>();
        assert_eq!(looks(&h), [(json!("ABS - Red"), 1)]);
        h.app.run("select.set", json!({"items":[Sel::Face { body, index, point }]})).unwrap();
        assert_eq!(redraws(&mut h), [0, 1], "replacing one body by one face changes the selection, not the design");
        h.app.run("select.clear", json!({})).unwrap();
        assert_eq!(redraws(&mut h), [0, 0], "clearing the selection changes no design look");
        h.app.run("select.set", json!({"items":[{"type":"body","name":"Sample"}]})).unwrap();
        assert_eq!(redraws(&mut h), [0, 1], "only the newly selected body's chain is needed");

        h.app.run("appearance.assign", json!({"bodies":["Sample"],"appearance":"ABS - Blue"})).unwrap();
        assert_eq!(redraws(&mut h), [1, 1], "the page and tile usage share one updated list");
        assert_eq!(looks(&h), [(json!("ABS - Blue"), 1)]);
        h.app.run("edit.undo", json!({})).unwrap();
        redraws(&mut h);
        assert_eq!(looks(&h), [(json!("ABS - Red"), 1)]);
        h.app.run("edit.redo", json!({})).unwrap();
        redraws(&mut h);
        assert_eq!(looks(&h), [(json!("ABS - Blue"), 1)]);
        h.app.run("appearance.assign", json!({"bodies":["Sample"]})).unwrap();
        redraws(&mut h);
        assert!(looks(&h).is_empty());
        h.app.run("material.assign", json!({"bodies":["Sample"],"material":"Brass"})).unwrap();
        redraws(&mut h);
        assert_eq!(looks(&h), [(json!("Brass"), 1)]);
        let brass = &h.app.render_workspace.view.library.entries[0];
        assert_eq!(brass["sources"], json!(["material"]));
        assert_eq!(brass["material_bodies"], json!(["Sample"]));
    }

    #[test]
    fn in_design_follows_the_document_and_its_evaluated_model() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Sample"})).unwrap();
        h.app.run("material.assign", json!({"bodies":["Sample"],"material":"Brass"})).unwrap();
        let path = h.dir.join("brass.step");
        h.app.run("file.export_step", json!({"path":path})).unwrap();
        let mut imported = solidcraft_engine_app::session();
        imported.execute("file.insert_step", &json!({"path":path})).unwrap();

        // Two freshly opened designs at the same revision: one shows the material,
        // the other the same colour from STEP, without an appearance assignment.
        h.app.session = solidcraft_engine_app::session_new((*h.app.session.doc).clone());
        super::super::enter(&mut h.app, true).unwrap();
        h.app.render_workspace.view.library.collection = 3;
        h.frames(2);
        assert_eq!(h.app.render_workspace.view.library.entries[0]["sources"], json!(["material"]));
        let other = solidcraft_engine_app::session_new((*imported.doc).clone());
        assert_eq!(h.app.session.model_revision(), other.model_revision());
        h.app.session = other;
        h.frames(2);
        let entry = &h.app.render_workspace.view.library.entries[0];
        assert_eq!(entry["name"], "Brass");
        assert_eq!(entry["sources"], json!(["imported"]));
        assert_eq!(user_count(entry), 1);

        // With the very same document, only an evaluated body can supply its imported colour.
        let evaluated = std::mem::take(&mut h.app.session.model);
        h.frames(2);
        assert!(h.app.render_workspace.view.library.entries.is_empty());
        h.app.session.model = evaluated;
        h.frames(2);
        assert_eq!(h.app.render_workspace.view.library.entries[0]["sources"], json!(["imported"]));
    }

    #[test]
    fn applicable_resources_include_used_looks_and_selected_category_or_finish_before_the_rest() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Sample"})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Sample"],"appearance":"ABS - Red"})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Sample".into() }];
        let mut view = View::default();
        let used = view.in_design(&mut h.app).unwrap();
        let selected = selected_looks(&mut h.app, &mut view.looks);
        assert_eq!(selected.len(), 1);
        let selected_match = json!({"name":"ABS - Blue","color":"#123456","opacity":1.0});
        let finish_match = json!({"name":"Unclassified finish","color":"#123456","opacity":1.0});
        let unrelated = json!({"name":"Wood","color":"#123456","opacity":1.0,"pbr":{"metallic":0.0,"roughness":0.95}});
        assert!(applicable(&selected_match, selected, &used));
        assert!(applicable(&finish_match, selected, &used));
        assert!(!applicable(&unrelated, selected, &used));
        let mut entries = [unrelated.clone(), selected_match.clone(), used[0].clone(), finish_match.clone()];
        entries.sort_by_key(|entry| !applicable(entry, selected, &used));
        assert_eq!(entries, [selected_match, used[0].clone(), finish_match, unrelated]);
        assert!(applicable(&used[0], &[], &used), "used looks remain applicable with nothing selected");
    }

    #[test]
    fn look_tile_click_applies_to_selection_through_assign_and_undo() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Sample"})).unwrap();
        h.app.session.selection = vec![solidcraft_engine::Sel::Body { name: "Sample".into() }];
        super::super::enter(&mut h.app, true).unwrap();
        h.frames(4);
        let blue = h.app.render_workspace.view.library.entries.iter().find(|e| e["name"] == "ABS - Blue").unwrap().clone();
        h.app.render_workspace.view.library.query = "ABS - Blue".into();
        h.frames(3);
        let undo = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":format!("render:library:{}",appearance_id(&blue))}})).unwrap();
        assert_eq!(h.app.session.doc.appearances.bodies["Sample"].name, "ABS - Blue");
        assert_eq!(h.app.session.undo.len(), undo + 1);
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(!h.app.session.doc.appearances.bodies.contains_key("Sample"));
    }

    #[test]
    fn light_tiles_select_then_review_and_apply_with_one_undo() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":20,"width":15,"height":10,"body_name":"Sample"})).unwrap();
        super::super::enter(&mut h.app, true).unwrap();
        let unchanged = h.app.session.doc.to_json();
        super::super::select_image_method(&mut h.app, ImageMethod::Raster);
        assert!(light_reason(&h.app, "native_scenes").is_some());
        super::super::select_image_method(&mut h.app, ImageMethod::GpuRaytrace);
        h.app.run("view.render_stage", json!({"stage":"light"})).unwrap();
        h.frames(4);
        let undo = h.app.session.undo.len();
        h.step(&json!({"click":{"handle":"render:light:NATIVE-STUDIO-001"}})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), unchanged);
        h.step(&json!({"click":{"handle":"render:light:review"}})).unwrap();
        assert!(h.app.render_workspace.view.library.review.is_some());
        assert_eq!(h.app.session.undo.len(), undo);
        h.step(&json!({"click":{"handle":"render:review:acknowledge"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(!h.app.render_workspace.view.draft.stage.is_empty());
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), unchanged);
    }

    #[test]
    fn tile_finishes_follow_pbr_and_opacity_and_authored_surface_color() {
        for (opacity, metallic, roughness, expected) in [
            (1.0, 0.0, 0.9, ui_kit::FinishKind::Matte),
            (1.0, 0.0, 0.5, ui_kit::FinishKind::Satin),
            (1.0, 0.0, 0.1, ui_kit::FinishKind::Gloss),
            (1.0, 1.0, 0.1, ui_kit::FinishKind::Metal),
            (0.4, 1.0, 0.9, ui_kit::FinishKind::Glass),
        ] {
            let sphere = tile_sphere(&json!({"color":"#123456","opacity":opacity,"pbr":{"metallic":metallic,"roughness":roughness}}));
            assert_eq!(sphere.kind, expected);
            assert_eq!(sphere.color, egui::Color32::from_rgb(0x12, 0x34, 0x56));
            assert_eq!(sphere.opacity, Some(opacity as f32));
        }
        let source = json!({"resource":{"base_linear_low":[0.0,0.5,1.0],"base_linear_high":[0.0,0.5,1.0],"metallic":1.0,"roughness":0.4}});
        assert_eq!(tile_sphere(&source).color, egui::Color32::from_rgb(0, 188, 255));
        let selene = json!({"resource":{"baseline_projection":{"runtime_parameters":{"color":[20,40,60],"opacity":1.0,"pbr":{"metallic":1.0,"roughness":0.3}}}}});
        assert_eq!(tile_sphere(&selene).color, egui::Color32::from_rgb(20, 40, 60));
        assert_eq!(tile_sphere(&selene).kind, ui_kit::FinishKind::Metal);
    }

    #[test]
    fn surface_variants_follow_the_catalog_and_the_current_method() {
        let mut h = Harness::new();
        let describe = |kind: &str, id: &str| json!({"kind":kind,"id":id});
        let surface = h.app.run("render.library.describe", describe("surfaces", "SURF-001")).unwrap();
        let variants = SurfaceVariants::read(&surface);
        assert!(variants.uniform);
        for (method, key) in [
            (ImageMethod::Raster, "render.library_uniform_only"),
            (ImageMethod::CpuRaytrace, "render.library_saved_maps"),
            (ImageMethod::GpuRaytrace, "render.library_gpu_maps"),
        ] {
            super::super::select_image_method(&mut h.app, method);
            assert_eq!(variants.label(&h.app), h.app.tr_by_id(key));
        }
        let selene = h.app.run("render.library.describe", describe("selene_appearances", "SELENE-AP-001")).unwrap();
        let uniform = SurfaceVariants::read(&selene);
        assert!(uniform.uniform);
        assert_eq!(uniform.map_restriction(ImageMethod::GpuRaytrace), Some("render.library_no_maps"));
        assert_eq!(uniform.map_restriction(ImageMethod::CpuRaytrace), Some("render.library_no_maps"));
        let reference = h.app.run("render.library.describe", describe("materials", "MAT-001")).unwrap();
        let spec = SurfaceVariants::read(&reference);
        assert!(!spec.uniform && !spec.has_maps());
    }

    #[test]
    fn surface_variants_require_each_declared_variant_and_an_available_entry() {
        let mut entry = json!({"projection":{"status":"implemented_pending_batch_validation","variants":["cpu_saved_planar_maps"]}});
        let cpu = SurfaceVariants::read(&entry);
        assert!(!cpu.uniform);
        assert_eq!(cpu.map_restriction(ImageMethod::CpuRaytrace), None);
        assert_eq!(cpu.map_restriction(ImageMethod::GpuRaytrace), Some("render.library_maps_cpu_only"));
        entry["projection"]["variants"] = json!(["gpu_planar_maps"]);
        let gpu = SurfaceVariants::read(&entry);
        assert_eq!(gpu.map_restriction(ImageMethod::GpuRaytrace), None);
        assert_eq!(gpu.map_restriction(ImageMethod::CpuRaytrace), Some("render.library_maps_gpu_only"));
        entry["available"] = json!(false);
        assert!(!SurfaceVariants::read(&entry).has_maps());
        entry["available"] = json!(true);
        entry["projection"]["status"] = json!("blocked");
        assert!(!SurfaceVariants::read(&entry).has_maps());
        entry["projection"] = json!({"status":"implemented_pending_batch_validation"});
        let missing = SurfaceVariants::read(&entry);
        assert!(!missing.uniform && !missing.has_maps());
    }

    #[test]
    fn surface_variants_without_the_pack_allow_only_uniform_review() {
        let mut h = library_camera_fixture(ImageMethod::GpuRaytrace, false);
        h.app.run("view.render_stage", json!({"stage":"look"})).unwrap();
        h.frames(3);
        click_mode(&mut h, "references");
        let mut view = std::mem::take(&mut h.app.render_workspace.view.library);
        choose(&mut h.app, &mut view, "surfaces", "SURF-001").unwrap();
        // The UI test build bundles the pack. Use the projection returned by a build without it.
        view.details.as_mut().unwrap()["projection"]["variants"] = json!(["uniform_opaque"]);
        refresh_targets(&mut h.app, &mut view).unwrap();
        view.target = view.targets.iter().find(|target| target.name == "Sample").cloned();
        assert!(current_target(&h.app, &view));
        h.app.render_workspace.view.library = view;
        let before = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len());
        for method in [ImageMethod::GpuRaytrace, ImageMethod::CpuRaytrace, ImageMethod::Raster] {
            super::super::select_image_method(&mut h.app, method);
            h.frames(4);
            for handle in ["render:surface:use-maps", "render:surface:save-maps"] {
                h.step(&json!({"click":{"handle":handle}})).unwrap();
                assert!(h.app.render_workspace.view.library.review.is_none(), "{method:?} {handle}");
            }
            assert!(crate::scenario::rect_of("dialog:note:surface:gpu:reason").is_some());
            assert!(h.app.render_workspace.view.library.preview.is_none());
            assert!(h.app.render_workspace.view.library.preview_error.is_none());
        }
        h.step(&json!({"click":{"handle":"render:surface:use-uniform"}})).unwrap();
        assert_eq!(h.app.render_workspace.view.library.review.as_ref().unwrap().variant, "uniform");
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert_eq!((h.app.session.revision, h.app.session.undo.len()), history);
    }

    #[test]
    fn scopes_search_categories_and_availability_filter_real_catalog_entries() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Sample"})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Sample"],"appearance":"ABS - Red"})).unwrap();
        let mut view = View { collection: 3, ..Default::default() };
        refresh(&mut h.app, &mut view).unwrap();
        assert_eq!(view.entries.len(), 1);
        assert_eq!(user_count(&view.entries[0]), 1);
        assert_eq!(user_count(&json!({"bodies":["A"],"faces":[{"body":"B"}],"components":["C"]})), 3);
        assert!(matches_entry(&view.entries[0], "rEd", "", "usable"));
        assert!(!matches_entry(&view.entries[0], "blue", "", "all"));
        assert!(matches_entry(&json!({"name":"Coating","resource":{"tags":["Enclosure"]}}), "enclosure", "", "all"));
        let id = appearance_id(&view.entries[0]);
        choose(&mut h.app, &mut view, "appearances", &id).unwrap();
        h.app.preferences.render_library_favorites.insert(("appearances".into(), id));
        for scope in [1, 2] {
            view.collection = scope;
            refresh(&mut h.app, &mut view).unwrap();
            assert_eq!(view.entries.len(), 1);
            assert_eq!(view.entries[0]["name"], "ABS - Red");
        }
        view.collection = 0;
        refresh(&mut h.app, &mut view).unwrap();
        assert!(view.entries.len() > 10);
        assert!(view.entries.iter().any(|entry| matches_entry(entry, "aBs", "ABS", "all")));
        assert!(!view.entries.iter().any(|entry| matches_entry(entry, "ABS", "missing category", "all")));
        assert!(view.entries.iter().filter(|entry| matches_entry(entry, "", "", "blocked")).all(|entry| entry["available"] == false));
        let source = h.app.run("render.library.describe", json!({"kind":"surfaces","id":"SURF-001"})).unwrap();
        let entry = json!({"id":"SURF-001","name":source["resource"]["name"],"resource":source["resource"]});
        h.app.run("render.library.appearance.apply", json!({"id":"SURF-001","variant":"uniform_opaque","bodies":["Sample"]})).unwrap();
        let reply = h.app.run("appearance.list", json!({})).unwrap();
        assert_eq!(user_count(usage_for(&entry, reply["in_design"].as_array().unwrap()).unwrap()), 1);
    }
    #[test]
    fn a_design_looks_tooltip_source_comes_from_its_in_design_entry() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10,"body_name":"Sample"})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Sample"],"appearance":"ABS - Red"})).unwrap();
        let mut view = View { collection: 3, ..Default::default() };
        refresh(&mut h.app, &mut view).unwrap();
        let used = view.in_design(&mut h.app).unwrap();
        let usage = usage_for(&view.entries[0], &used).unwrap_or(&view.entries[0]);
        assert_eq!(usage_sources(usage), ["assigned"]);
        let both = usage_sources(&json!({"sources":["material","imported"]}));
        let text = crate::dialogs_appearance::sources_text(&h.app, &both);
        assert_eq!(text.split(", ").count(), 2, "{text}");
        // A library entry the design does not use has no source, so its tooltip gets no source line.
        assert!(usage_sources(&json!({"name":"ABS - Blue"})).is_empty());
        assert_eq!(crate::dialogs_appearance::sources_text(&h.app, &[]), "");
        // The tooltip itself: the used look's ends with the assigned source line, after the six
        // lines every tile has; an unused library entry's stops at those six.
        let assigned = tr!(h.app, "appearance.source_assigned").to_string();
        let tip = library_tip(&h.app, "ABS - Red", &view.entries[0], &used);
        assert_eq!(tip.lines().count(), 7, "{tip}");
        assert_eq!(tip.lines().last(), Some(assigned.as_str()), "{tip}");
        view.collection = 0;
        refresh(&mut h.app, &mut view).unwrap();
        let unused = view.entries.iter().find(|entry| usage_for(entry, &used).is_none()).expect("a library entry the design does not use");
        let tip = library_tip(&h.app, "unused", unused, &used);
        assert_eq!(tip.lines().count(), 6, "{tip}");
        let words = ["assigned", "material", "imported"].map(|s| crate::dialogs_appearance::sources_text(&h.app, &[s.to_string()]));
        assert!(words.iter().all(|w| tip.lines().last() != Some(w.as_str())), "{tip}");
    }
    #[test]
    fn preferences_round_trip_favorites_and_recent_without_saving_them_in_design() {
        let mut h = Harness::new();
        let mut view = View::default();
        let before = h.app.session.doc.to_json();
        choose(&mut h.app, &mut view, "surfaces", "SURF-001").unwrap();
        h.app.preferences.render_library_favorites.insert(("surfaces".into(), "SURF-001".into()));
        let saved = serde_json::to_value(&h.app.preferences).unwrap();
        let prefs = crate::prefs::lenient(&saved);
        assert_eq!(prefs.render_library_favorites, h.app.preferences.render_library_favorites);
        assert_eq!(prefs.render_library_recent, h.app.preferences.render_library_recent);
        assert_eq!(h.app.session.doc.to_json(), before);
        let custom = json!({"name":"Workshop look","color":"#123456","opacity":0.5});
        let id = appearance_id(&custom);
        let detail = describe(&mut h.app, &mut view, "appearances", &id).unwrap();
        assert_eq!(detail["resource"]["color"], custom["color"]);
        // A glowing look is a favourite of its own, and its key carries the glow.
        let mut glowing = custom.clone();
        glowing["emissive"] = json!({"color":"#ff2800","strength":3.0});
        let glowing_id = appearance_id(&glowing);
        assert_ne!(glowing_id, id);
        let detail = describe(&mut h.app, &mut view, "appearances", &glowing_id).unwrap();
        assert_eq!(detail["resource"]["emissive"], glowing["emissive"]);
        assert!(usage_for(&detail, std::slice::from_ref(&custom)).is_none());
        assert_eq!(usage_for(&detail, std::slice::from_ref(&glowing)), Some(&glowing));
        let look = crate::dialogs_appearance::Look {
            preset: None,
            name: "Workshop look".into(),
            category: String::new(),
            color: [0x12, 0x34, 0x56],
            opacity: 0.5,
            pbr: None,
            emissive: crate::dialogs_appearance::parse_emissive(&glowing["emissive"]),
        };
        assert_eq!(
            crate::dialogs_appearance::favorite_id(&look),
            appearance_id(&json!({"name":"Workshop look","color":"#123456","opacity":0.5,"pbr":null,"emissive":glowing["emissive"]}))
        );
        assert!(crate::prefs::lenient(&json!({})).render_library_favorites.is_empty());
        let hostile = json!({"render_library_recent":vec![("surfaces","SURF-001");100],"render_library_favorites":[["surfaces",""]]});
        let prefs = crate::prefs::lenient(&hostile);
        assert_eq!(prefs.render_library_recent.len(), 32);
        assert!(prefs.render_library_favorites.is_empty());
    }
    #[test]
    fn favorites_and_recent_keep_exact_status_without_promoting_specs_to_runtime() {
        let mut h = Harness::new();
        let before = h.app.session.doc.to_json();
        let mut view = View { kind: "surfaces".into(), ..Default::default() };
        choose(&mut h.app, &mut view, "native_scenes", "NATIVE-STUDIO-002").unwrap();
        let native = ("native_scenes".into(), "NATIVE-STUDIO-002".into());
        h.app.preferences.render_library_favorites.insert(native.clone());
        choose(&mut h.app, &mut view, "scenes", "SCENE-001").unwrap();
        assert_eq!(view.statuses.get(&("scenes".into(), "SCENE-001".into())).map(String::as_str), Some("specification_only"));
        for i in 1..=48 {
            choose(&mut h.app, &mut view, "surfaces", &format!("SURF-{i:03}")).unwrap();
        }
        assert_eq!(h.app.preferences.render_library_recent.len(), 32);
        assert_eq!(view.statuses.len(), 33);
        assert_eq!(view.statuses.get(&native).map(String::as_str), Some("native_composition"));
        assert_eq!(h.app.session.doc.to_json(), before);
        assert!(h.app.session.undo.is_empty());
    }
    #[test]
    fn selene_target_profile_stays_selected_on_the_next_look_frame() {
        let mut h = Harness::new();
        h.app.render_workspace.view.stage = super::super::Stage::Look;
        let mut view = View { kind: "selene_appearances".into(), selected: Some("SELENE-AP-001".into()), collection: 1, ..Default::default() };

        assert!(choose(&mut h.app, &mut view, "physical_profiles", "no-such-profile").is_err());
        assert_eq!((view.look_tab, view.collection), (0, 1));
        assert_eq!(view.kind, "selene_appearances");
        assert_eq!(view.selected.as_deref(), Some("SELENE-AP-001"));

        choose(&mut h.app, &mut view, "physical_profiles", "steel-304-plate").unwrap();
        h.app.render_workspace.view.library = view;
        prepare_look(&mut h.app);
        let view = &h.app.render_workspace.view.library;
        assert_eq!((view.look_tab, view.collection), (1, 0));
        assert_eq!(view.kind, "physical_profiles");
        assert_eq!(view.selected.as_deref(), Some("steel-304-plate"));
        assert_eq!(view.details.as_ref().unwrap()["projection"]["finish"]["kind"], "physical_card");
    }
    #[test]
    fn physical_reference_navigation_uses_the_same_category_history() {
        let mut h = Harness::new();
        let mut view = View { kind: "surfaces".into(), ..Default::default() };
        choose(&mut h.app, &mut view, "surfaces", "SURF-001").unwrap();
        view.query = "brushed".into();
        view.offset = 48;
        let profiles = h.app.run("render.library.list", json!({"kind":"physical_profiles","limit":1})).unwrap();
        let id = profiles["items"][0]["id"].as_str().unwrap();
        choose(&mut h.app, &mut view, "physical_profiles", id).unwrap();
        assert!(!view.loaded);
        switch_kind(&mut view, "surfaces");
        assert_eq!(view.query, "brushed");
        assert_eq!(view.offset, 48);
        assert_eq!(view.selected.as_deref(), Some("SURF-001"));
    }
    #[test]
    fn category_navigation_preserves_queries_pages_selection_and_declared_scope() {
        let mut view = View {
            kind: "surfaces".into(),
            query: "brushed".into(),
            offset: 48,
            selected: Some("SURF-001".into()),
            details: Some(json!({"resource":{"id":"SURF-001"}})),
            availability: "usable".into(),
            ..Default::default()
        };
        switch_kind(&mut view, "hdr");
        assert!(view.query.is_empty());
        assert!(view.selected.is_none());
        view.query = "studio".into();
        switch_kind(&mut view, "surfaces");
        assert_eq!(view.query, "brushed");
        assert_eq!(view.offset, 48);
        assert_eq!(view.selected.as_deref(), Some("SURF-001"));
        assert_eq!(view.availability, "usable");
        switch_kind(&mut view, "invalid");
        assert_eq!(view.kind, "surfaces");
        switch_kind(&mut view, "hdr");
        assert_eq!(view.query, "studio");
    }
    #[test]
    fn choosing_resources_is_read_only_and_recent_history_is_bounded() {
        let mut h = Harness::new();
        let before = h.app.session.doc.to_json();
        let mut view = View::default();
        for n in 1..=48 {
            choose(&mut h.app, &mut view, "surfaces", &format!("SURF-{n:03}")).unwrap();
        }
        assert_eq!(h.app.preferences.render_library_recent.len(), 32);
        assert_eq!(h.app.session.doc.to_json(), before);
        assert!(h.app.session.undo.is_empty());
        choose(&mut h.app, &mut view, "surfaces", "SURF-048").unwrap();
        assert_eq!(h.app.preferences.render_library_recent.len(), 32);
        assert_eq!(super::super::inspector::selected_editor(&h.app), super::super::inspector::Editor::Scene);
        choose(&mut h.app, &mut view, "native_scenes", "NATIVE-STUDIO-002").unwrap();
        assert_eq!(super::super::inspector::selected_editor(&h.app), super::super::inspector::Editor::Scene);
        assert_eq!(h.app.session.doc.to_json(), before);
    }

    /// #18466: a page of the catalog and the resources looked at filled a problem report's recent
    /// steps and the log, so the commands before them were gone from the report.
    #[test]
    fn browsing_the_catalog_leaves_the_steps_of_a_report_alone() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let steps = h.app.issue_report.steps.clone();
        let log = h.app.session.log.clone();
        for kind in ["appearances", "surfaces", "hdr", "lighting"] {
            let mut view = View::default();
            switch_kind(&mut view, kind);
            refresh(&mut h.app, &mut view).unwrap();
            assert!(!view.entries.is_empty(), "{kind}");
        }
        let mut view = View::default();
        choose(&mut h.app, &mut view, "surfaces", "SURF-001").unwrap();
        assert_eq!(h.app.issue_report.steps, steps);
        assert_eq!(h.app.session.log, log);

        // A look-up that fails is a failed step, as before.
        assert!(choose(&mut h.app, &mut view, "surfaces", "SURF-none").is_err());
        let last = h.app.issue_report.steps.back().unwrap();
        assert_eq!((&last["command"], &last["ok"]), (&json!("render.library.describe"), &json!(false)));
        assert!(last["params"].to_string().contains("SURF-none"), "with what was asked for: {last}");
    }
}

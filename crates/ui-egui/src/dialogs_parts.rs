//! Insert Part: the standard parts library (screws, bolts, nuts, washers, set screws, pins,
//! bearings) by family, size and length, with the size's table values and a picture of the part.
//! Picking a hole (its wall or rim) seats the part in it with a rigid joint, and picking several
//! seats the same part in each; without one the part goes at the origin. The live preview shows it
//! placed.

use serde_json::{Value, json};
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::selection::{EDGES, FACES, SelInput};
use crate::tool_form::Field;

/// One family of the library.
#[derive(Clone, Debug, PartialEq)]
pub struct Family {
    pub id: String,
    pub name: String,
    pub standard: String,
    /// `metric` or `inch`: the Unit system list shows the families of one at a time.
    pub system: String,
    /// Size names and their table rows.
    pub sizes: Vec<(String, Value)>,
    pub lengths: Option<Vec<f64>>,
    /// It has a metric thread, which the Modeled thread checkbox acts on.
    pub threaded: bool,
}

/// The Modeled thread checkbox, for a family with a metric thread: ticked, the thread is cut
/// into the body; unticked, it is cosmetic.
pub(crate) fn thread_fields<'a>(f: &Family, modeled: &'a mut bool) -> Vec<Field<'a>> {
    if !f.threaded {
        *modeled = false;
        return vec![];
    }
    let show_hint = *modeled;
    let mut fields = vec![Field::toggle("pt_modeled", "Modeled thread", modeled)];
    if show_hint {
        fields.push(Field::hint("parts_modeled", tr!("parts.thread.modeled_hint")));
    }
    fields
}

/// The library as `parts.library` gives it.
pub fn families(v: &Value) -> Vec<Family> {
    v.get("families")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let id = f.get("family")?.as_str()?.to_string();
            let sizes = f
                .get("sizes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|s| Some((s.get("size")?.as_str().map(str::to_string).or_else(|| s.get("size").map(Value::to_string))?, s.clone())))
                .collect();
            Some(Family {
                name: f.get("name").and_then(Value::as_str).unwrap_or(&id).to_string(),
                standard: f.get("standard").and_then(Value::as_str).unwrap_or("").to_string(),
                system: f.get("system").and_then(Value::as_str).unwrap_or("metric").to_string(),
                sizes,
                lengths: f.get("lengths").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()),
                threaded: f.get("threads").is_some_and(Value::is_array),
                id,
            })
        })
        .collect()
}

/// A family's name in the user's language, by its id in the library: the library's own (English)
/// name for a family the catalogs don't know.
pub(crate) fn family_name(f: &Family) -> String {
    let id = format!("parts.family.{}", f.id);
    match solidcraft_ui_text::tr_by_id(&id) {
        shown if shown == id => f.name.clone(),
        shown => shown.to_string(),
    }
}

/// The Unit system list: each system's id in the library and its label.
const SYSTEMS: [(&str, &str); 2] = [("metric", "Metric"), ("inch", "Inch")];

#[derive(Clone, Debug)]
pub struct Pt {
    pub family: usize,
    pub size: usize,
    /// Index into the family's lengths (none: the default length).
    pub length: Option<usize>,
    pub name: String,
    /// The library, read once.
    pub lib: Option<Vec<Family>>,
    /// Turned over where it sits (the command's `flip`): for a screw that a pick seats upside
    /// down, as one on the outer edge of a counterbore's floor does.
    pub flip: bool,
    /// The part's thread is cut into its body, not cosmetic.
    pub modeled: bool,
}

/// The dialog for Insert Part.
pub fn start(_app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    // Standard Parts itself only lists the library: started from the app it opens the dialog
    // that shows it (#8735), which did nothing before.
    matches!(id, "parts.fastener" | "parts.insert" | "parts.library").then(|| {
        (
            Kind::Part(Pt { family: 0, size: 0, length: None, name: String::new(), lib: None, flip: false, modeled: false }),
            vec![SelInput::new("parts.holes", FACES | EDGES, true)],
        )
    })
}

fn library(app: &mut SolveApp) -> Vec<Family> {
    app.session.execute("parts.library", &json!({})).map(|v| families(&v)).unwrap_or_default()
}

/// The insert command's parameters for the hole picks: one part seated in each.
pub fn insert_params(lib: &[Family], k: &Pt, holes: &[Sel]) -> Result<Value, String> {
    let f = lib.get(k.family).ok_or("the parts library is empty")?;
    let mut p = part_recipe(f, k.size, k.length).ok_or("pick a size")?;
    if f.threaded && k.modeled {
        p["thread"] = json!("modeled");
    }
    let picks: Vec<Value> = holes
        .iter()
        .filter_map(|h| match h {
            Sel::Face { body, index, point } => Some(json!({"type": "face", "body": body, "index": index, "point": [point.x, point.y, point.z]})),
            Sel::Edge { body, index, point } => Some(json!({"type": "edge", "body": body, "index": index, "point": [point.x, point.y, point.z]})),
            _ => None,
        })
        .collect();
    if picks.is_empty() {
        p["point"] = json!([0.0, 0.0, 0.0]);
        p["direction"] = json!([0.0, 0.0, 1.0]);
    } else {
        p["picks"] = Value::Array(picks);
    }
    // Flipped, the part turns over where it sits: in each hole picked, or at the origin.
    if k.flip {
        p["flip"] = json!(true);
    }
    if !k.name.trim().is_empty() {
        p["name"] = json!(k.name.trim());
    }
    Ok(p)
}

/// A length (mm) of a part of the family: in fractional inches for an inch family, in the
/// design's units otherwise.
pub(crate) fn length_label(app: &SolveApp, family: &str, mm: f64) -> String {
    solidcraft_engine::cmd::part_length_label(family, mm).unwrap_or_else(|| crate::prefs::show_mm(app, mm, 1))
}

/// Where the Length list opens for a size: the index of the length an insert of it gets when
/// none is asked for, which `parts.library` reports beside the size's table values. The list
/// carries no item of its own for it, so a size whose default is missing opens on the first.
fn default_length(f: &Family, size: usize, lengths: &[f64]) -> usize {
    f.sizes
        .get(size)
        .and_then(|(_, row)| row.get("default_length"))
        .and_then(Value::as_f64)
        .and_then(|d| lengths.iter().position(|l| (*l - d).abs() < 1e-9))
        .unwrap_or(0)
}

/// Where the Size list opens for a family: the size `parts.library` marks `default_size` (the
/// button head, countersunk and set screws open on M3, the size they opened on before M2 and M2.5
/// came first), or the first.
fn default_size(f: &Family) -> usize {
    f.sizes.iter().position(|(_, row)| row.get("default_size") == Some(&Value::Bool(true))).unwrap_or(0)
}

/// The lengths the Length list offers for a size: the size's own (a tee nut's heights), else
/// the family's, as Change Part Size reads them.
fn size_lengths(f: &Family, size: usize) -> Option<Vec<f64>> {
    match f.sizes.get(size).and_then(|(_, row)| row.get("lengths")).and_then(Value::as_array) {
        Some(values) => Some(values.iter().filter_map(Value::as_f64).collect()),
        None => f.lengths.clone(),
    }
}

fn selected_length(f: &Family, size: usize, selected: Option<usize>) -> Option<usize> {
    size_lengths(f, size).map(|ls| selected.filter(|i| *i < ls.len()).unwrap_or_else(|| default_length(f, size, &ls)))
}

/// The catalog selection shared by the insert command and its preview.
fn part_recipe(f: &Family, size_index: usize, length: Option<usize>) -> Option<Value> {
    let (size, _) = f.sizes.get(size_index)?;
    let mut params = json!({"family": f.id, "size": size});
    if let Some(mm) = length.and_then(|i| size_lengths(f, size_index)?.get(i).copied()) {
        params["length"] = json!(mm);
    }
    Some(params)
}

fn preview_resource(params: &Value) -> String {
    format!("parts.insert:{params}")
}

/// Keep just the current catalog picture in the desktop host across changes and dialog reopenings.
pub(crate) fn prepare_preview(ctx: &egui::Context, app: &mut SolveApp, k: &mut Pt) {
    let lib = k.lib.get_or_insert_with(|| library(app));
    let Some(f) = lib.get(k.family) else { return };
    let Some(mut recipe) = part_recipe(f, k.size, selected_length(f, k.size, k.length)) else { return };
    let resource = preview_resource(&recipe);
    let slot = egui::Id::unique("sc_part_picture");
    let previous = ctx.data(|d| d.get_temp::<String>(slot));
    if previous.as_deref() == Some(resource.as_str()) {
        return;
    }
    if let Some(previous) = previous {
        crate::tool_form::register_model_preview(ctx, &previous, None);
    }
    // Show the catalog shape head up with a cosmetic thread, independent of placement.
    recipe["point"] = json!([0.0, 0.0, 0.0]);
    recipe["direction"] = json!([0.0, 0.0, 1.0]);
    let mut session = Session::default();
    let image = session.execute("parts.insert", &recipe).ok().and_then(|_| crate::home::thumbnail(&session));
    crate::tool_form::register_model_preview(ctx, &resource, image);
    ctx.data_mut(|d| d.insert_temp(slot, resource));
}

pub(crate) fn fields(app: &mut SolveApp, k: &mut Pt, inputs: &[SelInput], host: &mut impl crate::dialogs::tool_body::ToolBody) {
    let lib = k.lib.get_or_insert_with(|| library(app));
    let Some(f) = lib.get(k.family) else {
        host.fields(vec![Field::hint("parts_unavailable", solidcraft_ui_text::tr_label("the parts library is not available"))]);
        return;
    };
    let current_system = SYSTEMS.iter().position(|s| s.0 == f.system).unwrap_or(0);
    let mut system = current_system;
    let shown: Vec<_> = lib.iter().enumerate().filter(|(_, family)| family.system == f.system).collect();
    let names: Vec<_> =
        shown.iter().map(|(_, f)| if f.standard.is_empty() { family_name(f) } else { format!("{} ({})", family_name(f), f.standard) }).collect();
    let refs: Vec<_> = names.iter().map(String::as_str).collect();
    let current_family = shown.iter().position(|(i, _)| *i == k.family).unwrap_or(0);
    let mut family = current_family;
    let sizes: Vec<_> = f.sizes.iter().map(|(size, _)| size.as_str()).collect();
    let mut size = k.size;
    let lengths: Vec<_> = size_lengths(f, k.size).iter().flatten().map(|mm| length_label(app, &f.id, *mm)).collect();
    let length_names: Vec<_> = lengths.iter().map(String::as_str).collect();
    let current_length = selected_length(f, k.size, k.length);
    let mut length = current_length.unwrap_or(0);
    let systems = SYSTEMS.map(|s| s.1);
    let mut fields = vec![
        Field::choice("pt_system", "Unit system", &mut system, &systems),
        Field::choice("pt_family", "Type", &mut family, &refs),
        Field::choice("pt_size", "Size", &mut size, &sizes),
    ];
    if current_length.is_some() {
        fields.push(Field::choice("pt_len", "Length", &mut length, &length_names));
    }
    fields.extend(thread_fields(f, &mut k.modeled));
    fields.push(Field::toggle("pt_flip", "Flip", &mut k.flip).target("sketch_palette:toggle:pt_flip"));
    fields.push(Field::text("name", "Name", &mut k.name, tr!("parts.automatic_name")));
    let resource = part_recipe(f, k.size, current_length).as_ref().map(preview_resource).unwrap_or_default();
    fields.push(
        Field::accessory(
            "parts_picture",
            crate::tool_form::Accessory::ModelPreview { resource: &resource, fallback: solidcraft_ui_text::tr_label("no picture") },
        )
        .target("dialog:part_picture"),
    );
    let row = f.sizes.get(k.size).and_then(|(_, row)| row.as_object());
    let dimensions: Vec<_> = row
        .into_iter()
        .flatten()
        .filter(|(key, _)| !matches!(key.as_str(), "size" | "default_length" | "default_size" | "in_standard" | "lengths"))
        .map(|(key, value)| {
            let label = dimension_label(key).map_or_else(|| key.replace('_', " "), str::to_string);
            let value = dimension_text(value, &|mm| crate::prefs::show_mm(app, mm, 1));
            (key, label, value)
        })
        .collect();
    fields.extend(dimensions.iter().map(|(key, label, value)| Field::value(key, label, value)));
    if row.is_some_and(|row| row.get("in_standard") == Some(&Value::Bool(false))) {
        fields.push(Field::hint("parts_not_in_standard", tr!("parts.size_not_in_standard")));
    }
    if inputs.first().is_some_and(|i| i.items.is_empty()) {
        fields.push(Field::hint("parts_placement", tr!("parts.placement_hint")));
    }
    host.fields(fields);

    // Every menu applies to the family visible when the host received the tree.
    let next_family = if system != current_system {
        SYSTEMS.get(system).and_then(|s| lib.iter().position(|f| f.system == s.0))
    } else if family != current_family {
        shown.get(family).map(|(i, _)| *i)
    } else {
        None
    };
    if let Some(index) = next_family
        && let Some(next) = lib.get(index)
    {
        k.family = index;
        k.size = default_size(next);
        k.length = selected_length(next, k.size, None);
        k.modeled &= next.threaded;
    } else if size != k.size && size < f.sizes.len() {
        k.size = size;
        k.length = selected_length(f, size, None);
    } else {
        k.length = selected_length(f, k.size, Some(length));
    }
}

/// The commands OK runs.
pub fn commands(app: &SolveApp, k: &Pt, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let lib = match &k.lib {
        Some(l) => l.clone(),
        None => app.session.scratch().execute("parts.library", &json!({})).map(|v| families(&v)).unwrap_or_default(),
    };
    let p = insert_params(&lib, k, inputs.first().map_or(&[][..], |i| &i.items))?;
    // The toolbar's command when the engine has it (same parameters).
    let id = if solidcraft_engine::find_command("parts.fastener").is_some() { "parts.fastener" } else { "parts.insert" };
    Ok(vec![(id.into(), p)])
}

/// A library dimension as shown: a number in the design's length unit, a list of numbers (a drawer
/// slide's hole spacings) joined with commas, text (an insert's thread) as is.
fn dimension_text(value: &Value, mm: &dyn Fn(f64) -> String) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(items) => items.iter().map(|v| dimension_text(v, mm)).collect::<Vec<_>>().join(", "),
        v => v.as_f64().map(&mm).unwrap_or_else(|| v.to_string()),
    }
}

/// The message a size's dimension is labelled with, by its key in the library: "Head height",
/// not `head_height`. A key the library adds later shows as it is until it has one here.
fn dimension_label(key: &str) -> Option<&'static str> {
    Some(match key {
        "across_flats" => "parts.dimension.across_flats",
        "barrel_diameter" => "parts.dimension.barrel_diameter",
        "bore" => "parts.dimension.bore",
        "boundary" => "parts.dimension.boundary",
        "cup_depth" => "parts.dimension.cup_depth",
        "cup_diameter" => "parts.dimension.cup_diameter",
        "d" => "parts.dimension.d",
        "dog_diameter" => "parts.dimension.dog_diameter",
        "dog_length" => "parts.dimension.dog_length",
        "flange_diameter" => "parts.dimension.flange_diameter",
        "flange_thickness" => "parts.dimension.flange_thickness",
        "free_height" => "parts.dimension.free_height",
        "head_diameter" => "parts.dimension.head_diameter",
        "head_height" => "parts.dimension.head_height",
        "height" => "parts.dimension.height",
        "hole_diameter" => "parts.dimension.hole_diameter",
        "hole_spacings" => "parts.dimension.hole_spacings",
        "id_chamfer" => "parts.dimension.id_chamfer",
        "inner" => "parts.dimension.inner",
        "length" => "parts.dimension.length",
        "lengths" => "parts.dimension.lengths",
        "max_round_length" => "parts.dimension.max_round_length",
        "min_cabinet_depth" => "parts.dimension.min_cabinet_depth",
        "min_hole_depth" => "parts.dimension.min_hole_depth",
        "min_wall" => "parts.dimension.min_wall",
        "od_chamfer" => "parts.dimension.od_chamfer",
        "outer" => "parts.dimension.outer",
        "pitch" => "parts.dimension.pitch",
        "point_flat_diameter" => "parts.dimension.point_flat_diameter",
        "screw_spacing" => "parts.dimension.screw_spacing",
        "shoulder" => "parts.dimension.shoulder",
        "socket" => "parts.dimension.socket",
        "socket_depth" => "parts.dimension.socket_depth",
        "thickness" => "parts.dimension.thickness",
        "thread" => "parts.dimension.thread",
        "thread_length" => "parts.dimension.thread_length",
        "width" => "parts.dimension.width",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec3;

    fn lib() -> Vec<Family> {
        families(&json!({"families": [
            {"family": "socket_head_cap_screw", "name": "Socket Head Cap Screw", "standard": "ISO 4762",
             "sizes": [{"size": "M5", "head_diameter": 8.5, "default_length": 16},
                       {"size": "M6", "head_diameter": 10, "default_length": 20}], "lengths": [10, 16, 20]},
            {"family": "bearing", "name": "Deep Groove Ball Bearing", "standard": "", "sizes": [{"size": "608", "bore": 8}], "lengths": null},
        ]}))
    }

    #[test]
    fn headless_insert_part_exposes_the_selected_models_recipe() {
        use crate::dialogs::tool_body::{Picks, ToolBody, describe};
        use crate::tool_form::{Accessory, Element};

        #[derive(Default)]
        struct Host {
            next_size: Option<usize>,
            recipes: Vec<Value>,
        }

        impl ToolBody for Host {
            fn picks(&mut self, picks: Picks<'_>) {
                let [holes] = picks.inputs() else { panic!("expected hole locations") };
                assert!(holes.multi);
                assert_eq!(holes.accept, EDGES | FACES);
            }

            fn fields(&mut self, fields: Vec<Field<'_>>) {
                for field in fields {
                    match (field.id, field.element) {
                        ("pt_size", Element::Choice { selected, .. }) => {
                            if let Some(size) = self.next_size.take() {
                                *selected = size;
                            }
                        }
                        ("parts_picture", Element::Accessory(Accessory::ModelPreview { resource, .. })) => {
                            self.recipes.push(serde_json::from_str(resource.strip_prefix("parts.insert:").unwrap()).unwrap());
                        }
                        _ => {}
                    }
                }
            }
        }

        let mut app = SolveApp::new(Default::default(), Default::default());
        app.start("parts.insert");
        let mut dialog = app.dialog.take().unwrap();
        let Kind::Part(part) = &mut dialog.kind else { panic!("expected Insert Part") };
        part.lib = Some(lib());
        part.name = "Mounting screw".into();
        part.flip = true;
        let mut host = Host { next_size: Some(1), ..Default::default() };
        describe(&mut app, &mut dialog, &mut host);
        let Kind::Part(part) = &dialog.kind else { panic!("expected Insert Part") };
        let args = &commands(&app, part, &dialog.inputs).unwrap()[0].1;
        assert_eq!(
            (&args["size"], &args["length"], &args["name"], &args["flip"]),
            (&json!("M6"), &json!(20.), &json!("Mounting screw"), &json!(true))
        );
        describe(&mut app, &mut dialog, &mut host);
        assert_eq!(
            host.recipes,
            [
                json!({"family": "socket_head_cap_screw", "size": "M5", "length": 16.}),
                json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20.}),
            ]
        );
    }

    #[test]
    fn insert_part_shows_its_object_on_the_grid_and_lifts_it_on_hover() {
        use crate::{dialogs, ui_kit};
        let ctx = crate::fonts::test_context();
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.start("parts.insert");
        let lib = families(&app.session.execute("parts.library", &json!({})).unwrap());
        let Kind::Part(part) = &mut app.dialog.as_mut().unwrap().kind else { panic!("expected Insert Part") };
        part.family = lib.iter().position(|family| family.id == "bearing").unwrap();
        part.size = lib[part.family].sizes.iter().position(|(size, _)| size == "608").unwrap();
        part.lib = Some(lib);
        part.name = "Idler bearing".into();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000., 960.));
        let mut textures = Default::default();
        let mut rest = egui::Rect::NOTHING;
        for index in 0..28 {
            let events = if index == 12 {
                vec![egui::Event::PointerMoved(solidcraft_ui_registry::rect_of("dialog:part_picture").unwrap().center())]
            } else {
                vec![]
            };
            solidcraft_ui_registry::clear_handles();
            let mut frame = ctx
                .run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(index as f64 / 60.), events, ..Default::default() }, |ui| {
                    dialogs::show(&mut app, ui.ctx())
                });
            ui_kit::test_textures_update(&mut textures, &frame.textures_delta);
            frame.textures_delta.clear();
            if index != 11 && index != 27 {
                continue;
            }
            let slot = solidcraft_ui_registry::rect_of("dialog:part_picture").unwrap();
            let area = frame
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() && slot.contains(mesh.calc_bounds().center()) => {
                        Some(mesh.calc_bounds())
                    }
                    _ => None,
                })
                .next_back()
                .unwrap();
            let grid_drawn = frame.shapes.iter().any(|clipped| {
                slot.intersects(clipped.clip_rect)
                    && matches!(&clipped.shape, egui::Shape::Path(path) if matches!(path.stroke.color, egui::epaint::ColorMode::UV(_)))
            });
            assert!(grid_drawn, "the preview has the standard model-view grid");
            if index == 11 {
                rest = area;
            } else {
                assert!(area.center().y < rest.center().y - 3., "model must lift on hover: {rest:?} -> {area:?}");
            }
            if let Some(dir) = std::env::var_os("SOLIDCRAFT_PART_PREVIEW_EVIDENCE") {
                let header = solidcraft_ui_registry::rect_of("dialog:header").unwrap();
                let footer = solidcraft_ui_registry::rect_of("dialog:footer").unwrap();
                let filename = if index == 11 { "insert-part-bearing.png" } else { "insert-part-bearing-hover.png" };
                let bounds = header.union(footer).expand(5.);
                let scale = frame.pixels_per_point;
                let screen_image = ui_kit::test_raster(&ctx, frame.shapes, scale, screen, &textures);
                image::imageops::crop_imm(
                    &screen_image,
                    (bounds.min.x * scale).round() as u32,
                    (bounds.min.y * scale).round() as u32,
                    (bounds.width() * scale).round() as u32,
                    (bounds.height() * scale).round() as u32,
                )
                .to_image()
                .save(std::path::Path::new(&dir).join(filename))
                .unwrap();
            }
        }
        if let Some(path) = std::env::var_os("SOLIDCRAFT_REVIEW_INSERT_PART") {
            crate::test_support::capture_tool_panel(&mut app, path);
        }
    }

    #[test]
    fn library_rows_parse() {
        let l = lib();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].sizes[1].0, "M6");
        assert_eq!(l[0].lengths.as_deref(), Some(&[10.0, 16.0, 20.0][..]));
        assert!(l[1].lengths.is_none());
    }

    /// The library's families are named in the user's language, and a family the catalogs
    /// don't know keeps the library's name.
    #[test]
    fn family_names_follow_the_language() {
        crate::i18n::install();
        let l = families(&solidcraft_engine_app::session().execute("parts.library", &json!({})).unwrap());
        assert!(l.len() >= 7, "{}", l.len());
        let _german = solidcraft_ui_text::scope("de");
        for f in &l {
            assert_ne!(family_name(f), f.name, "{}", f.id);
        }
        let unknown = Family {
            id: "spring".into(),
            name: "Spring".into(),
            standard: String::new(),
            system: "metric".into(),
            sizes: vec![],
            lengths: None,
            threaded: false,
        };
        assert_eq!(family_name(&unknown), "Spring");
    }

    /// The Length list is lengths only: it opens on the size's default rather than on an item
    /// called “Default”, and a size that reports none opens on the first length.
    #[test]
    fn the_length_list_opens_on_the_size_s_default() {
        let l = lib();
        let ls = l[0].lengths.clone().unwrap_or_default();
        assert_eq!(default_length(&l[0], 0, &ls), 1, "M5 opens on 16");
        assert_eq!(default_length(&l[0], 1, &ls), 2, "M6 opens on 20");
        assert_eq!(default_length(&l[1], 0, &ls), 0, "a size without one opens on the first length");
        assert_eq!(default_length(&l[0], 99, &ls), 0, "so does a size that is not there");
    }

    /// A size with its own lengths (a tee nut's heights) offers those, and the insert takes the
    /// one picked; a family-wide list still serves every size.
    #[test]
    fn a_size_s_own_lengths_are_offered() {
        let l = families(&solidcraft_engine::Session::default().execute("parts.library", &json!({})).unwrap_or_default());
        let tee = l.iter().find(|f| f.id == "tee_nut").expect("tee_nut in the library");
        let m6 = tee.sizes.iter().position(|(s, _)| s == "M6").expect("M6");
        assert!(tee.lengths.is_none());
        assert_eq!(size_lengths(tee, m6), Some(vec![10.3, 13.3]));
        assert_eq!(selected_length(tee, m6, None), Some(0), "opens on the lowest");
        assert_eq!(part_recipe(tee, m6, Some(1)).map(|r| r["length"].clone()), Some(json!(13.3)));
        assert_eq!(part_recipe(tee, m6, selected_length(tee, m6, Some(5))).map(|r| r["length"].clone()), Some(json!(10.3)));
        let shcs = &lib()[0];
        assert_eq!(size_lengths(shcs, 1), shcs.lengths.clone());
    }

    /// The Size list opens on the size the library marks `default_size`, and on the first size
    /// of a family that marks none.
    #[test]
    fn the_size_list_opens_on_the_family_s_default() {
        let l = families(&solidcraft_engine_app::session().execute("parts.library", &json!({})).unwrap_or_default());
        let opens = |id: &str| l.iter().find(|f| f.id == id).and_then(|f| f.sizes.get(default_size(f))).map(|s| s.0.clone());
        for id in ["button_head_cap_screw", "countersunk_socket_screw", "set_screw"] {
            assert_eq!(opens(id).as_deref(), Some("M3"), "{id}");
        }
        assert_eq!(opens("socket_head_cap_screw").as_deref(), Some("M2"));
        assert_eq!(default_size(&lib()[1]), 0, "a family that marks none opens on its first size");
    }

    /// A hole pick seats the part (`picks`, preserving the picked face or edge), several picks
    /// seat it in each hole (#9341, #27268); without one it goes to the origin along Z.
    #[test]
    fn insert_params_for_picks() {
        let l = lib();
        let k = Pt { family: 0, size: 1, length: Some(2), name: String::new(), lib: None, flip: false, modeled: false };
        let hole = Sel::Face { body: "Body1".into(), index: 3, point: Vec3::new(5.0, 0.0, 10.0) };
        let p = insert_params(&l, &k, std::slice::from_ref(&hole)).unwrap();
        assert_eq!(
            p,
            json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20.0, "picks": [{"type": "face", "body": "Body1", "index": 3, "point": [5.0, 0.0, 10.0]}]})
        );
        let rim = Sel::Edge { body: "Body1".into(), index: 7, point: Vec3::new(25.0, 0.0, 10.0) };
        let p = insert_params(&l, &k, &[hole, rim]).unwrap();
        assert_eq!(
            p["picks"],
            json!([
                {"type": "face", "body": "Body1", "index": 3, "point": [5.0, 0.0, 10.0]},
                {"type": "edge", "body": "Body1", "index": 7, "point": [25.0, 0.0, 10.0]},
            ])
        );
        assert!(p.get("point").is_none());
        let k = Pt { family: 1, size: 0, length: None, name: "Front bearing".into(), lib: None, flip: false, modeled: false };
        let p = insert_params(&l, &k, &[]).unwrap();
        assert_eq!(p["point"], json!([0.0, 0.0, 0.0]));
        assert_eq!(p["name"], "Front bearing");
        assert!(p.get("length").is_none());
        assert!(insert_params(&[], &k, &[]).is_err());
    }

    /// #16688: Flip turns the part over where it sits, in a hole picked and at the origin.
    /// Unticked, the command is not asked to flip.
    #[test]
    fn flip_turns_the_part_over_where_it_sits() {
        let l = lib();
        let hole = Sel::Face { body: "Body1".into(), index: 3, point: Vec3::new(5.0, 0.0, 10.0) };
        let k = Pt { family: 0, size: 1, length: Some(2), name: String::new(), lib: None, flip: true, modeled: false };
        let p = insert_params(&l, &k, std::slice::from_ref(&hole)).unwrap();
        assert_eq!(
            p,
            json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20.0, "picks": [{"type": "face", "body": "Body1", "index": 3, "point": [5.0, 0.0, 10.0]}], "flip": true})
        );
        let p = insert_params(&l, &k, &[]).unwrap();
        assert_eq!(p["flip"], true, "{p}");
        let p = insert_params(&l, &Pt { flip: false, ..k }, std::slice::from_ref(&hole)).unwrap();
        assert!(p.get("flip").is_none(), "{p}");
    }

    /// The Flip row is in the dialog, and ticking it reaches the command OK runs.
    #[test]
    fn the_flip_row_reaches_the_command() {
        let chosen = |h: &crate::scenario::Harness| {
            let Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
            commands(&h.app, k, &[]).unwrap()[0].1.clone()
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.start("parts.insert");
        h.frames(3);
        assert!(chosen(&h).get("flip").is_none());
        h.step(&json!({"click":{"handle":"sketch_palette:toggle:pt_flip"}})).unwrap();
        h.frames(2);
        assert_eq!(chosen(&h)["flip"], true);
    }

    /// The Modeled thread checkbox is there for a part with a metric thread, and ticking it
    /// reaches the command; a cosmetic thread, the default, sends nothing, as before.
    #[test]
    fn the_modeled_thread_checkbox_reaches_the_command() {
        let chosen = |h: &crate::scenario::Harness| {
            let Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
            commands(&h.app, k, &[]).unwrap()[0].1.clone()
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.start("parts.insert");
        h.frames(3);
        assert!(chosen(&h).get("thread").is_none());
        h.step(&json!({"click":{"handle":"dialog:Modeled thread"}})).unwrap();
        h.frames(2);
        assert_eq!(chosen(&h)["thread"], "modeled");
        h.step(&json!({"click":{"handle":"dialog:Modeled thread"}})).unwrap();
        h.frames(2);
        assert!(chosen(&h).get("thread").is_none(), "unticked, the thread is cosmetic again");
        // A washer has no thread: no checkbox, and nothing sent.
        let l = families(&solidcraft_engine_app::session().execute("parts.library", &json!({})).unwrap());
        let washer = l.iter().position(|f| f.id == "washer").unwrap();
        let k = Pt { family: washer, size: 0, length: None, name: String::new(), lib: None, flip: false, modeled: true };
        assert!(insert_params(&l, &k, &[]).unwrap().get("thread").is_none());
    }

    /// #10316: the Unit system list above Type picks metric or inch, and Type then lists that
    /// system's families only.
    #[test]
    fn the_system_list_picks_the_families_type_shows() {
        let chosen = |h: &crate::scenario::Harness| {
            let Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
            commands(&h.app, k, &[]).unwrap()[0].1.clone()
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.start("parts.insert");
        h.frames(3);
        assert!(h.widget_near("Metric", "Unit system").is_some());
        assert_eq!(chosen(&h)["family"], "socket_head_cap_screw");
        h.step(&json!({"click":{"handle":"dialog:Unit system"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Unit system:Inch"}})).unwrap();
        h.frames(2);
        assert_eq!((chosen(&h)["family"].as_str(), chosen(&h)["size"].as_str()), (Some("hex_cap_screw_inch"), Some("1/4-20 UNC")));
        // Type now lists the inch families and no metric one.
        h.step(&json!({"click":{"handle":"dialog:Type"}})).unwrap();
        assert!(crate::scenario::handle_at("dialog:Type:Plain washer, USS (wide) (ANSI B18.22.1 Type A)").is_some());
        assert!(crate::scenario::handle_at("dialog:Type:Hex nut (ISO 4032)").is_none());
        h.step(&json!({"click":{"handle":"dialog:Type:Hex nut (inch) (ASME B18.2.2)"}})).unwrap();
        h.frames(2);
        assert_eq!(chosen(&h)["family"], "hex_nut_inch");
        // Back to metric: the first metric family again.
        h.step(&json!({"click":{"handle":"dialog:Unit system"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Unit system:Metric"}})).unwrap();
        h.frames(2);
        assert_eq!(chosen(&h)["family"], "socket_head_cap_screw");
    }

    /// A number is shown in the length unit, a list item by item, text without JSON quotes.
    #[test]
    fn dimension_values_read_as_text() {
        let mm = |v: f64| format!("{v} mm");
        assert_eq!(dimension_text(&json!(12.5), &mm), "12.5 mm");
        assert_eq!(dimension_text(&json!([64.0, 242.0]), &mm), "64 mm, 242 mm");
        assert_eq!(dimension_text(&json!("M3"), &mm), "M3");
        assert_eq!(dimension_text(&json!(null), &mm), "null");
    }

    /// Every dimension the library gives for a size is labelled in words, in each family.
    #[test]
    fn every_library_dimension_has_a_label_in_words() {
        crate::i18n::install();
        let mut s = solidcraft_engine_app::session();
        let l = families(&s.execute("parts.library", &json!({})).unwrap());
        assert!(l.len() >= 7, "{}", l.len());
        for f in &l {
            for (size, row) in &f.sizes {
                for key in row
                    .as_object()
                    .into_iter()
                    .flat_map(|o| o.keys())
                    .filter(|k| !matches!(k.as_str(), "size" | "default_length" | "default_size" | "in_standard"))
                {
                    let label = dimension_label(key).map(solidcraft_ui_text::tr_by_id);
                    assert!(
                        label.is_some_and(|l| l.starts_with(char::is_uppercase) && !l.contains('_') && !l.starts_with("parts.")),
                        "{} {size}: {key} is labelled {label:?}",
                        f.name
                    );
                }
            }
        }
    }
}

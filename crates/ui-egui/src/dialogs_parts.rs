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
    /// The length typed in, used when `length` is the entry after the family's lengths (#33242).
    pub typed_length: String,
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
            Kind::Part(Pt {
                family: 0,
                size: 0,
                length: None,
                typed_length: String::new(),
                name: String::new(),
                lib: None,
                flip: false,
                modeled: false,
            }),
            vec![SelInput::new("parts.holes", FACES | EDGES, true)],
        )
    })
}

fn library(app: &mut SolveApp) -> Vec<Family> {
    app.session.execute("parts.library", &json!({})).map(|v| families(&v)).unwrap_or_default()
}

/// The insert command's parameters for the hole picks: one part seated in each.
/// `scale` is the design's length unit per millimetre, for a length typed without a unit.
pub fn insert_params(lib: &[Family], k: &Pt, holes: &[Sel], scale: f64) -> Result<Value, String> {
    let f = lib.get(k.family).ok_or("the parts library is empty")?;
    if chosen_length(f, k.length, &k.typed_length, scale).is_err() {
        return Err(tr!("parts.length_unread").to_string());
    }
    let mut p = part_recipe(f, k.size, k.length, &k.typed_length, scale).ok_or("pick a size")?;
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

/// The Length list's entry in use: a listed length, or the entry after them, for a typed length
/// (#33242). With none chosen, the size's default.
fn selected_length(f: &Family, size: usize, selected: Option<usize>) -> Option<usize> {
    f.lengths.as_ref().map(|ls| selected.filter(|i| *i <= ls.len()).unwrap_or_else(|| default_length(f, size, ls)))
}

/// Whether the Length list stands on its last entry, the one for a typed length.
fn current_length_is_typed(f: &Family, size: usize, selected: Option<usize>) -> bool {
    f.lengths.as_ref().is_some_and(|ls| selected_length(f, size, selected) == Some(ls.len()))
}

/// The longest length `parts.insert` builds (mm).
const MAX_TYPED_LENGTH: f64 = 2000.0;

/// A length typed into the dialog, in millimetres. A bare number is in the family's unit: inches
/// for an inch family, else the design's unit (`scale` of them per millimetre). A unit written
/// with it is honoured ("150 mm", "6 in"). None when it does not read as a length the command
/// builds.
fn typed_length_mm(f: &Family, text: &str, scale: f64) -> Option<f64> {
    let scale = if f.system == "inch" { 1.0 / 25.4 } else { scale };
    crate::prefs::parse_length_mm(text, scale).filter(|mm| *mm > 0.0 && *mm <= MAX_TYPED_LENGTH)
}

/// The length chosen: `Ok(None)` for a family without lengths, the listed length, or the typed
/// one. `Err` when the typed entry is chosen and its text is not a length.
fn chosen_length(f: &Family, length: Option<usize>, typed: &str, scale: f64) -> Result<Option<f64>, ()> {
    let (Some(ls), Some(i)) = (f.lengths.as_ref(), length) else { return Ok(None) };
    match ls.get(i) {
        Some(mm) => Ok(Some(*mm)),
        None => typed_length_mm(f, typed, scale).map(Some).ok_or(()),
    }
}

/// The catalog selection shared by the insert command and its preview. None when there is no
/// such size, or the length typed in is not one.
fn part_recipe(f: &Family, size: usize, length: Option<usize>, typed: &str, scale: f64) -> Option<Value> {
    let (size, _) = f.sizes.get(size)?;
    let mut params = json!({"family": f.id, "size": size});
    if let Some(mm) = chosen_length(f, length, typed, scale).ok()? {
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
    let scale = crate::prefs::unit_scale(&app.session.doc.units).0;
    let Some(mut recipe) = part_recipe(f, k.size, selected_length(f, k.size, k.length), &k.typed_length, scale) else { return };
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
    let lengths: Vec<_> = f.lengths.iter().flatten().map(|mm| length_label(app, &f.id, *mm)).collect();
    // After the listed lengths comes one more entry, for a length typed in (#33242).
    let length_names: Vec<_> = lengths.iter().map(String::as_str).chain(std::iter::once(tr!("parts.length_other"))).collect();
    let scale = crate::prefs::unit_scale(&app.session.doc.units).0;
    let typed = current_length_is_typed(f, k.size, k.length);
    let unread = typed && !k.typed_length.trim().is_empty() && typed_length_mm(f, &k.typed_length, scale).is_none();
    let typed_hint = if f.system == "inch" { "10 in" } else { "150 mm" };
    let current_length = selected_length(f, k.size, k.length);
    let resource = part_recipe(f, k.size, current_length, &k.typed_length, scale).as_ref().map(preview_resource).unwrap_or_default();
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
    if typed {
        fields.push(Field::text("pt_len_typed", tr!("parts.length_typed"), &mut k.typed_length, typed_hint));
        if unread {
            fields.push(Field::error_status("pt_len_unread", tr!("parts.length_unread")));
        }
    }
    fields.extend(thread_fields(f, &mut k.modeled));
    fields.push(Field::toggle("pt_flip", "Flip", &mut k.flip).target("sketch_palette:toggle:pt_flip"));
    fields.push(Field::text("name", "Name", &mut k.name, tr!("parts.automatic_name")));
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
        .filter(|(key, _)| !matches!(key.as_str(), "size" | "default_length" | "default_size" | "in_standard"))
        .map(|(key, value)| {
            let label = dimension_label(key).map_or_else(|| key.replace('_', " "), str::to_string);
            let value = value.as_f64().map(|mm| crate::prefs::show_mm(app, mm, 1)).unwrap_or_else(|| value.to_string());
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
    let p = insert_params(&lib, k, inputs.first().map_or(&[][..], |i| &i.items), crate::prefs::unit_scale(&app.session.doc.units).0)?;
    // The toolbar's command when the engine has it (same parameters).
    let id = if solidcraft_engine::find_command("parts.fastener").is_some() { "parts.fastener" } else { "parts.insert" };
    Ok(vec![(id.into(), p)])
}

/// The message a size's dimension is labelled with, by its key in the library: "Head height",
/// not `head_height`. A key the library adds later shows as it is until it has one here.
fn dimension_label(key: &str) -> Option<&'static str> {
    Some(match key {
        "across_flats" => "parts.dimension.across_flats",
        "bore" => "parts.dimension.bore",
        "boundary" => "parts.dimension.boundary",
        "d" => "parts.dimension.d",
        "dog_diameter" => "parts.dimension.dog_diameter",
        "dog_length" => "parts.dimension.dog_length",
        "free_height" => "parts.dimension.free_height",
        "head_diameter" => "parts.dimension.head_diameter",
        "head_height" => "parts.dimension.head_height",
        "height" => "parts.dimension.height",
        "id_chamfer" => "parts.dimension.id_chamfer",
        "inner" => "parts.dimension.inner",
        "max_round_length" => "parts.dimension.max_round_length",
        "od_chamfer" => "parts.dimension.od_chamfer",
        "outer" => "parts.dimension.outer",
        "pitch" => "parts.dimension.pitch",
        "point_flat_diameter" => "parts.dimension.point_flat_diameter",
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
        let k = Pt { family: 0, size: 1, length: Some(2), typed_length: String::new(), name: String::new(), lib: None, flip: false, modeled: false };
        let hole = Sel::Face { body: "Body1".into(), index: 3, point: Vec3::new(5.0, 0.0, 10.0) };
        let p = insert_params(&l, &k, std::slice::from_ref(&hole), 1.0).unwrap();
        assert_eq!(
            p,
            json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20.0, "picks": [{"type": "face", "body": "Body1", "index": 3, "point": [5.0, 0.0, 10.0]}]})
        );
        let rim = Sel::Edge { body: "Body1".into(), index: 7, point: Vec3::new(25.0, 0.0, 10.0) };
        let p = insert_params(&l, &k, &[hole, rim], 1.0).unwrap();
        assert_eq!(
            p["picks"],
            json!([
                {"type": "face", "body": "Body1", "index": 3, "point": [5.0, 0.0, 10.0]},
                {"type": "edge", "body": "Body1", "index": 7, "point": [25.0, 0.0, 10.0]},
            ])
        );
        assert!(p.get("point").is_none());
        let k = Pt {
            family: 1,
            size: 0,
            length: None,
            typed_length: String::new(),
            name: "Front bearing".into(),
            lib: None,
            flip: false,
            modeled: false,
        };
        let p = insert_params(&l, &k, &[], 1.0).unwrap();
        assert_eq!(p["point"], json!([0.0, 0.0, 0.0]));
        assert_eq!(p["name"], "Front bearing");
        assert!(p.get("length").is_none());
        assert!(insert_params(&[], &k, &[], 1.0).is_err());
    }

    /// #33242: the Length list ends with an entry for a typed length. A bare number is in the
    /// design's unit, or in inches for an inch family; a unit written with it is honoured; text
    /// that is no length the command builds stops OK with a message, and a listed length is
    /// untouched by what was typed.
    #[test]
    fn a_typed_length_is_inserted() {
        let mut l = lib();
        let other = l[0].lengths.as_ref().map_or(0, Vec::len);
        let pt = |typed: &str, length: usize| Pt {
            family: 0,
            size: 1,
            length: Some(length),
            typed_length: typed.into(),
            name: String::new(),
            lib: None,
            flip: false,
            modeled: false,
        };
        assert_eq!(selected_length(&l[0], 1, Some(other)), Some(other));
        assert!(current_length_is_typed(&l[0], 1, Some(other)) && !current_length_is_typed(&l[0], 1, Some(2)));
        let length = |l: &[Family], typed: &str, scale: f64| insert_params(l, &pt(typed, other), &[], scale).map(|p| p["length"].as_f64());
        assert_eq!(length(&l, "150", 1.0), Ok(Some(150.0)));
        assert_eq!(length(&l, " 15 cm ", 1.0), Ok(Some(150.0)));
        // A design in inches: a bare number is inches, millimetres can still be written.
        assert_eq!(length(&l, "2", 1.0 / 25.4), Ok(Some(50.8)));
        assert_eq!(length(&l, "150 mm", 1.0 / 25.4), Ok(Some(150.0)));
        for unread in ["", "long", "0", "-5", "2001", "45 deg"] {
            assert!(length(&l, unread, 1.0).is_err(), "{unread}");
            assert!(part_recipe(&l[0], 1, Some(other), unread, 1.0).is_none(), "{unread}");
        }
        assert_eq!(insert_params(&l, &pt("150", 2), &[], 1.0).map(|p| p["length"].as_f64()), Ok(Some(20.0)));
        // An inch family in a millimetre design: a bare number is inches.
        l[0].system = "inch".into();
        assert_eq!(length(&l, "10", 1.0), Ok(Some(254.0)));
        assert_eq!(length(&l, "1/2", 1.0), Ok(Some(12.7)));
    }

    /// #16688: Flip turns the part over where it sits, in a hole picked and at the origin.
    /// Unticked, the command is not asked to flip.
    #[test]
    fn flip_turns_the_part_over_where_it_sits() {
        let l = lib();
        let hole = Sel::Face { body: "Body1".into(), index: 3, point: Vec3::new(5.0, 0.0, 10.0) };
        let k = Pt { family: 0, size: 1, length: Some(2), typed_length: String::new(), name: String::new(), lib: None, flip: true, modeled: false };
        let p = insert_params(&l, &k, std::slice::from_ref(&hole), 1.0).unwrap();
        assert_eq!(
            p,
            json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20.0, "picks": [{"type": "face", "body": "Body1", "index": 3, "point": [5.0, 0.0, 10.0]}], "flip": true})
        );
        let p = insert_params(&l, &k, &[], 1.0).unwrap();
        assert_eq!(p["flip"], true, "{p}");
        let p = insert_params(&l, &Pt { flip: false, ..k }, std::slice::from_ref(&hole), 1.0).unwrap();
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
        let k = Pt { family: washer, size: 0, length: None, typed_length: String::new(), name: String::new(), lib: None, flip: false, modeled: true };
        assert!(insert_params(&l, &k, &[], 1.0).unwrap().get("thread").is_none());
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

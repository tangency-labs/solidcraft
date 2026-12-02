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
use crate::tool_form::{Field, render};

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
pub(crate) fn thread_row(ui: &mut egui::Ui, f: &Family, modeled: &mut bool) {
    if !f.threaded {
        *modeled = false;
        return;
    }
    render(ui, [Field::toggle("pt_modeled", "Modeled thread", modeled)]);
    if *modeled {
        render(ui, [Field::hint("parts_modeled", tr!("parts.thread.modeled_hint"))]);
    }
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
    /// The (family, size, length) the picture shows (the texture is kept in egui's memory).
    pub picture: Option<(usize, usize, Option<usize>)>,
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
            Kind::Part(Pt { family: 0, size: 0, length: None, name: String::new(), picture: None, lib: None, flip: false, modeled: false }),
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
    let (size, _) = f.sizes.get(k.size).ok_or("pick a size")?;
    let mut p = json!({"family": f.id, "size": size});
    if let Some(l) = k.length.and_then(|i| f.lengths.as_ref().and_then(|ls| ls.get(i))) {
        p["length"] = json!(l);
    }
    if f.threaded && k.modeled {
        p["thread"] = json!("modeled");
    }
    let at: Vec<Value> = holes
        .iter()
        .filter_map(|h| match h {
            Sel::Face { point, .. } | Sel::Edge { point, .. } => Some(json!([point.x, point.y, point.z])),
            _ => None,
        })
        .collect();
    match at.len() {
        0 => {
            p["point"] = json!([0.0, 0.0, 0.0]);
            p["direction"] = json!([0.0, 0.0, 1.0]);
        }
        // One hole keeps the single pick's form.
        1 => p["at"] = at.into_iter().next().unwrap_or(Value::Null),
        _ => p["at"] = Value::Array(at),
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

/// A picture of the part alone.
fn picture(p: &Value) -> Option<crate::ui_kit::PreviewImage> {
    let mut s = Session::default();
    let mut q = p.clone();
    if let Value::Object(m) = &mut q {
        // The picture shows the part itself, head up, and its shape: a thread cut into it takes
        // seconds and shows little at this size.
        m.remove("flip");
        m.remove("thread");
        m.remove("at");
        m.insert("point".into(), json!([0.0, 0.0, 0.0]));
        m.insert("direction".into(), json!([0.0, 0.0, 1.0]));
    }
    s.execute("parts.insert", &q).ok()?;
    crate::home::thumbnail(&s)
}

/// The dialog's rows.
pub fn rows(app: &mut SolveApp, ui: &mut egui::Ui, k: &mut Pt, inputs: &[SelInput]) -> bool {
    let lib = match &k.lib {
        Some(l) => l.clone(),
        None => {
            let l = library(app);
            k.lib = Some(l.clone());
            l
        }
    };
    if lib.is_empty() {
        render(ui, [Field::hint("parts_unavailable", solidcraft_ui_text::tr_label("the parts library is not available"))]);
        return false;
    }
    // The Unit system list picks metric or inch; Type lists that system's families. The system
    // shown is the chosen family's, so a new system moves the choice to its first family.
    let current = lib.get(k.family).map_or("metric", |f| f.system.as_str());
    let mut system = SYSTEMS.iter().position(|s| s.0 == current).unwrap_or(0);
    let was_system = system;
    render(ui, [Field::choice("pt_system", "Unit system", &mut system, &SYSTEMS.map(|s| s.1))]);
    let system_id = SYSTEMS.get(system).map_or("metric", |s| s.0);
    if system != was_system
        && let Some(first) = lib.iter().position(|f| f.system == system_id)
    {
        k.family = first;
        k.size = lib.get(first).map_or(0, default_size);
        k.length = None;
    }
    let shown: Vec<usize> = (0..lib.len()).filter(|i| lib.get(*i).is_some_and(|f| f.system == system_id)).collect();
    let names: Vec<String> = shown
        .iter()
        .filter_map(|i| lib.get(*i))
        .map(|f| if f.standard.is_empty() { family_name(f) } else { format!("{} ({})", family_name(f), f.standard) })
        .collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut pick = shown.iter().position(|i| *i == k.family).unwrap_or(0);
    let before = pick;
    render(ui, [Field::choice("pt_family", "Type", &mut pick, &refs)]);
    if pick != before
        && let Some(i) = shown.get(pick)
    {
        k.family = *i;
        k.size = lib.get(*i).map_or(0, default_size);
        k.length = None;
    }
    let Some(f) = lib.get(k.family) else { return false };
    let sizes: Vec<&str> = f.sizes.iter().map(|s| s.0.as_str()).collect();
    let was_size = k.size;
    render(ui, [Field::choice("pt_size", "Size", &mut k.size, &sizes)]);
    // Each size has a default length of its own, so a new size resolves the Length list again.
    if k.size != was_size {
        k.length = None;
    }
    if let Some(ls) = &f.lengths {
        let labels: Vec<String> = ls.iter().map(|l| length_label(app, &f.id, *l)).collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut i = k.length.unwrap_or_else(|| default_length(f, k.size, ls));
        render(ui, [Field::choice("pt_len", "Length", &mut i, &refs)]);
        k.length = Some(i);
    }
    thread_row(ui, f, &mut k.modeled);
    render(ui, [Field::toggle("pt_flip", "Flip", &mut k.flip).target("sketch_palette:toggle:pt_flip")]);
    render(
        ui,
        [Field::content("name", crate::tool_form::Content::Text { label: "Name", value: &mut k.name, placeholder: tr!("parts.automatic_name") })],
    );
    // The part, and its table values.
    let key = (k.family, k.size, k.length);
    if k.picture != Some(key) {
        let image = insert_params(&lib, k, &[]).ok().and_then(|p| picture(&p));
        crate::tool_form::register_model_preview(ui.ctx(), "sc_part_picture", image);
        k.picture = Some(key);
    }
    render(
        ui,
        [Field::accessory(
            "parts_picture",
            crate::tool_form::Accessory::ModelPreview { resource: "sc_part_picture", fallback: solidcraft_ui_text::tr_label("no picture") },
        )
        .target("dialog:part_picture")],
    );
    if let Some((_, row)) = f.sizes.get(k.size)
        && let Some(o) = row.as_object()
    {
        // `default_length` picks the Length list's opening value; it is not a dimension.
        // `default_size` only picks where the Size list opens; `in_standard` is said in words below
        // the table.
        for (key, v) in o.iter().filter(|(key, _)| !matches!(key.as_str(), "size" | "default_length" | "default_size" | "in_standard")) {
            let label = dimension_label(key).map_or_else(|| key.replace('_', " "), str::to_string);
            let value = v.as_f64().map(|x| crate::prefs::show_mm(app, x, 1)).unwrap_or_else(|| v.to_string());
            render(ui, [Field::value(key, &label, &value)]);
        }
    }
    let mut hints = Vec::new();
    if f.sizes.get(k.size).is_some_and(|(_, row)| row.get("in_standard") == Some(&Value::Bool(false))) {
        hints.push(Field::hint("parts_not_in_standard", tr!("parts.size_not_in_standard")));
    }
    if inputs.first().is_some_and(|i| i.items.is_empty()) {
        hints.push(Field::hint("parts_placement", tr!("parts.placement_hint")));
    }
    render(ui, hints);
    false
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

/// The message a size's dimension is labelled with, by its key in the library: "Head height",
/// not `head_height`. A key the library adds later shows as it is until it has one here.
fn dimension_label(key: &str) -> Option<&'static str> {
    Some(match key {
        "across_flats" => "parts.dimension.across_flats",
        "bore" => "parts.dimension.bore",
        "d" => "parts.dimension.d",
        "head_diameter" => "parts.dimension.head_diameter",
        "head_height" => "parts.dimension.head_height",
        "height" => "parts.dimension.height",
        "inner" => "parts.dimension.inner",
        "outer" => "parts.dimension.outer",
        "pitch" => "parts.dimension.pitch",
        "socket" => "parts.dimension.socket",
        "socket_depth" => "parts.dimension.socket_depth",
        "thickness" => "parts.dimension.thickness",
        "width" => "parts.dimension.width",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::api::record::Vec3;

    fn lib() -> Vec<Family> {
        families(&json!({"families": [
            {"family": "socket_head_cap_screw", "name": "Socket Head Cap Screw", "standard": "ISO 4762",
             "sizes": [{"size": "M5", "head_diameter": 8.5, "default_length": 16},
                       {"size": "M6", "head_diameter": 10, "default_length": 20}], "lengths": [10, 16, 20]},
            {"family": "bearing", "name": "Deep Groove Ball Bearing", "standard": "", "sizes": [{"size": "608", "bore": 8}], "lengths": null},
        ]}))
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
            let frame = ctx
                .run_ui(egui::RawInput { screen_rect: Some(screen), time: Some(index as f64 / 60.), events, ..Default::default() }, |ui| {
                    dialogs::show(&mut app, ui.ctx())
                });
            ui_kit::test_textures_update(&mut textures, &frame.textures_delta);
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
        let l = families(&solidcraft_engine::Session::default().execute("parts.library", &json!({})).unwrap());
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
        let l = families(&solidcraft_engine::Session::default().execute("parts.library", &json!({})).unwrap_or_default());
        let opens = |id: &str| l.iter().find(|f| f.id == id).and_then(|f| f.sizes.get(default_size(f))).map(|s| s.0.clone());
        for id in ["button_head_cap_screw", "countersunk_socket_screw", "set_screw"] {
            assert_eq!(opens(id).as_deref(), Some("M3"), "{id}");
        }
        assert_eq!(opens("socket_head_cap_screw").as_deref(), Some("M2"));
        assert_eq!(default_size(&lib()[1]), 0, "a family that marks none opens on its first size");
    }

    /// A hole pick seats the part (`at`), several picks seat it in each hole (#9341); without one
    /// it goes to the origin along Z.
    #[test]
    fn insert_params_for_picks() {
        let l = lib();
        let k = Pt { family: 0, size: 1, length: Some(2), name: String::new(), picture: None, lib: None, flip: false, modeled: false };
        let hole = Sel::Face { body: "Body1".into(), index: 3, point: Vec3::new(5.0, 0.0, 10.0) };
        let p = insert_params(&l, &k, std::slice::from_ref(&hole)).unwrap();
        assert_eq!(p, json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20.0, "at": [5.0, 0.0, 10.0]}));
        let rim = Sel::Edge { body: "Body1".into(), index: 7, point: Vec3::new(25.0, 0.0, 10.0) };
        let p = insert_params(&l, &k, &[hole, rim]).unwrap();
        assert_eq!(p["at"], json!([[5.0, 0.0, 10.0], [25.0, 0.0, 10.0]]));
        assert!(p.get("point").is_none());
        let k = Pt { family: 1, size: 0, length: None, name: "Front bearing".into(), picture: None, lib: None, flip: false, modeled: false };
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
        let k = Pt { family: 0, size: 1, length: Some(2), name: String::new(), picture: None, lib: None, flip: true, modeled: false };
        let p = insert_params(&l, &k, std::slice::from_ref(&hole)).unwrap();
        assert_eq!(p, json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20.0, "at": [5.0, 0.0, 10.0], "flip": true}));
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
        let l = families(&solidcraft_engine::Session::default().execute("parts.library", &json!({})).unwrap());
        let washer = l.iter().position(|f| f.id == "washer").unwrap();
        let k = Pt { family: washer, size: 0, length: None, name: String::new(), picture: None, lib: None, flip: false, modeled: true };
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

    /// Every dimension the library gives for a size is labelled in words, in each family.
    #[test]
    fn every_library_dimension_has_a_label_in_words() {
        crate::i18n::install();
        let mut s = solidcraft_engine::Session::default();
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

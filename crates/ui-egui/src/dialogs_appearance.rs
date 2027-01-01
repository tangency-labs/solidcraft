//! The Appearance dialog: library swatches (named looks), the looks in this design, a colour
//! picker with opacity, and the objects to apply to (bodies, faces, features or components:
//! [`crate::appearance_targets`]). A swatch dragged onto a
//! body or face in the viewport, or onto a body's row in the Browser, applies at once; Apply
//! (and OK) gives the picked objects the current look.

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Accessory, Content, Field, Numeric, Swatch};
use serde_json::{Value, json};
use solidcraft_engine::doc::emissive::Emissive;
use solidcraft_engine::doc::pbr_appearance::PbrParameters;
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_engine::{Sel, StepId};
use std::sync::{Arc, Weak};

use crate::SolveApp;
use crate::appearance_targets::{self, ApplyTo};
use crate::dialogs::Kind;
use crate::selection::SelInput;
use crate::viewport::Hit;

/// A named look: colour and opacity.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub preset: Option<PresetMetadata>,
    pub name: String,
    pub category: String,
    pub color: [u8; 3],
    pub opacity: f64,
    pub pbr: Option<PbrParameters>,
    /// Its glow: kept through the dialog, which has no control for it yet.
    pub emissive: Option<Emissive>,
}

/// Transient library admission metadata, never saved as a second catalog.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetMetadata {
    pub id: String,
    pub available: bool,
    pub requirements: Vec<String>,
    pub preview_note: String,
}

fn library_look(x: &Value) -> Option<Look> {
    let preset = if let Some(id) = x.get("id") {
        let id = id.as_str()?;
        let note = x.get("preview_note")?.as_str()?;
        let requirements = x.get("requirements")?.as_array()?;
        if id.is_empty() || id.len() > 128 || note.len() > 1024 || requirements.len() > 8 {
            return None;
        }
        let requirements = requirements
            .iter()
            .map(|value| {
                let value = value.as_str()?;
                (value.len() <= 128).then(|| value.to_string())
            })
            .collect::<Option<Vec<_>>>()?;
        Some(PresetMetadata { id: id.to_string(), available: x.get("available")?.as_bool()?, requirements, preview_note: note.to_string() })
    } else {
        None
    };
    Some(Look {
        preset,
        name: x.get("name")?.as_str()?.to_string(),
        category: match x.get("category").and_then(Value::as_str).unwrap_or("Library") {
            "wood" => "Wood",
            "metal" => "Metal",
            "plastic" => "Plastic",
            "glass" => "Glass",
            "solar" => "Solar",
            "regolith" => "Regolith",
            other => other,
        }
        .to_string(),
        color: parse_color(x.get("color")?)?,
        opacity: x.get("opacity").and_then(Value::as_f64).unwrap_or(1.0),
        pbr: x.get("pbr").and_then(|p| serde_json::from_value(p.clone()).ok()),
        emissive: x.get("emissive").and_then(parse_emissive),
    })
}

/// The glow of a look as the appearance commands report it.
pub(crate) fn parse_emissive(x: &Value) -> Option<Emissive> {
    Emissive::new(parse_color(x.get("color")?)?, x.get("strength")?.as_f64()?).ok().flatten()
}

/// A glow as the appearance commands take and report it.
fn emissive_json(glow: Emissive) -> Value {
    json!({"color": hex(glow.color()), "strength": glow.strength()})
}

/// Adds the glow to a look's parameters; without one they stay as they are, which gives no glow.
pub(crate) fn add_emissive(params: &mut Value, emissive: Option<Emissive>) {
    if let Some(glow) = emissive {
        params["emissive"] = emissive_json(glow);
    }
}

fn choose_look(k: &mut Ap, look: &Look) -> Result<(), String> {
    if let Some(preset) = &look.preset
        && !preset_available(look)
    {
        return Err(format!("{}: {} ({})", look.name, preset.preview_note, preset.requirements.join(", ")));
    }
    k.color = look.color;
    k.opacity = look.opacity;
    k.pbr = look.pbr;
    k.emissive = look.emissive;
    if let Some(parameters) = look.pbr {
        k.opaque_parameters = parameters;
    } else {
        k.translucent_opacity = look.opacity;
    }
    k.look = Some(look.name.clone());
    k.preset_id = look.preset.as_ref().map(|p| p.id.clone());
    k.note = look.preset.as_ref().map(|p| p.preview_note.clone()).filter(|note| !note.is_empty());
    k.remove_override = false;
    Ok(())
}

/// Whether a library swatch shows as the dialog's look: the whole look matches, not only its
/// name, so an imported "Steel - Satin" in another colour does not light up the library's (#14856).
fn library_swatch_picked(k: &Ap, l: &Look) -> bool {
    k.look.as_deref() == Some(l.name.as_str()) && k.color == l.color && k.opacity == l.opacity && k.pbr == l.pbr && k.emissive == l.emissive
}

fn preset_available(look: &Look) -> bool {
    look.preset.as_ref().is_none_or(|preset| {
        preset.available
            && preset.requirements.len() == 1
            && preset.requirements.first().is_some_and(|requirement| requirement == "opaque_pbr")
            && look.pbr.is_some()
            && look.opacity == 1.0
    })
}

/// Editing leaves a literal owned label, with no live recipe selection.
fn detach_preset(k: &mut Ap) {
    k.preset_id = None;
}

fn matches_library_filter(look: &Look, category: Option<&str>, query: &str, only_available: bool) -> bool {
    category.is_none_or(|category| look.category == category)
        && (look.name.to_lowercase().contains(query) || look.preset.as_ref().is_some_and(|p| p.id.to_lowercase().contains(query)))
        && (!only_available || preset_available(look))
}

/// The Library choice that shows the looks marked as favorites; after it, the categories.
pub(crate) const FAVORITES: usize = 1;

/// The id a favorite look is kept under in `Prefs::render_library_favorites`, as the Render
/// library and `appearance.favorite` key it (`render_workspace_library::appearance_id`): a preset's
/// id, else the look's name, colour, opacity, surface response and, when it has one, glow.
pub(crate) fn favorite_id(look: &Look) -> String {
    match (&look.preset, look.emissive) {
        (Some(preset), _) => preset.id.clone(),
        (None, Some(glow)) => json!([look.name, hex(look.color), look.opacity, look.pbr, emissive_json(glow)]).to_string(),
        (None, None) => json!([look.name, hex(look.color), look.opacity, look.pbr]).to_string(),
    }
}

/// The looks of `lib` and of the loaded local library that are marked as favorites.
pub(crate) fn favorites(app: &SolveApp, lib: Vec<Look>, k: &Ap) -> Vec<Look> {
    let marked = |look: &Look| app.preferences.render_library_favorites.contains(&("appearances".to_owned(), favorite_id(look)));
    lib.into_iter().chain(crate::dialogs_library::local_looks(k)).filter(marked).collect()
}

/// Built-in looks, used until the engine offers a library (`appearance.library`).
pub(crate) fn builtin() -> Vec<Look> {
    let l = |cat: &str, name: &str, c: [u8; 3], o: f64| Look {
        preset: None,
        name: name.into(),
        category: cat.into(),
        color: c,
        opacity: o,
        pbr: None,
        emissive: None,
    };
    vec![
        l("Metal", "Aluminum - Satin", [196, 199, 204], 1.0),
        l("Metal", "Steel - Brushed", [160, 164, 170], 1.0),
        l("Metal", "Stainless Steel", [182, 186, 190], 1.0),
        l("Metal", "Brass", [196, 160, 80], 1.0),
        l("Metal", "Copper", [184, 115, 72], 1.0),
        l("Metal", "Chrome", [222, 226, 232], 1.0),
        l("Metal", "Anodized Black", [42, 44, 48], 1.0),
        l("Plastic", "ABS - White", [236, 236, 232], 1.0),
        l("Plastic", "ABS - Black", [34, 34, 36], 1.0),
        l("Plastic", "ABS - Grey", [128, 130, 134], 1.0),
        l("Plastic", "Polycarbonate - Clear", [210, 226, 240], 0.35),
        l("Plastic", "Nylon - Natural", [228, 222, 204], 1.0),
        l("Plastic", "Rubber - Black", [26, 26, 26], 1.0),
        l("Paint", "Paint - Red", [196, 40, 36], 1.0),
        l("Paint", "Paint - Orange", [232, 120, 30], 1.0),
        l("Paint", "Paint - Yellow", [236, 196, 40], 1.0),
        l("Paint", "Paint - Green", [52, 140, 72], 1.0),
        l("Paint", "Paint - Blue", [36, 92, 180], 1.0),
        l("Paint", "Paint - Purple", [112, 64, 156], 1.0),
        l("Wood", "Oak", [190, 150, 100], 1.0),
        l("Wood", "Walnut", [110, 76, 50], 1.0),
        l("Glass", "Glass - Clear", [220, 236, 244], 0.25),
        l("Glass", "Glass - Smoked", [90, 96, 104], 0.5),
    ]
}

/// The library: the engine's when it has one, else the built-in looks.
pub fn library(app: &mut SolveApp) -> Vec<Look> {
    let from_engine = app.session.execute("appearance.library", &json!({})).ok().and_then(|v| {
        let list = v.get("appearances").or(v.get("library")).unwrap_or(&v).as_array()?.clone();
        let looks: Vec<Look> = list.iter().filter_map(library_look).collect();
        (!looks.is_empty()).then_some(looks)
    });
    from_engine.unwrap_or_else(builtin)
}

/// "#rrggbb" (the `#` may be left out) or [r, g, b].
pub fn parse_color(v: &Value) -> Option<[u8; 3]> {
    if let Some(s) = v.as_str() {
        let s = s.trim();
        return solidcraft_color::hex::parse_digits(s.strip_prefix('#').unwrap_or(s)).and_then(|(rgb, alpha)| alpha.is_none().then_some(rgb));
    }
    let a = v.as_array()?;
    let c = |i: usize| a.get(i).and_then(Value::as_u64).filter(|x| *x <= 255).map(|x| x as u8);
    Some([c(0)?, c(1)?, c(2)?])
}

pub fn hex(c: [u8; 3]) -> String {
    solidcraft_color::hex::format(c)
}

#[derive(Clone, Debug)]
pub struct Ap {
    pub preset_id: Option<String>,
    pub only_available: bool,
    pub local: crate::dialogs_library::LocalLibrary,
    /// What the look goes to.
    pub apply_to: ApplyTo,
    /// The faces that show the look of the features picked.
    pub(crate) lit: appearance_targets::Lit,
    pub color: [u8; 3],
    pub opacity: f64,
    pub pbr: Option<PbrParameters>,
    /// The look's glow, given back unchanged with its other values.
    pub emissive: Option<Emissive>,
    translucent_opacity: f64,
    opaque_parameters: PbrParameters,
    /// The look picked last (its name), if the colour came from one.
    pub look: Option<String>,
    /// Library category shown (0: all, [`FAVORITES`]: the favorites, then the categories).
    pub category: usize,
    /// Library names can be searched without changing the selected look.
    pub search: String,
    /// A component from the Browser that is placed nowhere, so there is nothing of it to pick.
    pub component: Option<String>,
    pub remove_override: bool,
    /// The last successful immediate Apply/drop, so OK does not duplicate its undo step.
    pub applied: Option<Value>,
    /// The undo step of the live preview (a swatch or colour change): the next change replaces it
    /// and Cancel takes it back, so OK leaves one undo step.
    pub live: Option<StepId>,
    /// The steps of previews left in place: other edits followed them.
    kept: Vec<StepId>,
    /// What the last drop or Apply did.
    pub note: Option<String>,
    /// The "In This Design" list, kept until the document or its evaluated bodies are replaced.
    used: Option<DesignList>,
}

/// `appearance.list` reads both the document and its evaluated bodies; like the Render
/// workspace's library, the list is tied to their identities (weak, so a closed design can go).
#[derive(Clone, Debug)]
struct DesignList {
    document: Weak<Document>,
    model: Weak<ModelState>,
    looks: Vec<(Look, usize, Vec<String>)>,
}

/// The dialog for the Appearance command.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "appearance.assign").then(|| {
        let doc = &app.session.doc;
        let apply_to = ApplyTo::of_selection(&app.session);
        let state = crate::open_meshing::session_world(&app.session);
        let body_look = |body: &solidcraft_engine::doc::ModelBody| {
            app.session.doc.model_body_look(body).or_else(|| {
                (body.body.paint().is_some() || body.imported.is_some() || body.body.color().is_some()).then(|| {
                    let color =
                        app.session.doc.body_color(body).map(|rgb| rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).unwrap_or([196, 199, 204]);
                    solidcraft_engine::doc::appearance::Look::custom(color, app.session.doc.model_body_opacity(body))
                })
            })
        };
        let existing = app.session.selection.iter().find_map(|sel| match sel {
            Sel::Body { name } => state.body(name).and_then(body_look),
            Sel::Face { body, index, .. } => state
                .body(body)
                .and_then(|b| app.session.doc.face_colors(b).into_iter().find(|(i, _)| i == index).map(|(_, look)| look).or_else(|| body_look(b))),
            Sel::Feature { id } if apply_to == ApplyTo::Features => doc.appearances.features.get(id).cloned(),
            _ => None,
        });
        (
            Kind::Appearance(Ap {
                preset_id: None,
                only_available: false,
                local: Default::default(),
                apply_to,
                lit: Default::default(),
                color: existing.as_ref().map_or([196, 199, 204], |l| l.color),
                opacity: existing.as_ref().map_or(1.0, |l| l.opacity),
                pbr: existing.as_ref().and_then(|l| l.pbr),
                emissive: existing.as_ref().and_then(|l| l.emissive),
                translucent_opacity: existing.as_ref().map_or(1.0, |l| l.opacity),
                opaque_parameters: existing.as_ref().and_then(|l| l.pbr).unwrap_or_default(),
                look: existing.map(|l| l.name),
                category: 0,
                search: String::new(),
                component: None,
                remove_override: false,
                applied: None,
                live: None,
                kept: Vec::new(),
                note: None,
                used: None,
            }),
            vec![apply_to.input()],
        )
    })
}

/// Turns the dialog that just opened to component `id`, as its own menu opens it: to its placement
/// at `path`, or by its name when it is placed nowhere.
pub(crate) fn open_on_component(app: &mut SolveApp, id: u64, path: Option<Vec<u64>>) {
    let doc = &app.session.doc;
    let Some(name) = doc.components.iter().find(|c| c.id == id).map(|c| c.name.clone()) else { return };
    let Some(d) = app.dialog.as_mut() else { return };
    let Kind::Appearance(k) = &mut d.kind else { return };
    if let Some(look) = doc.appearances.components.get(&id) {
        k.color = look.color;
        k.opacity = look.opacity;
        k.pbr = look.pbr;
        k.emissive = look.emissive;
        k.look = Some(look.name.clone());
    }
    match path.zip(d.inputs.first_mut()) {
        Some((path, input)) => {
            k.apply_to = ApplyTo::Components;
            *input = k.apply_to.input();
            input.items = vec![Sel::Occurrence { path }];
        }
        None => k.component = Some(name),
    }
}

/// The command giving `targets` (bodies, faces, features or placed components) a look.
pub(crate) fn apply_params(
    doc: &Document,
    targets: &[Sel],
    color: [u8; 3],
    opacity: f64,
    look: Option<&str>,
    pbr: Option<PbrParameters>,
) -> Option<Value> {
    let bodies: Vec<String> = targets.iter().filter_map(|x| if let Sel::Body { name } = x { Some(name.clone()) } else { None }).collect();
    let faces: Vec<Value> = targets
        .iter()
        .filter_map(|x| if let Sel::Face { body, point, .. } = x { Some(json!({"body": body, "point": [point.x, point.y, point.z]})) } else { None })
        .collect();
    let features: Vec<u64> = targets.iter().filter_map(|x| if let Sel::Feature { id } = x { Some(*id) } else { None }).collect();
    // Two placements of a component are one target.
    let components: std::collections::BTreeSet<u64> =
        targets.iter().filter_map(|x| if let Sel::Occurrence { path } = x { appearance_targets::component_at(doc, path) } else { None }).collect();
    if bodies.is_empty() && faces.is_empty() && features.is_empty() && components.is_empty() {
        return None;
    }
    let mut p = json!({"color": hex(color), "pbr": pbr});
    if !features.is_empty() {
        p["features"] = json!(features);
    }
    if !components.is_empty() {
        p["components"] = json!(components.iter().map(|id| appearance_targets::component_target(doc, *id)).collect::<Vec<_>>());
    }
    if !bodies.is_empty() {
        p["bodies"] = json!(bodies);
    }
    if !faces.is_empty() {
        p["faces"] = json!(faces);
        // An engine without face looks: their bodies.
        if bodies.is_empty() && solidcraft_engine::find_command("appearance.list").is_none() {
            let mut owners: Vec<String> =
                targets.iter().filter_map(|x| if let Sel::Face { body, .. } = x { Some(body.clone()) } else { None }).collect();
            owners.dedup();
            p["bodies"] = json!(owners);
        }
    }
    p["opacity"] = json!(opacity);
    if let Some(n) = look {
        p["name"] = json!(n);
    }
    Some(p)
}

/// The commands OK runs: the current look on the picked objects (nothing when none are picked).
pub fn commands(doc: &Document, k: &Ap, inputs: &[SelInput]) -> Vec<(String, Value)> {
    // Explicit library material imports only copy definitions. Closing their mode
    // must not also assign an unrelated appearance draft to the selected bodies.
    // Remove override already ran immediately, so it also has no second undo step.
    if k.remove_override || k.local.materials {
        return Vec::new();
    }
    let items = inputs.first().map(|i| i.items.as_slice()).unwrap_or(&[]);
    let p = selected_params(doc, k, items);
    if p.as_ref().is_some_and(|p| k.applied.as_ref() == Some(p)) {
        return Vec::new();
    }
    p.map(|p| vec![("appearance.assign".to_string(), p)]).unwrap_or_default()
}

pub(super) fn selected_params(doc: &Document, k: &Ap, items: &[Sel]) -> Option<Value> {
    let mut p = if let Some(component) = &k.component {
        Some(json!({"components": [component], "color": hex(k.color), "opacity": k.opacity, "name": k.look}))
    } else {
        apply_params(doc, items, k.color, k.opacity, k.look.as_deref(), k.pbr)
    }?;
    // All entry points apply the complete owned response, including explicit clearing.
    p["pbr"] = json!(k.pbr);
    add_emissive(&mut p, k.emissive);
    if let Some(id) = &k.preset_id {
        if let Some(object) = p.as_object_mut() {
            object.remove("name");
        }
        p["appearance"] = json!(id);
    }
    Some(p)
}

/// Removing an override restores the inherited component or material appearance.
fn clear_params(doc: &Document, k: &Ap, items: &[Sel]) -> Option<Value> {
    Some(without_look(selected_params(doc, k, items)?))
}

/// Shared clear form for dialogs and the selection Inspector.
pub(crate) fn without_look(mut p: Value) -> Value {
    if let Some(obj) = p.as_object_mut() {
        obj.remove("appearance");
        obj.remove("name");
        obj.remove("color");
        obj.remove("opacity");
        obj.remove("pbr");
        obj.remove("emissive");
    }
    p
}

/// What a swatch dropped now would land on: what the dialog applies to under the cursor in the
/// viewport (the face, its feature, or its body), or the bodies of the Browser row under it.
fn drop_target(app: &SolveApp, apply_to: ApplyTo) -> Vec<Sel> {
    match &app.viewport.hover {
        Some(Hit::Face { body, index, point }) if apply_to == ApplyTo::Faces => {
            vec![Sel::Face { body: body.clone(), index: *index, point: *point }]
        }
        Some(Hit::Face { body, index, .. }) if apply_to == ApplyTo::Features => {
            appearance_targets::feature_on(&app.session, body, *index).map(|id| Sel::Feature { id }).into_iter().collect()
        }
        Some(Hit::Face { body, .. }) if apply_to == ApplyTo::Components => {
            crate::dialogs::occurrence_path_of_body(&app.session, body).map(|path| Sel::Occurrence { path }).into_iter().collect()
        }
        Some(Hit::Face { body, .. } | Hit::Edge { body, .. } | Hit::Vertex { body, .. }) => vec![Sel::Body { name: body.clone() }],
        _ => app.viewport.hover_bodies.iter().map(|n| Sel::Body { name: n.clone() }).collect(),
    }
}

#[cfg(test)]
thread_local! {
    /// How many times `in_design` ran, for the tests.
    static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The looks in this design (colour, how many items show it, and where it comes from:
/// `assigned`, `material`, `imported`): the engine's list when it has one, else the body colours.
fn in_design(app: &mut SolveApp) -> Vec<(Look, usize, Vec<String>)> {
    in_design_listed(app).0
}

/// `in_design`, and whether the engine's list answered (the body-colour fallback is not worth keeping).
fn in_design_listed(app: &mut SolveApp) -> (Vec<(Look, usize, Vec<String>)>, bool) {
    #[cfg(test)]
    LISTINGS.with(|n| n.set(n.get() + 1));
    if let Ok(v) = app.session.execute("appearance.list", &json!({}))
        && let Some(list) = v.get("in_design").and_then(Value::as_array)
    {
        let count =
            |x: &Value| IN_DESIGN_USERS.iter().filter_map(|k| x.get(*k).and_then(Value::as_array)).map(Vec::len).fold(0, usize::saturating_add);
        let looks = list
            .iter()
            .filter_map(|x| {
                Some((
                    Look {
                        preset: None,
                        name: x.get("name").and_then(Value::as_str).unwrap_or("Custom").to_string(),
                        category: "In This Design".into(),
                        color: parse_color(x.get("color")?)?,
                        opacity: x.get("opacity").and_then(Value::as_f64).unwrap_or(1.0),
                        pbr: x.get("pbr").and_then(|p| serde_json::from_value(p.clone()).ok()),
                        emissive: x.get("emissive").and_then(parse_emissive),
                    },
                    count(x),
                    x.get("sources").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect(),
                ))
            })
            .collect();
        return (looks, true);
    }
    let mut out: Vec<(Look, usize, Vec<String>)> = Vec::new();
    for l in app.session.doc.appearances.bodies.values() {
        let look = Look {
            preset: None,
            name: l.name.clone(),
            category: "In This Design".into(),
            color: l.color,
            opacity: l.opacity,
            pbr: l.pbr,
            emissive: l.emissive,
        };
        match out.iter_mut().find(|(x, ..)| *x == look) {
            Some(e) => e.1 += 1,
            None => out.push((look, 1, vec!["assigned".into()])),
        }
    }
    (out, false)
}

/// `in_design`, asked again only when the document or its evaluated bodies have been replaced.
fn design_looks(app: &mut SolveApp, k: &mut Ap) -> Vec<(Look, usize, Vec<String>)> {
    let same = |app: &SolveApp, kept: &DesignList| {
        kept.document.as_ptr() == Arc::as_ptr(&app.session.doc) && kept.model.as_ptr() == Arc::as_ptr(&app.session.model.state())
    };
    if let Some(kept) = k.used.as_ref().filter(|kept| same(app, kept)) {
        return kept.looks.clone();
    }
    let (looks, listed) = in_design_listed(app);
    // A refused listing is asked again next frame rather than kept as an incomplete list.
    k.used = listed.then(|| {
        // A model-reading command can finish a pending evaluation before it answers.
        let (document, model) = (Arc::downgrade(&app.session.doc), Arc::downgrade(&app.session.model.state()));
        DesignList { document, model, looks: looks.clone() }
    });
    looks
}

/// The lists of an `appearance.list` `in_design` entry that name the items showing its look.
pub(crate) const IN_DESIGN_USERS: [&str; 7] = ["bodies", "faces", "features", "components", "material_bodies", "imported_bodies", "imported_faces"];

/// "Material, imported": where an In This Design look comes from, in the user's language.
pub(crate) fn sources_text(app: &SolveApp, sources: &[String]) -> String {
    let words: Vec<&str> = sources
        .iter()
        .filter_map(|s| match s.as_str() {
            "assigned" => Some(tr!(app, "appearance.source_assigned")),
            "material" => Some(tr!(app, "appearance.source_material")),
            "imported" => Some(tr!(app, "appearance.source_imported")),
            _ => None,
        })
        .collect();
    words.join(", ")
}

/// Replacement pickers share the dialog's design looks and admitted library recipes.
pub(crate) fn replacement_library(app: &mut SolveApp) -> Vec<Look> {
    let mut looks: Vec<_> = in_design(app).into_iter().map(|(look, ..)| look).collect();
    for look in library(app).into_iter().filter(preset_available) {
        let same = |saved: &Look| {
            (&saved.name, saved.color, saved.opacity, saved.pbr, saved.emissive) == (&look.name, look.color, look.opacity, look.pbr, look.emissive)
        };
        if !looks.iter().any(same) {
            looks.push(look);
        }
    }
    looks
}

fn swatch_descriptor(key: String, look: &Look, selected: bool, tip: String) -> Swatch {
    let [r, g, b] = look.color;
    Swatch {
        key,
        rgba: [r, g, b, (look.opacity.clamp(0.0, 1.0) * 255.0) as u8],
        tip,
        selected,
        enabled: preset_available(look),
        target: look.preset.as_ref().map(|p| format!("appearance:preset:{}", p.id)),
    }
}

// Pass the exact appearance snapshot to the existing viewport/browser drop handler.
fn selected_swatches(host: &mut impl ToolBody, k: &mut Ap, chosen: Option<String>, dragged: Option<String>, looks: &[&Look]) {
    let lookup = |key: &str| key.parse::<usize>().ok().and_then(|i| looks.get(i)).copied();
    if let Some(look) = dragged.as_deref().and_then(lookup) {
        host.start_drag(look.clone());
    }
    if let Some(look) = chosen.as_deref().and_then(lookup)
        && let Err(error) = choose_look(k, look)
    {
        k.note = Some(error);
    }
}

/// What the user sets in the dialog: a change of it is previewed on the picked objects.
type LookState = (String, f64, Option<PbrParameters>, Option<Emissive>, Option<String>, Option<String>);

fn look_state(k: &Ap) -> LookState {
    (hex(k.color), k.opacity, k.pbr, k.emissive, k.look.clone(), k.preset_id.clone())
}

/// Shows the look on the picked objects now (as Fusion does): the earlier preview is taken back
/// first, so the whole dialog is one undo step.
fn live_apply(app: &mut SolveApp, k: &mut Ap, picked: &[Sel]) {
    let Some(p) = selected_params(&app.session.doc, k, picked) else { return };
    if k.live.is_some() {
        take_back(app, k);
        k.applied = None;
    }
    let newest = app.session.undo.last().map(|step| step.id);
    k.note = Some(match app.run("appearance.assign", p.clone()) {
        Ok(_) => {
            k.applied = Some(p);
            // An assignment that changed nothing makes no step: there is nothing to take back.
            k.live = app.session.undo.last().map(|step| step.id).filter(|id| Some(*id) != newest);
            "Appearance applied".into()
        }
        Err(e) => e,
    });
}

/// Undo the live preview when Undo would take exactly its step: the newest one of what is in
/// front, the open drawing or the model. Otherwise it would take back something else, so the
/// preview stays.
fn take_back(app: &mut SolveApp, k: &mut Ap) {
    let Some(preview) = k.live.take() else { return };
    let part = app.session.history_part();
    let next = app.session.undo.iter().rev().find(|step| step.part == part).map(|step| step.id);
    if next != Some(preview) || app.run_now("edit.undo", json!({})).is_err() {
        k.kept.push(preview);
    }
}

/// Cancel: takes back the live preview.
pub fn cancelled(app: &mut SolveApp, k: &mut Ap) {
    take_back(app, k);
    // Only while one is still there: it may have been undone by hand since.
    let kept = std::mem::take(&mut k.kept);
    if app.session.undo.iter().any(|step| kept.contains(&step.id)) {
        app.set_status(tr!(app, "appearance.preview_kept").to_owned(), false);
    }
}

/// What Remove override did: whether an appearance was taken off, and what the command says of
/// those it left, such as one that is a feature's.
fn removed_note(app: &SolveApp, restored: bool, reply: &Value) -> String {
    let said = reply.get("notes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    let note = restored.then_some("Inherited appearance restored").into_iter().chain(said).collect::<Vec<_>>().join(". ");
    if note.is_empty() { tr!(app, "appearance.no_override").to_owned() } else { note }
}

/// Previews the look on the picked objects if the user changed it since `before`.
fn live_if_changed(app: &mut SolveApp, k: &mut Ap, inputs: &[SelInput], before: &LookState) {
    if look_state(k) != *before && !k.remove_override && !k.local.materials {
        let picked: Vec<Sel> = inputs.first().map(|i| i.items.clone()).unwrap_or_default();
        if !picked.is_empty() || k.component.is_some() {
            live_apply(app, k, &picked);
        }
    }
}

/// Apply To: bodies, faces, features or components, or the component the Browser handed over that
/// is placed nowhere. It sits above the Objects input, which follows it (#29019).
pub(crate) fn apply_to_row(host: &mut impl ToolBody, k: &mut Ap, inputs: &mut [SelInput], drafts: &mut crate::dialogs::ModeDrafts) {
    if let Some(component) = &k.component {
        let mut switch = false;
        host.show([
            Field::value("target", "Apply To", &format!("Component: {component}")).target(&format!("dialog:cell:Component: {component}")),
            Field::action("switch_target", "Select bodies or faces instead", true, &mut switch),
        ]);
        if switch {
            k.component = None;
        }
    } else {
        let mut mode = ApplyTo::ALL.iter().position(|kind| *kind == k.apply_to).unwrap_or_default();
        host.show([Field::choice("ap_mode", "Apply To", &mut mode, &ApplyTo::ALL.map(ApplyTo::label))]);
        if let Some(chosen) = ApplyTo::ALL.get(mode).filter(|chosen| **chosen != k.apply_to) {
            k.apply_to = *chosen;
            if let Some(input) = inputs.first_mut() {
                drafts.replace_input(input, chosen.input());
            }
        }
    }
}

/// The dialog's rows (after the Objects input); applies drops and Apply at once, and previews a
/// changed look on the picked objects.
pub(crate) fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Ap, inputs: &[SelInput]) -> bool {
    let picked: Vec<Sel> = inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    // Before the look is given: which faces will show it.
    let notes = appearance_targets::notes(app, k, &picked);
    host.show(notes.iter().map(|(key, note)| Field::hint(key, note)));
    let before = look_state(k);
    let previous = (k.color, k.opacity);
    let caption = k.look.clone().unwrap_or_else(|| hex(k.color));
    let pbr = k.pbr.is_some();
    host.show([Field::accessory(
        "colour",
        Accessory::Paint { label: "Colour", rgb: &mut k.color, alpha: (!pbr).then_some(&mut k.opacity), caption: &caption },
    )]);
    if (k.color, k.opacity) != previous {
        detach_preset(k);
        k.look = None;
        k.remove_override = false;
    }
    let opacity = k.opacity;
    let mut enabled = pbr;
    host.show([
        Field::numeric("opacity", Numeric::Continuous("Opacity", &mut k.opacity, 0.0..=1.0)).enabled(!pbr),
        Field::accessory(
            "response",
            Accessory::LabeledToggle {
                label: tr!(app, "appearance.surface_response"),
                caption: tr!(app, "appearance.pbr_opaque"),
                value: &mut enabled,
            },
        )
        .with_help(tr!(app, "appearance.pbr_help"))
        .target("appearance:pbr"),
    ]);
    if k.opacity != opacity {
        detach_preset(k);
        k.remove_override = false;
    }
    if enabled != pbr {
        detach_preset(k);
        if enabled {
            k.translucent_opacity = k.opacity;
            k.opacity = 1.0;
            k.pbr = Some(k.opaque_parameters);
        } else {
            if let Some(parameters) = k.pbr.take() {
                k.opaque_parameters = parameters;
            }
            k.opacity = k.translucent_opacity;
        }
        k.remove_override = false;
    }
    if let Some(parameters) = k.pbr {
        let mut metallic = parameters.metallic();
        let mut roughness = parameters.roughness();
        let mut ior = parameters.dielectric_ior();
        host.show([
            Field::numeric("metallic", Numeric::Number(tr!(app, "appearance.metallic"), &mut metallic, 0.0..=1.0, 0.01, ""))
                .target("appearance:metallic"),
            Field::numeric("roughness", Numeric::Number(tr!(app, "appearance.roughness"), &mut roughness, 0.045..=1.0, 0.01, ""))
                .target("appearance:roughness"),
            Field::numeric("ior", Numeric::Number(tr!(app, "appearance.dielectric_ior"), &mut ior, 1.0..=3.0, 0.01, "")).target("appearance:ior"),
        ]);
        if let Ok(updated) = PbrParameters::new(metallic, roughness, ior)
            && updated != parameters
        {
            detach_preset(k);
            k.pbr = Some(updated);
            k.remove_override = false;
        }
    }
    {
        let has_target = !picked.is_empty() || k.component.is_some();
        let (mut apply, mut remove) = (false, false);
        host.show([
            Field::action("apply_selection", "Apply to selection", has_target, &mut apply),
            Field::action("remove_override", "Remove override", has_target, &mut remove)
                .with_help(solidcraft_ui_text::tr_label("Restore the inherited component or physical material appearance")),
        ]);
        if apply && let Some(p) = selected_params(&app.session.doc, k, &picked) {
            k.remove_override = false;
            if k.applied.as_ref() == Some(&p) {
                k.live = None;
                k.note = Some("Appearance applied".into());
            } else {
                k.note = Some(match app.run("appearance.assign", p.clone()) {
                    Ok(_) => {
                        k.applied = Some(p);
                        k.live = None;
                        "Appearance applied".into()
                    }
                    Err(e) => e,
                });
            }
        }
        if remove && let Some(p) = clear_params(&app.session.doc, k, &picked) {
            let newest = app.session.undo.last().map(|step| step.id);
            k.note = Some(match app.run("appearance.assign", p) {
                Ok(reply) => {
                    k.remove_override = true;
                    k.applied = None;
                    k.live = None;
                    let restored = app.session.undo.last().map(|step| step.id) != newest;
                    removed_note(app, restored, &reply)
                }
                Err(e) => e,
            });
        }
    }
    live_if_changed(app, k, inputs, &before);
    crate::dialogs_library::rows(app, host, k, inputs);
    let before = look_state(k);
    // In this design.
    let used = design_looks(app, k);
    if !used.is_empty() {
        let (mut chosen, mut dragged) = (None, None);
        let items = used
            .iter()
            .enumerate()
            .map(|(i, (look, count, sources))| {
                swatch_descriptor(
                    i.to_string(),
                    look,
                    (k.color, k.opacity, k.pbr, k.emissive) == (look.color, look.opacity, look.pbr, look.emissive),
                    format!("{} · {count} item(s)\n{}", look.name, sources_text(app, sources)),
                )
            })
            .collect();
        let grid = Field::accessory("used_swatches", Accessory::Swatches { items, chosen: &mut chosen, dragged: &mut dragged });
        host.show([Field::accessory(
            "in_design",
            Accessory::CountedSection { label: "In This Design", expanded: true, count: used.len(), children: vec![grid] },
        )]);
        selected_swatches(host, k, chosen, dragged, &used.iter().map(|(look, ..)| look).collect::<Vec<_>>());
    }
    // The library, by category; after All, the looks marked as favorites (#20361).
    let lib = library(app);
    let mut cats: Vec<String> = vec!["All".into(), tr!(app, "appearance.favorites").to_owned()];
    for l in &lib {
        if !cats.contains(&l.category) {
            cats.push(l.category.clone());
        }
    }
    let refs: Vec<&str> = cats.iter().map(String::as_str).collect();
    host.show([
        Field::choice("ap_cat", "Library", &mut k.category, &refs),
        Field::content("ap_search", Content::Filter { label: "Search", query: &mut k.search, placeholder: "Appearance name" })
            .target("appearance:search"),
        Field::toggle("available", tr!(app, "appearance.only_available"), &mut k.only_available),
    ]);
    let lib = if k.category == FAVORITES { favorites(app, lib, k) } else { lib };
    let want = cats.get(k.category).cloned().unwrap_or_default();
    let query = k.search.trim().to_lowercase();
    let shown: Vec<(usize, &Look)> = lib
        .iter()
        .enumerate()
        .filter(|(_, l)| matches_library_filter(l, (k.category > FAVORITES).then_some(want.as_str()), &query, k.only_available))
        .collect();
    if shown.is_empty() {
        host.show([Field::hint("appearances_empty", solidcraft_ui_text::tr_label("No matching appearances"))]);
    }
    let (mut chosen, mut dragged) = (None, None);
    let items = shown
        .iter()
        .map(|(index, look)| {
            let tip = look.preset.as_ref().map_or_else(
                || format!("{} (drag onto a body or face)", look.name),
                |p| format!("{}\n{}\n{}", look.name, p.preview_note, p.requirements.join(", ")),
            );
            swatch_descriptor(index.to_string(), look, library_swatch_picked(k, look), tip)
        })
        .collect();
    host.show([Field::accessory("library_swatches", Accessory::Swatches { items, chosen: &mut chosen, dragged: &mut dragged })]);
    selected_swatches(host, k, chosen, dragged, &lib.iter().collect::<Vec<_>>());
    // A swatch dropped on the model or the Browser.
    if let Some(look) = host.take_drop::<Look>() {
        if let Err(error) = choose_look(k, &look) {
            k.note = Some(error);
            return false;
        }
        let targets = drop_target(app, k.apply_to);
        if let Some(mut p) = apply_params(&app.session.doc, &targets, look.color, look.opacity, k.look.as_deref(), look.pbr) {
            if let Some(pbr) = look.pbr {
                p["pbr"] = json!(pbr);
            }
            add_emissive(&mut p, look.emissive);
            if let Some(id) = &k.preset_id {
                if let Some(object) = p.as_object_mut() {
                    object.remove("name");
                }
                p["appearance"] = json!(id);
            }
            k.note = Some(match app.run("appearance.assign", p.clone()) {
                Ok(_) => {
                    k.applied = Some(p);
                    k.live = None;
                    format!("{} on {}", look.name, target_names(&app.session.doc, &targets))
                }
                Err(e) => e,
            });
        }
    }
    live_if_changed(app, k, inputs, &before);
    if let Some(n) = &k.note {
        host.show([Field::hint("appearance_status", n)]);
    }
    false
}

fn target_names(doc: &Document, targets: &[Sel]) -> String {
    targets
        .iter()
        .map(|x| match x {
            Sel::Body { name } => name.clone(),
            Sel::Face { body, .. } => format!("a face of {body}"),
            Sel::Feature { id } => doc.feature(*id).map(|f| f.name.clone()).unwrap_or_default(),
            Sel::Occurrence { path } => appearance_targets::component_at(doc, path)
                .and_then(|id| doc.components.iter().find(|c| c.id == id))
                .map(|c| c.name.clone())
                .unwrap_or_default(),
            _ => String::new(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use cad_values::Vec3;

    use super::*;
    use crate::Services;
    use crate::dialogs::apply_commands;

    fn app() -> SolveApp {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [20, 0, 0]})).unwrap();
        SolveApp::new(s, Services::default())
    }

    // Bodies and faces are named by the picks alone, so these tests need no document for them.
    fn commands(k: &Ap, inputs: &[SelInput]) -> Vec<(String, Value)> {
        super::commands(&Document::default(), k, inputs)
    }
    fn selected_params(k: &Ap, items: &[Sel]) -> Option<Value> {
        super::selected_params(&Document::default(), k, items)
    }
    fn clear_params(k: &Ap, items: &[Sel]) -> Option<Value> {
        super::clear_params(&Document::default(), k, items)
    }
    fn apply_params(targets: &[Sel], color: [u8; 3], opacity: f64, look: Option<&str>, pbr: Option<PbrParameters>) -> Option<Value> {
        super::apply_params(&Document::default(), targets, color, opacity, look, pbr)
    }
    fn drop_target(app: &SolveApp, faces: bool) -> Vec<Sel> {
        super::drop_target(app, if faces { ApplyTo::Faces } else { ApplyTo::Bodies })
    }

    #[test]
    fn clicked_pbr_editor_commits_once_and_reopens_without_changing_mass() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1600,"height":1400}));
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        let mass = h.app.session.execute("component.properties", &json!({})).unwrap();
        let before = h.app.session.undo.len();
        h.app.start("appearance.assign");
        h.frames(3);
        h.step(&json!({"click":{"handle":"appearance:pbr"}})).unwrap();
        h.step(&json!({"widget":"Apply to selection"})).unwrap();
        assert!(h.app.session.doc.appearances.bodies["Body1"].pbr.is_some());
        assert_eq!(h.app.session.undo.len(), before + 1);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(h.app.session.undo.len(), before + 1);
        assert_eq!(h.app.session.execute("component.properties", &json!({})).unwrap(), mass);
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("appearance.assign");
        let Kind::Appearance(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance editor") };
        assert_eq!(k.pbr, Some(PbrParameters::default()));
        assert_eq!(k.opacity, 1.0);
        let params = selected_params(k, &h.app.dialog.as_ref().unwrap().inputs[0].items).unwrap();
        assert_eq!(params["pbr"]["roughness"], 0.5);
    }

    /// The list of looks in the design is read once per design revision, not once per frame.
    #[test]
    fn in_design_list_is_kept_until_the_design_changes() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("appearance.assign");
        h.frames(2);
        let before = LISTINGS.with(std::cell::Cell::get);
        h.frames(10);
        assert_eq!(LISTINGS.with(std::cell::Cell::get), before, "an unchanged design is not listed again");
        h.app.run("appearance.assign", json!({"bodies": ["Body1"], "color": "#abcdef"})).unwrap();
        h.frames(3);
        let after = LISTINGS.with(std::cell::Cell::get);
        assert!(after > before, "a design change refreshes the list");
        h.frames(10);
        assert_eq!(LISTINGS.with(std::cell::Cell::get), after, "and it is kept again");
    }

    #[test]
    fn colours_parse_both_ways() {
        assert_eq!(parse_color(&json!("#0a1B2c")), Some([10, 27, 44]));
        assert_eq!(parse_color(&json!([1, 2, 3])), Some([1, 2, 3]));
        assert_eq!(parse_color(&json!([1, 2, 300])), None);
        assert_eq!(parse_color(&json!("#12345")), None);
        // The `#` may be left out (preference fields), but only one, and only hex digits follow.
        assert_eq!(parse_color(&json!(" 0a1b2c ")), Some([10, 27, 44]));
        assert_eq!(parse_color(&json!("##0a1b2c")), None);
        assert_eq!(parse_color(&json!("#+a1b2c")), None);
        assert_eq!(parse_color(&json!("#0a1b2c80")), None);
        assert_eq!(hex([10, 27, 44]), "#0a1b2c");
    }

    /// Pre-selected bodies are the objects; OK gives them the picked look.
    #[test]
    fn ok_applies_the_look_to_the_objects() {
        let mut a = app();
        a.session.selection = vec![Sel::Body { name: "Body1".into() }, Sel::Body { name: "Body2".into() }];
        a.start("appearance.assign");
        let mut d = a.dialog.clone().unwrap();
        assert_eq!(d.inputs[0].items.len(), 2);
        if let Kind::Appearance(k) = &mut d.kind {
            k.color = [196, 40, 36];
            k.look = Some("Paint - Red".into());
        }
        let c = apply_commands(&a, &d).unwrap();
        assert_eq!(c[0].0, "appearance.assign");
        assert_eq!(c[0].1["color"], "#c42824");
        assert_eq!(c[0].1["bodies"], json!(["Body1", "Body2"]));
        for (id, p) in c {
            a.run(&id, p).unwrap();
        }
        assert_eq!(a.session.doc.appearances.bodies.get("Body2").map(|l| l.color), Some([196, 40, 36]));
        let used = in_design(&mut a);
        assert_eq!(used.len(), 1);
        assert_eq!(used[0].0.color, [196, 40, 36]);
        assert_eq!(used[0].0.name, "Paint - Red");
        assert_eq!(used[0].1, 2);
    }

    /// A swatch dropped on a face in face mode targets the face; otherwise its body.
    #[test]
    fn drops_land_on_what_is_under_the_cursor() {
        let mut a = app();
        let p = Vec3::new(5.0, 5.0, 10.0);
        a.viewport.hover = Some(Hit::Face { body: "Body1".into(), index: 0, point: p });
        assert_eq!(drop_target(&a, false), vec![Sel::Body { name: "Body1".into() }]);
        assert_eq!(drop_target(&a, true), vec![Sel::Face { body: "Body1".into(), index: 0, point: p }]);
        a.viewport.hover = None;
        a.viewport.hover_bodies = vec!["Body2".into()];
        assert_eq!(drop_target(&a, false), vec![Sel::Body { name: "Body2".into() }]);
        let face = apply_params(&[Sel::Face { body: "Body1".into(), index: 0, point: p }], [1, 2, 3], 0.5, None, None).unwrap();
        assert_eq!(face["faces"][0]["body"], "Body1");
        assert_eq!(face["opacity"], 0.5);
        assert!(!library(&mut a).is_empty());
    }

    #[test]
    fn face_preselection_keeps_the_face_and_remove_survives_ok() {
        let mut a = app();
        let point = Vec3::new(5.0, 5.0, 10.0);
        let selected = vec![Sel::Face { body: "Body1".into(), index: 0, point }];
        a.session.selection = selected.clone();
        a.start("appearance.assign");
        let mut d = a.dialog.clone().unwrap();
        assert_eq!(d.inputs[0].items, selected);
        let Kind::Appearance(k) = &mut d.kind else { panic!("appearance dialog") };
        assert_eq!(k.apply_to, ApplyTo::Faces);
        k.color = [10, 20, 30];
        k.opacity = 0.25;
        for (id, p) in commands(k, &d.inputs) {
            a.run(&id, p).unwrap();
        }
        assert_eq!(a.session.doc.appearances.faces.len(), 1);
        assert!(a.session.doc.appearances.bodies.is_empty());
        a.run("appearance.assign", clear_params(k, &d.inputs[0].items).unwrap()).unwrap();
        k.remove_override = true;
        assert!(commands(k, &d.inputs).is_empty());
        assert!(a.session.doc.appearances.faces.is_empty());
        a.run("edit.undo", json!({})).unwrap();
        assert_eq!(a.session.doc.appearances.faces.len(), 1);
    }

    #[test]
    fn reused_design_look_preserves_transparency_and_name() {
        let mut a = app();
        a.run("appearance.assign", json!({"bodies": ["Body1"], "color": "#abcdef", "appearance": "Tinted glass", "opacity": 0.25})).unwrap();
        let used = in_design(&mut a);
        let look = &used[0].0;
        assert_eq!(look.opacity, 0.25);
        assert_eq!(look.name, "Tinted glass");
        a.session.selection = vec![Sel::Body { name: "Body1".into() }];
        a.start("appearance.assign");
        let Kind::Appearance(k) = &a.dialog.as_ref().unwrap().kind else { panic!("appearance dialog") };
        assert_eq!(k.opacity, 0.25);
        assert_eq!(k.look.as_deref(), Some("Tinted glass"));
        let p = apply_params(&[Sel::Body { name: "Body2".into() }], look.color, look.opacity, Some(&look.name), look.pbr).unwrap();
        a.run("appearance.assign", p).unwrap();
        assert_eq!(a.session.doc.appearances.bodies.get("Body1"), a.session.doc.appearances.bodies.get("Body2"));
    }

    /// In This Design lists a physical material's look with what shows it (#14856), and a look
    /// that only shares a library look's name does not select that library swatch.
    #[test]
    fn in_this_design_lists_a_material_look_and_a_namesake_is_not_the_library_look() {
        let mut a = app();
        a.run("material.assign", json!({"bodies": ["Body1"], "material": "Brass"})).unwrap();
        let used = in_design(&mut a);
        assert_eq!(used.len(), 1);
        assert_eq!((used[0].0.name.as_str(), used[0].0.color, used[0].1), ("Brass", [208, 172, 88], 1));
        assert_eq!(used[0].2, ["material"]);
        let lib = library(&mut a).into_iter().find(|l| l.preset.is_none()).unwrap();
        a.session.selection = vec![Sel::Body { name: "Body2".into() }];
        a.start("appearance.assign");
        let Kind::Appearance(k) = &mut a.dialog.as_mut().unwrap().kind else { panic!("appearance dialog") };
        choose_look(k, &lib).unwrap();
        assert!(library_swatch_picked(k, &lib));
        k.color = [lib.color[0] ^ 0xff, lib.color[1], lib.color[2]];
        assert!(!library_swatch_picked(k, &lib), "same name, another colour");
    }

    #[test]
    fn header_chevron_folds_and_restores_appearance_inputs() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("appearance.assign");
        h.frames(3);
        let before = h.app.dialog.clone().unwrap();
        h.step(&json!({"click":{"handle":"dialog:collapse"}})).unwrap();
        assert!(h.app.dialog.as_ref().unwrap().collapsed);
        assert!(h.widget("Appearance name").is_none());
        h.step(&json!({"click":{"handle":"dialog:collapse"}})).unwrap();
        let after = h.app.dialog.as_ref().unwrap();
        assert!(!after.collapsed);
        assert_eq!(format!("{:?}", after.inputs), format!("{:?}", before.inputs));
        let (Kind::Appearance(before), Kind::Appearance(after)) = (&before.kind, &after.kind) else { panic!("appearance dialog") };
        assert_eq!(before.color, after.color);
        assert_eq!(before.opacity, after.opacity);
        assert_eq!(before.search, after.search);
    }

    #[test]
    fn real_frames_and_unchanged_apply_keep_precise_opacity() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Body1"],"color":"#abcdef","opacity":0.123456})).unwrap();
        for cancel in [true, false] {
            h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
            h.app.start("appearance.assign");
            h.frames(3);
            let Kind::Appearance(appearance) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance dialog") };
            assert_eq!(appearance.opacity, 0.123456);
            h.step(&json!({"key":if cancel {"Escape"} else {"Enter"}})).unwrap();
            assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog);
            assert_eq!(h.app.session.doc.appearances.bodies["Body1"].opacity, 0.123456);
        }
    }

    #[test]
    fn hex_picker_preserves_precise_opacity_and_applies_alpha_without_losing_rgb_or_pbr() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Body1"],"color":"#abcdef","opacity":0.123456,"appearance":"Named tint"})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("appearance.assign");
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:color:Colour"}})).unwrap();
        for mode in ["Hex", "F", "U8", "Hex"] {
            h.step(&json!({"click":{"handle":format!("color:format:{mode}")}})).unwrap();
            let Kind::Appearance(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance editor") };
            assert_eq!((k.color, k.opacity, k.look.as_deref()), ([171, 205, 239], 0.123456, Some("Named tint")));
        }
        let paste = |h: &mut crate::scenario::Harness, text: &str| {
            h.step(&json!({"click":{"handle":"color:hex"}})).unwrap();
            h.step(&json!({"key":"A","cmd":true,"ctrl":true})).unwrap();
            h.frame_with(vec![egui::Event::Paste(text.into())]);
        };
        for text in ["#abc", "#abcdefz0"] {
            paste(&mut h, text);
            h.frames(2);
            let Kind::Appearance(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance editor") };
            assert_eq!((k.color, k.opacity, k.look.as_deref()), ([171, 205, 239], 0.123456, Some("Named tint")));
            assert!(h.widget(text).is_some(), "invalid text remains editable");
        }
        for (text, color, opacity) in [
            ("#AbCdEf", [171, 205, 239], 0.123456),
            ("#AbCdEf80", [171, 205, 239], 128.0 / 255.0),
            ("#0102fe00", [1, 2, 254], 0.0),
            ("#fE8001", [254, 128, 1], 0.0),
        ] {
            paste(&mut h, text);
            let Kind::Appearance(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance editor") };
            assert_eq!((k.color, k.opacity), (color, opacity), "{text} applies immediately without premultiplying RGB");
            if text == "#AbCdEf" {
                assert_eq!(k.look.as_deref(), Some("Named tint"), "re-entering unchanged RGB is not a manual colour change");
            }
            if text.len() == 9 {
                assert!(k.look.is_none() && k.preset_id.is_none(), "an alpha-only colour edit also detaches the named look");
            }
        }
        let copy = crate::scenario::handle_at("color:copy").unwrap();
        h.frame_with(crate::test_support::pointer(copy, true));
        h.frame_with(crate::test_support::pointer(copy, false));
        assert!(
            h.output.commands.iter().any(|command| matches!(command, egui::OutputCommand::CopyText(text) if text.eq_ignore_ascii_case("#fe8001")))
        );
        let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
        k.opacity = 0.25;
        h.frames(2);
        assert!(h.widget("#fe800140").is_some(), "external opacity edits synchronise the displayed Hex text");
        h.step(&json!({"click":{"handle":"dialog:color:Colour"}})).unwrap();
        h.step(&json!({"click":{"handle":"appearance:pbr"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:color:Colour"}})).unwrap();
        paste(&mut h, "#22334480");
        let Kind::Appearance(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance editor") };
        assert_eq!((k.color, k.opacity, k.pbr), ([254, 128, 1], 1.0, Some(PbrParameters::default())));
        paste(&mut h, "#223344ff");
        let Kind::Appearance(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance editor") };
        assert_eq!((k.color, k.opacity, k.pbr), ([34, 51, 68], 1.0, Some(PbrParameters::default())));
    }

    #[test]
    fn immediate_apply_then_ok_has_one_undo_and_retains_precise_opacity() {
        let mut a = app();
        a.run("appearance.assign", json!({"bodies": ["Body1"], "color": "#abcdef", "opacity": 0.123456})).unwrap();
        a.session.selection = vec![Sel::Body { name: "Body1".into() }];
        a.start("appearance.assign");
        let mut d = a.dialog.clone().unwrap();
        let Kind::Appearance(k) = &mut d.kind else { panic!("appearance dialog") };
        assert_eq!(commands(k, &d.inputs)[0].1["opacity"], json!(0.123456));
        k.color = [1, 2, 3];
        let p = selected_params(k, &d.inputs[0].items).unwrap();
        a.run("appearance.assign", p.clone()).unwrap();
        k.applied = Some(p);
        assert!(commands(k, &d.inputs).is_empty());
        a.run("edit.undo", json!({})).unwrap();
        let restored = a.session.doc.appearances.bodies.get("Body1").unwrap();
        assert_eq!(restored.color, [171, 205, 239]);
        assert_eq!(restored.opacity, 0.123456);
        k.opacity = 0.5;
        assert_eq!(commands(k, &d.inputs).len(), 1, "changed look still applies on OK");
        k.opacity = 0.123456;
        d.inputs[0].items = vec![Sel::Body { name: "Body2".into() }];
        assert_eq!(commands(k, &d.inputs).len(), 1, "changed target still applies on OK");
    }

    #[test]
    fn inventory_rows_controls_sections_and_component_mode_remain_reachable() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1600,"height":2000}));
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Body1"],"color":"#abcdef","opacity":0.25,"appearance":"Tinted glass"})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("appearance.assign");
        h.frames(5);
        for handle in [
            "dialog:Bodies",
            "dialog:clear:Bodies",
            "dialog:Apply To",
            "dialog:color:Colour",
            "dialog:slider:Opacity",
            "appearance:pbr",
            "appearance:search",
            "dialog:section:Local library",
            "dialog:section:In This Design",
            "dialog:Library",
            "dialog:button::Apply to selection",
            "dialog:button::Remove override",
            "library:export",
            "dialog:ok",
            "dialog:cancel",
            "dialog:collapse",
        ] {
            assert!(crate::scenario::handle_at(handle).is_some(), "missing {handle}");
        }
        for label in ["Bodies", "Apply To", "Colour", "Opacity", "Surface response", "Library", "Search"] {
            assert!(crate::scenario::rect_of(&format!("dialog:row:{label}")).is_some(), "missing row {label}");
        }
        // Apply To says what the selection below it takes, so it comes first (#29019).
        let top = |label: &str| crate::scenario::rect_of(&format!("dialog:row:{label}")).unwrap().min.y;
        assert!(top("Apply To") < top("Bodies"), "Apply To sits above the selection it changes");
        h.step(&json!({"click":{"handle":"dialog:Apply To"}})).unwrap();
        h.frames(2);
        for option in ["Bodies", "Faces"] {
            assert!(crate::scenario::handle_at(&format!("dialog:Apply To:{option}")).is_some());
        }
        let body_picks = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
        h.step(&json!({"click":{"handle":"dialog:Apply To:Faces"}})).unwrap();
        h.frames(2);
        let faces = &h.app.dialog.as_ref().unwrap().inputs[0];
        assert_eq!(faces.label, "Faces");
        assert!(faces.multi && faces.items.is_empty());
        h.step(&json!({"click":{"handle":"dialog:Apply To"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Apply To:Bodies"}})).unwrap();
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, body_picks);
        h.step(&json!({"click":{"handle":"appearance:pbr"}})).unwrap();
        for handle in ["appearance:metallic", "appearance:roughness", "appearance:ior"] {
            assert!(crate::scenario::handle_at(handle).is_some(), "missing {handle}");
        }
        let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("Appearance") };
        k.component = Some("Example component".into());
        k.note = Some("Appearance applied".into());
        h.frames(4);
        assert!(h.widget("Appearance applied").is_some());
        assert!(crate::scenario::handle_at("dialog:button::Select bodies or faces instead").is_some());
        assert!(crate::scenario::handle_at("dialog:cell:Component: Example component").is_some());
        h.step(&json!({"widget":"Select bodies or faces instead"})).unwrap();
        assert!(crate::scenario::handle_at("dialog:Apply To").is_some());
        h.step(&json!({"click":{"handle":"dialog:clear:Bodies"}})).unwrap();
        assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
        h.step(&json!({"click":{"handle":"dialog:color:Colour"}})).unwrap();
        h.frames(3);
        for handle in [
            "color:format:U8",
            "color:format:F",
            "color:copy",
            "color:channel:R",
            "color:channel:G",
            "color:channel:B",
            "color:sv",
            "color:hue",
            "color:current",
        ] {
            assert!(crate::scenario::handle_at(handle).is_some(), "missing {handle}");
        }
    }
    fn pack_entry(available: bool) -> Value {
        json!({"id":"starter.wood.test-preview","name":"Uniform wood preview","category":"Wood","color":[110,76,50],"opacity":1.0,
            "pbr":{"metallic":0.0,"roughness":0.6,"dielectric_ior":1.5},"available":available,
            "requirements":["opaque_pbr"],"preview_note":"Uniform color preview; no grain maps."})
    }

    #[test]
    fn pack_ui_filter_and_selection_keep_exact_id_and_explicit_preview_note() {
        let mut app = app();
        app.start("appearance.assign");
        let Kind::Appearance(k) = &mut app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
        let look = library_look(&pack_entry(true)).unwrap();
        assert!(matches_library_filter(&look, Some("Wood"), "uniform", true));
        assert!(matches_library_filter(&look, None, "starter.wood", true));
        assert!(!matches_library_filter(&look, Some("Metal"), "", false));
        choose_look(k, &look).unwrap();
        assert_eq!(k.look.as_deref(), Some("Uniform wood preview"));
        assert!(k.note.as_ref().unwrap().contains("no grain maps"));
        let params = selected_params(k, &[Sel::Body { name: "Body1".into() }]).unwrap();
        assert_eq!(params["appearance"], "starter.wood.test-preview");
        assert_eq!(params["opacity"], 1.0);
        assert_eq!(params["pbr"]["roughness"], 0.6);
    }

    #[test]
    fn unavailable_pack_recipe_refuses_before_editor_document_or_history_mutation() {
        let mut app = app();
        app.start("appearance.assign");
        let doc = app.session.doc.clone();
        let history = (app.session.undo.len(), app.session.redo.len(), app.session.is_dirty());
        let Kind::Appearance(k) = &mut app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
        let before = format!("{k:?}");
        let mut value = pack_entry(false);
        value["id"] = json!("starter.glass.test-recipe");
        value["requirements"] = json!(["refraction", "certified_thin_or_closed"]);
        value["preview_note"] = json!("Requires certified glass transport; alpha is not refraction.");
        let look = library_look(&value).unwrap();
        assert!(choose_look(k, &look).unwrap_err().contains("certified_thin_or_closed"));
        assert_eq!(format!("{k:?}"), before);
        assert!(!matches_library_filter(&look, None, "", true));
        assert!(matches_library_filter(&look, None, "", false));
        assert!(std::sync::Arc::ptr_eq(&doc, &app.session.doc));
        assert_eq!(history, (app.session.undo.len(), app.session.redo.len(), app.session.is_dirty()));
        let mut invalid = pack_entry(true);
        invalid.as_object_mut().unwrap().remove("available");
        assert!(library_look(&invalid).is_none(), "pack metadata cannot silently become a legacy look");
        value["available"] = json!(true);
        assert!(choose_look(k, &library_look(&value).unwrap()).is_err(), "unsupported optical requirements cannot masquerade as an opaque preset");
    }

    #[test]
    fn actual_opaque_pack_ui_selection_applies_once_and_undo_preserves_physics() {
        let mut app = app();
        let look = library(&mut app)
            .into_iter()
            .find(|look| look.preset.as_ref().is_some_and(|p| p.available && p.id.starts_with("starter.metal.")))
            .expect("opaque pack entry");
        app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        let physical = app.session.execute("component.properties", &json!({})).unwrap();
        let before = app.session.undo.len();
        app.start("appearance.assign");
        let mut dialog = app.dialog.clone().unwrap();
        let Kind::Appearance(k) = &mut dialog.kind else { panic!("appearance editor") };
        choose_look(k, &look).unwrap();
        let params = selected_params(k, &dialog.inputs[0].items).unwrap();
        assert_eq!(params["appearance"], look.preset.as_ref().unwrap().id);
        app.run("appearance.assign", params.clone()).unwrap();
        k.applied = Some(params);
        assert!(commands(k, &dialog.inputs).is_empty(), "OK must not duplicate immediate Apply");
        assert_eq!(app.session.undo.len(), before + 1);
        assert_eq!(app.session.execute("component.properties", &json!({})).unwrap(), physical);
        app.run("edit.undo", json!({})).unwrap();
        assert!(!app.session.doc.appearances.bodies.contains_key("Body1"));
        assert_eq!(app.session.execute("component.properties", &json!({})).unwrap(), physical);
    }

    #[test]
    fn actual_pack_provider_all_ids_requirements_and_disabled_glass_survive_ui_parsing() {
        use solidcraft_engine::doc::appearance_pack::STARTER_PACK;
        let mut app = app();
        let looks = library(&mut app);
        for preset in STARTER_PACK {
            let matching: Vec<_> = looks.iter().filter(|look| look.preset.as_ref().is_some_and(|p| p.id == preset.id)).collect();
            assert_eq!(matching.len(), 1, "actual provider entry missing from UI: {}", preset.id);
            let look = matching[0];
            let metadata = look.preset.as_ref().unwrap();
            assert_eq!(metadata.preview_note, preset.preview_note);
            assert_eq!(serde_json::to_value(&metadata.requirements).unwrap(), serde_json::to_value(preset.requirements).unwrap());
            assert_eq!(preset_available(look), preset.is_opaque());
        }
        let pack: Vec<_> = looks.iter().filter(|look| look.preset.is_some()).collect();
        assert!(pack.len() >= 40);
        assert!(pack.iter().filter(|look| preset_available(look)).count() >= 34);
        assert!(pack.iter().filter(|look| !preset_available(look)).count() >= 6);
        for &(name, color, opacity) in solidcraft_engine::doc::appearance::LIBRARY {
            let look = looks.iter().find(|look| look.name == name).unwrap();
            assert_eq!((look.color, look.opacity, look.pbr, look.preset.as_ref()), (color, opacity, None, None));
        }
        // The six published finishes remain independent of starter metadata.
        for &(name, color, metallic, roughness) in solidcraft_engine::doc::appearance::OPAQUE_FINISHES {
            let matching: Vec<_> = looks.iter().filter(|look| look.name == name).collect();
            assert_eq!(matching.len(), 1);
            let look = matching[0];
            assert_eq!(look.color, color);
            assert_eq!(look.opacity, 1.0);
            assert_eq!(look.pbr, Some(PbrParameters::new(metallic, roughness, 1.5).unwrap()));
            assert!(look.preset.is_none() && preset_available(look));
        }
        assert!(!looks.is_empty());
        let mut names = std::collections::BTreeSet::new();
        assert!(looks.iter().all(|look| names.insert(look.name.to_ascii_lowercase())));
        assert!(looks.iter().filter(|look| preset_available(look)).count() >= 60);
        assert!(looks.iter().filter(|look| preset_available(look) && look.opacity == 1.0).count() >= 58);
        assert!(looks.iter().filter(|look| look.opacity != 1.0).count() >= 2);
    }

    #[test]
    fn manual_edit_of_selected_or_reopened_pack_look_does_not_resolve_preset_again() {
        use solidcraft_engine::doc::appearance_pack::STARTER_PACK;
        for reopened in [false, true] {
            let mut app = app();
            let preset = STARTER_PACK.iter().find(|p| p.is_opaque()).unwrap();
            app.run("appearance.assign", json!({"bodies":["Body1"],"appearance":preset.id})).unwrap();
            app.session.selection = vec![Sel::Body { name: "Body1".into() }];
            app.start("appearance.assign");
            let mut dialog = app.dialog.clone().unwrap();
            let Kind::Appearance(k) = &mut dialog.kind else { panic!("appearance editor") };
            if !reopened {
                k.preset_id = Some(preset.id.into());
            }
            assert_eq!(k.look.as_deref(), Some(preset.name));
            detach_preset(k);
            k.pbr = None;
            k.opacity = 0.5;
            let params = selected_params(k, &dialog.inputs[0].items).unwrap();
            assert!(params.get("appearance").is_none());
            app.run("appearance.assign", params).unwrap();
            let result = app.session.doc.appearances.bodies.get("Body1").unwrap();
            assert!(result.pbr.is_none());
            assert_eq!(result.opacity, 0.5);
        }
    }

    #[test]
    fn manual_edit_of_published_finish_keeps_scalar_override_after_selection_and_editor_reopen() {
        for &(name, ..) in solidcraft_engine::doc::appearance::OPAQUE_FINISHES {
            for reopened in [false, true] {
                let mut app = app();
                let look = library(&mut app).into_iter().find(|look| look.name == name).unwrap();
                app.run("appearance.assign", json!({"bodies":["Body1"],"appearance":name})).unwrap();
                let physical = app.session.execute("component.properties", &json!({})).unwrap();
                app.session.selection = vec![Sel::Body { name: "Body1".into() }];
                app.start("appearance.assign");
                let mut dialog = app.dialog.clone().unwrap();
                let Kind::Appearance(k) = &mut dialog.kind else { panic!("appearance editor") };
                if !reopened {
                    choose_look(k, &look).unwrap();
                }
                assert_eq!(k.look.as_deref(), Some(name));
                assert!(k.pbr.is_some() && k.preset_id.is_none());
                detach_preset(k);
                assert_eq!(k.look.as_deref(), Some(name));
                assert!(k.preset_id.is_none());
                k.pbr = None;
                k.opacity = 0.5;
                let params = selected_params(k, &dialog.inputs[0].items).unwrap();
                assert_eq!(params["name"], name);
                assert!(params.get("color").is_some());
                let undo = app.session.undo.len();
                app.run("appearance.assign", params).unwrap();
                let result = app.session.doc.appearances.bodies.get("Body1").unwrap();
                assert_eq!(result.name, name);
                assert!(result.pbr.is_none());
                assert_eq!(result.opacity, 0.5);
                assert_eq!(app.session.undo.len(), undo + 1);
                assert_eq!(app.session.execute("component.properties", &json!({})).unwrap(), physical);
            }
        }
    }
    /// MEJ-48: a colour touched in the dialog shows on the picked bodies or faces at once, without
    /// the selection's blue over it; Cancel takes it back and OK leaves one undo step.
    #[test]
    fn a_colour_touched_shows_on_the_picked_objects_and_cancel_or_ok_is_one_step() {
        let point = Vec3::new(5.0, 5.0, 10.0);
        for faces in [false, true] {
            for how in ["Escape", "dialog:cancel", "dialog:ok"] {
                let cancel = how != "dialog:ok";
                let mut h = crate::scenario::Harness::new();
                h.call("ui.resize", json!({"width":1600,"height":1400}));
                h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
                h.app.session.selection =
                    vec![if faces { Sel::Face { body: "Body1".into(), index: 0, point } } else { Sel::Body { name: "Body1".into() } }];
                let before = h.app.session.undo.len();
                h.app.start("appearance.assign");
                h.frames(3);
                let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
                k.search = "starter.metal.gold-warm".into();
                h.frames(3);
                h.step(&json!({"click":{"handle":"appearance:preset:starter.metal.gold-warm"}})).unwrap();
                let doc = &h.app.session.doc;
                let pbr = |d: &solidcraft_engine::doc::Document| {
                    if faces { d.appearances.faces.last().map(|f| f.look.pbr) } else { d.appearances.bodies.get("Body1").map(|l| l.pbr) }
                };
                assert!(pbr(doc).flatten().is_some(), "faces={faces}: the swatch shows on the object before OK");
                // A second change replaces the first one.
                h.step(&json!({"click":{"handle":"appearance:pbr"}})).unwrap();
                assert_eq!(pbr(&h.app.session.doc), Some(None), "faces={faces}: the second change shows too");
                assert_eq!(h.app.session.undo.len(), before + 1, "two changes, one undo step");
                assert!(h.app.highlighted().is_empty(), "no blue over the previewed colour");
                if how == "Escape" {
                    h.step(&json!({"key":"Escape"})).unwrap();
                } else {
                    h.step(&json!({"click":{"handle":how}})).unwrap();
                }
                assert!(h.app.dialog.is_none());
                if cancel {
                    assert_eq!(h.app.session.undo.len(), before, "Cancel takes it back");
                    assert!(h.app.session.doc.appearances.bodies.is_empty() && h.app.session.doc.appearances.faces.is_empty());
                } else {
                    assert_eq!(h.app.session.undo.len(), before + 1, "OK adds no second step");
                }
            }
        }
    }

    /// Cancel takes back the preview and nothing else: not an edit made while the window was
    /// open, nor, once the preview is undone, the step before it.
    #[test]
    fn cancel_takes_back_only_the_preview_not_a_later_edit_or_undo() {
        for what in ["a later edit", "undo"] {
            let mut h = crate::scenario::Harness::new();
            h.call("ui.resize", json!({"width":1600,"height":1400}));
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
            let before = h.app.session.undo.len();
            h.app.start("appearance.assign");
            h.frames(3);
            let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
            k.search = "starter.metal.gold-warm".into();
            h.frames(3);
            h.step(&json!({"click":{"handle":"appearance:preset:starter.metal.gold-warm"}})).unwrap();
            assert_eq!(h.app.session.undo.len(), before + 1, "{what}: the preview is one step");
            if what == "undo" {
                h.app.run("edit.undo", json!({})).unwrap();
            } else {
                h.app.run("parameters.add", json!({"name":"w","expression":"5 mm"})).unwrap();
            }
            h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
            assert!(h.app.dialog.is_none());
            assert_eq!(h.app.session.doc.features.len(), 1, "{what}: the box stays");
            if what == "undo" {
                assert_eq!(h.app.session.undo.len(), before);
                assert!(h.app.session.doc.appearances.bodies.is_empty());
            } else {
                assert_eq!(h.app.session.doc.params.len(), 1, "the parameter added later stays");
                assert_eq!(h.app.session.undo.len(), before + 2);
                assert!(h.app.session.doc.appearances.bodies.contains_key("Body1"), "the preview under it stays");
            }
        }
    }

    /// A box, the Appearance window and a gold preview on the box's body; `drawing`: with a
    /// drawing made first.
    fn previewing_gold(drawing: bool) -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1600,"height":1400}));
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        if drawing {
            h.app.session.execute("drawing.create", &json!({})).unwrap();
            // Back to the model, where the look is picked.
            h.app.session.model_focus = true;
        }
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("appearance.assign");
        h.frames(3);
        let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
        k.search = "starter.metal.gold-warm".into();
        h.frames(3);
        h.step(&json!({"click":{"handle":"appearance:preset:starter.metal.gold-warm"}})).unwrap();
        assert!(h.app.session.doc.appearances.bodies.contains_key("Body1"), "the preview shows");
        h
    }

    /// The preview is taken back by the Undo of its own history: an edit of the open drawing is
    /// another one, which Cancel leaves alone in either workspace.
    #[test]
    fn cancel_takes_back_the_preview_and_never_a_drawing_edit() {
        for in_front in ["model", "drawing"] {
            let mut h = previewing_gold(true);
            h.app.session.model_focus = false;
            h.app.session.execute("drawing.sheet.add", &json!({})).unwrap();
            let drawing = h.app.session.open_drawing;
            assert!(drawing.is_some());
            let drawing_steps = |h: &crate::scenario::Harness| h.app.session.undo.iter().filter(|step| step.part == drawing).count();
            let steps = drawing_steps(&h);
            assert!(steps > 0, "the sheet is a step of the drawing");
            h.app.session.model_focus = in_front == "model";
            let Some(mut d) = h.app.dialog.take() else { panic!("appearance editor") };
            let Kind::Appearance(k) = &mut d.kind else { panic!("appearance editor") };
            cancelled(&mut h.app, k);
            assert_eq!(drawing_steps(&h), steps, "{in_front}: the drawing's edit stays");
            // With the model in front, Undo's next step is the preview.
            assert_eq!(h.app.session.doc.appearances.bodies.is_empty(), in_front == "model", "{in_front}");
        }
    }

    /// The message says Undo takes the preview back, so it shows only while the preview is there.
    #[test]
    fn a_preview_undone_by_hand_is_not_said_to_stay() {
        let mut h = previewing_gold(false);
        h.app.run("parameters.add", json!({"name":"w","expression":"5 mm"})).unwrap();
        // Another look: the first preview stays under the parameter.
        h.step(&json!({"click":{"handle":"appearance:pbr"}})).unwrap();
        for _ in 0..3 {
            h.app.run("edit.undo", json!({})).unwrap();
        }
        assert!(h.app.session.doc.appearances.bodies.is_empty());
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
        assert_ne!(h.app.status.as_ref().map(|s| s.0.as_str()), Some(tr!(h.app, "appearance.preview_kept")));
        assert_eq!(h.app.session.doc.features.len(), 1);
    }

    /// The dialog has no control for a glow, so changing the colour of a glowing look keeps it.
    #[test]
    fn a_new_colour_keeps_the_glow() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.run("appearance.assign", json!({"bodies":["Body1"],"color":"#101010","emissive":{"color":"#ff2800","strength":3}})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        h.app.start("appearance.assign");
        let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
        k.color = [20, 30, 40];
        let params = selected_params(k, &[Sel::Body { name: "Body1".into() }]).unwrap();
        h.app.run("appearance.assign", params).unwrap();
        let look = &h.app.session.doc.appearances.bodies["Body1"];
        assert_eq!((look.color, look.emissive), ([20, 30, 40], Emissive::new([255, 40, 0], 3.0).unwrap()));
    }

    #[test]
    fn clicked_starter_swatch_applies_once_and_disabled_glass_cannot_replace_it() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1600,"height":1400}));
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        h.app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        let mass = h.app.session.execute("component.properties", &json!({})).unwrap();
        let before = h.app.session.undo.len();
        h.app.start("appearance.assign");
        let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
        k.search = "starter.metal.gold-warm".into();
        h.frames(3);
        h.step(&json!({"click":{"handle":"appearance:preset:starter.metal.gold-warm"}})).unwrap();
        h.step(&json!({"widget":"Apply to selection"})).unwrap();
        assert_eq!(h.app.session.doc.appearances.bodies["Body1"].name, "Metal - Warm Reflective Gold");
        assert_eq!(h.app.session.doc.appearances.bodies["Body1"].pbr.unwrap().metallic(), 1.0);
        assert_eq!(h.app.session.undo.len(), before + 1);
        let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
        k.search = "starter.glass.clear-soda-lime".into();
        let selected = (k.preset_id.clone(), k.color, k.opacity, k.pbr);
        h.frames(3);
        h.step(&json!({"click":{"handle":"appearance:preset:starter.glass.clear-soda-lime"}})).unwrap();
        let Kind::Appearance(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance editor") };
        assert_eq!((k.preset_id.clone(), k.color, k.opacity, k.pbr), selected);
        h.step(&json!({"widget":"OK"})).unwrap();
        assert_eq!(h.app.session.undo.len(), before + 1);
        assert_eq!(h.app.session.execute("component.properties", &json!({})).unwrap(), mass);
    }

    #[test]
    fn selectable_library_entries_exclude_unavailable_starter_glass_recipes() {
        let mut h = crate::scenario::Harness::new();
        let listed = h.app.session.execute("appearance.library", &json!({})).unwrap();
        let rows = listed["appearances"].as_array().unwrap();
        let available = rows.iter().filter(|row| row.get("available").and_then(Value::as_bool) != Some(false)).count();
        let selectable: Vec<_> = library(&mut h.app).into_iter().filter(preset_available).collect();
        assert_eq!(selectable.len(), available);
        for preset in solidcraft_engine::doc::appearance_pack::STARTER_PACK {
            assert_eq!(selectable.iter().any(|look| look.name == preset.name), preset.is_opaque());
        }
    }

    #[test]
    fn applying_and_clearing_owned_recipe_labels_never_resolves_the_recipe() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"body_name":"Owned","length":10,"width":10,"height":10})).unwrap();
        for name in ["starter.glass.clear-soda-lime", "Glass Recipe - Low Iron Clear", "Metal - Warm Reflective Gold"] {
            h.app.run("appearance.assign", json!({"bodies":["Owned"],"name":name,"color":[31,61,91],"pbr":null})).unwrap();
            let original = h.app.session.doc.appearances.bodies["Owned"].clone();
            h.app.session.selection = vec![Sel::Body { name: "Owned".into() }];
            h.app.start("appearance.assign");
            let dialog = h.app.dialog.as_ref().unwrap();
            let Kind::Appearance(state) = &dialog.kind else { panic!("appearance editor expected") };
            let params = selected_params(state, &dialog.inputs[0].items).unwrap();
            let clear = clear_params(state, &dialog.inputs[0].items).unwrap();
            assert_eq!(params["name"], name);
            assert!(params.get("appearance").is_none());
            assert_eq!(params["pbr"], Value::Null);
            h.app.run("appearance.assign", params).unwrap();
            assert_eq!(h.app.session.doc.appearances.bodies["Owned"], original);
            assert!(clear.get("name").is_none() && clear.get("appearance").is_none());
            h.app.run("appearance.assign", clear).unwrap();
            assert!(!h.app.session.doc.appearances.bodies.contains_key("Owned"));
        }
    }

    #[test]
    fn dropped_scalar_and_pbr_requests_match_ok_without_an_extra_undo() {
        for response in [None, Some(PbrParameters::new(0.7, 0.25, 1.5).unwrap())] {
            let mut a = app();
            a.session.selection = vec![Sel::Body { name: "Body1".into() }];
            a.start("appearance.assign");
            let mut dialog = a.dialog.clone().unwrap();
            let Kind::Appearance(state) = &mut dialog.kind else { panic!("appearance editor") };
            state.look = Some("Owned swatch".into());
            state.color = [31, 61, 91];
            state.opacity = 1.0;
            state.pbr = response;
            let params = apply_params(&dialog.inputs[0].items, state.color, state.opacity, state.look.as_deref(), state.pbr).unwrap();
            assert!(params.get("pbr").is_some(), "the complete owned response is explicit");
            assert_eq!(params["pbr"], json!(response));
            let original = a.session.doc.clone();
            let undo = a.session.undo.len();
            a.run("appearance.assign", params.clone()).unwrap();
            state.applied = Some(params);
            assert_eq!(a.session.undo.len(), undo + 1);
            assert!(commands(state, &dialog.inputs).is_empty(), "OK after a drop is not another edit");
            a.run("edit.undo", json!({})).unwrap();
            assert_eq!(a.session.doc, original);
        }
    }

    /// The design of #45714: a gray plate with a pocket, a slot that cuts one wall of the pocket in
    /// two and a round in one of its corners. One wall of the pocket is painted red.
    fn machined_plate() -> (crate::scenario::Harness, u64) {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.resize", json!({"width":1600,"height":1400}));
        for (command, params) in [
            ("solid.box", json!({"name": "Block", "body_name": "Plate", "length": 60, "width": 40, "height": 10})),
            ("appearance.assign", json!({"bodies": ["Plate"], "color": "#808080"})),
            ("solid.box", json!({"name": "Pocket", "operation": "cut", "corner": [15, 10, 4], "length": 30, "width": 20, "height": 6})),
            ("solid.box", json!({"name": "Slot", "operation": "cut", "corner": [44, 17, 2], "length": 16, "width": 6, "height": 8})),
            ("solid.fillet", json!({"name": "Round", "edges": [[15, 10, 7]], "radius": 2})),
            ("appearance.assign", json!({"faces": [[30, 30, 7]], "color": "#c02020"})),
            ("select.clear", json!({})),
        ] {
            h.app.run(command, params).unwrap();
        }
        let pocket = feature(&h.app, "Pocket");
        (h, pocket)
    }

    fn feature(app: &SolveApp, name: &str) -> u64 {
        app.session.doc.features.iter().find(|f| f.name == name).unwrap().id
    }

    /// The face of the plate at a point, as a click on it in the view meets it.
    fn hit(app: &SolveApp, at: Vec3) -> Hit {
        let world = crate::open_meshing::session_world(&app.session);
        let index = solidcraft_engine::doc::appearance::one_face_at(world.body("Plate").unwrap(), at).unwrap();
        Hit::Face { body: "Plate".into(), index, point: at }
    }

    /// The faces a feature lights in the view, by index.
    fn lit(app: &SolveApp, id: u64) -> Vec<usize> {
        let shown = crate::viewport::displayed_selection(app, &Sel::Feature { id });
        shown.iter().map(|sel| if let Sel::Face { index, .. } = sel { *index } else { panic!("{sel:?} is lit") }).collect()
    }

    /// #45714: Appearance in the menu of an earlier feature opens the editor on it, lights just the
    /// faces that will take the look before there is one, and gives it in one undo step.
    #[test]
    fn a_features_menu_opens_the_editor_with_the_faces_it_will_colour_lit() {
        use crate::context_menu::{Target, items, run_item};
        let (mut h, pocket) = machined_plate();
        let floor = hit(&h.app, Vec3::new(25.0, 20.0, 4.0));
        let painted = hit(&h.app, Vec3::new(30.0, 30.0, 7.0));
        let index = |hit: &Hit| if let Hit::Face { index, .. } = hit { *index } else { panic!("a face: {hit:?}") };
        for target in [Target::Feature { id: pocket }, Target::Timeline { feature: pocket }] {
            let row = items(&h.app, &target).into_iter().find(|i| i.id == "ui.appearance").expect("the feature's menu offers Appearance");
            assert_eq!(row.params, Some(json!({"features": [pocket]})));
            run_item(&mut h.app, &row, egui::pos2(0.0, 0.0));
            h.frames(3);
            let dialog = h.app.dialog.as_ref().unwrap();
            assert_eq!((dialog.inputs[0].label, dialog.inputs[0].items.as_slice()), ("Features", &[Sel::Feature { id: pocket }][..]));
            assert!(h.widget("Faces that will show the appearance: 5").is_some(), "both pieces of the cut wall, two more walls and the floor");
            assert!(h.widget("Faces that keep an appearance of their own: 1").is_some());
            let shown = lit(&h.app, pocket);
            assert_eq!(shown.len(), 5);
            assert!(shown.contains(&index(&floor)) && !shown.contains(&index(&painted)), "{shown:?}");
            let worked_out = appearance_targets::WORKED_OUT.with(std::cell::Cell::get);
            h.frames(10);
            assert_eq!(appearance_targets::WORKED_OUT.with(std::cell::Cell::get), worked_out, "the faces are not looked up at every frame");
            h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
            assert!(h.app.session.doc.appearances.features.is_empty(), "nothing is given before OK");
        }

        // Rounds and slots made later are other features': the face under the pointer lights its own.
        h.app.session.selection = vec![Sel::Feature { id: pocket }];
        h.app.start("appearance.assign");
        let slot = feature(&h.app, "Slot");
        h.app.viewport.hover = Some(hit(&h.app, Vec3::new(50.0, 17.0, 5.0)));
        assert_eq!(appearance_targets::hovered(&h.app, h.app.viewport.hover.as_ref()).len(), lit(&h.app, slot).len());
        h.app.viewport.hover = None;

        let undo = h.app.session.undo.len();
        let Kind::Appearance(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("appearance editor") };
        k.color = [32, 64, 192];
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert_eq!(h.app.session.doc.appearances.features[&pocket].color, [32, 64, 192]);
        assert_eq!(h.app.session.doc.appearances.faces.len(), 1, "the painted face keeps its own");
        assert_eq!(in_design(&mut h.app).iter().find(|(look, ..)| look.color == [32, 64, 192]).unwrap().1, 1, "In This Design counts it");

        // Opened again it starts from the look the feature has.
        h.app.session.selection = vec![Sel::Feature { id: pocket }];
        h.app.start("appearance.assign");
        let Kind::Appearance(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance editor") };
        assert_eq!((k.apply_to, k.color), (ApplyTo::Features, [32, 64, 192]));
    }

    /// A face picks the feature whose look it takes, a sketch or a merged face picks nothing, and
    /// each Apply To choice keeps its own picks.
    #[test]
    fn apply_to_features_takes_history_steps_and_faces_with_a_certain_maker() {
        let (mut h, pocket) = machined_plate();
        let slot = feature(&h.app, "Slot");
        h.app.run("sketch.create", json!({"plane": "xy"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [-20, 0], "radius": 3})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.features.last().unwrap().id;
        h.app.run("select.clear", json!({})).unwrap();
        h.app.start("appearance.assign");
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:Apply To"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Apply To:Features"}})).unwrap();
        let wall = hit(&h.app, Vec3::new(50.0, 17.0, 5.0));
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.candidate(&h.app.session, &wall), Some(Sel::Feature { id: slot }));
        assert!(crate::timeline::pick_feature_into_dialog(&mut h.app, pocket, Default::default()));
        assert!(crate::timeline::pick_feature_into_dialog(&mut h.app, sketch, Default::default()));
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items, [Sel::Feature { id: pocket }], "a sketch makes no faces");
        assert_eq!(d.pick_refused, Some("appearance.feature_without_faces"));
        h.step(&json!({"click":{"handle":"dialog:Apply To"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Apply To:Faces"}})).unwrap();
        assert!(h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty());
        h.step(&json!({"click":{"handle":"dialog:Apply To"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Apply To:Features"}})).unwrap();
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Feature { id: pocket }]);
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();

        // Two boxes joined flush share their tops: which of them made it is not certain.
        h.app.run("solid.box", json!({"name": "Left", "body_name": "Bar", "corner": [0, 60, 0], "length": 20, "width": 10, "height": 10})).unwrap();
        h.app
            .run("solid.box", json!({"name": "Right", "operation": "join", "corner": [20, 60, 0], "length": 20, "width": 10, "height": 10}))
            .unwrap();
        let world = crate::open_meshing::session_world(&h.app.session);
        let bar = world.body("Bar").unwrap();
        let at = |x: f64| solidcraft_engine::doc::appearance::one_face_at(bar, Vec3::new(x, 65.0, 10.0)).unwrap();
        assert_eq!(at(5.0), at(35.0), "one top");
        assert_eq!(appearance_targets::feature_on(&h.app.session, "Bar", at(5.0)), None);
        let (left, right) = (feature(&h.app, "Left"), feature(&h.app, "Right"));
        h.app.session.selection = vec![Sel::Feature { id: left }];
        h.app.start("appearance.assign");
        h.frames(3);
        assert!(!lit(&h.app, left).contains(&at(5.0)) && !lit(&h.app, right).contains(&at(5.0)));
        assert!(h.widget("Faces left out because another feature may have made them too: 4").is_some(), "top, bottom and both long sides");
    }

    /// A box with a hole whose faces nobody named yet: a Move in place keeps its naming history.
    fn unnamed_plate() -> (crate::scenario::Harness, u64) {
        let mut h = crate::scenario::Harness::new();
        for (command, params) in [
            ("solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})),
            ("solid.hole", json!({"position": [30, 20, 10], "diameter": 8, "depth": "10 mm", "name": "Bore"})),
            ("solid.move", json!({"bodies": ["Plate"], "translate": [1, 0, 0]})),
            ("select.clear", json!({})),
        ] {
            h.app.run(command, params).unwrap();
        }
        crate::timeline::finish_naming();
        let bore = feature(&h.app, "Bore");
        (h, bore)
    }

    fn named(app: &SolveApp) -> bool {
        let world = crate::open_meshing::session_world(&app.session);
        solidcraft_engine::doc::naming::face_names_ready(world.body("Plate").unwrap()).is_some()
    }

    /// What the dialog says about its picks.
    fn says(app: &SolveApp) -> Vec<String> {
        let dialog = app.dialog.as_ref().unwrap();
        let Kind::Appearance(k) = &dialog.kind else { panic!("appearance editor") };
        appearance_targets::notes(app, k, &dialog.inputs[0].items).into_iter().map(|(_, note)| note).collect()
    }

    /// #45714: which faces show a feature's look needs the names of every body's faces, and working
    /// those out can take seconds. The window does not wait for it: nothing is lit and the dialog
    /// says it is looking until a thread has them, and what was found for another model is not shown.
    #[test]
    fn a_features_faces_are_looked_for_behind_the_window() {
        const WAITS: &str = "Looking for the faces that will show the appearance…";
        // The bore's wall, found on another plate, so nobody asks this one for its names.
        let (twin, made) = unnamed_plate();
        let world = crate::open_meshing::session_world(&twin.app.session);
        let plate = world.body("Plate").unwrap();
        let index = (0..plate.body.face_count())
            .find(|face| solidcraft_engine::doc::feature_faces::feature_of_face(plate, *face) == Some(made))
            .expect("the bore's wall");
        let wall = Hit::Face { body: "Plate".into(), index, point: Vec3::new(35.0, 20.0, 5.0) };

        // Picked in the History.
        let (mut h, bore) = unnamed_plate();
        h.app.session.selection = vec![Sel::Feature { id: bore }];
        h.app.start("appearance.assign");
        assert!(!named(&h.app), "nobody named the plate's faces");
        assert!(lit(&h.app, bore).is_empty());
        assert_eq!(says(&h.app), [WAITS]);
        let _ = crate::viewport::build_highlight(&h.app);
        let known = crate::viewport::followed_names_known(&h.app);
        assert!(!named(&h.app), "the window worked the names out");
        assert!(crate::timeline::name_followed(&h.app), "a thread works them out, and the window keeps drawing");
        crate::timeline::finish_naming();
        assert!(named(&h.app));
        assert_ne!(crate::viewport::followed_names_known(&h.app), known, "the light is made again");
        assert_eq!(lit(&h.app, bore), [index]);
        assert_eq!(says(&h.app), ["Faces that will show the appearance: 1"]);
        assert!(!crate::timeline::name_followed(&h.app), "nothing is left to work out");

        // A step added meanwhile makes another model: what was found in the former is not shown.
        for (command, params) in [
            ("solid.hole", json!({"position": [10, 20, 10], "diameter": 4, "depth": "10 mm", "name": "Small"})),
            ("solid.move", json!({"bodies": ["Plate"], "translate": [1, 0, 0]})),
        ] {
            h.app.session.execute(command, &params).unwrap();
        }
        assert!(!named(&h.app));
        assert!(lit(&h.app, bore).is_empty(), "lit as in the former model");
        assert_eq!(says(&h.app), [WAITS]);
        crate::timeline::finish_naming();
        assert!(crate::timeline::name_followed(&h.app));
        crate::timeline::finish_naming();
        assert_eq!(lit(&h.app, bore).len(), 1);
        // So are other picks: each is told of its own faces.
        let small = feature(&h.app, "Small");
        let before = lit(&h.app, bore);
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Feature { id: small }];
        assert_eq!(says(&h.app), ["Faces that will show the appearance: 1"]);
        assert_ne!(lit(&h.app, small), before);

        // Under the pointer, in the view and in the History.
        for in_view in [true, false] {
            let (mut h, bore) = unnamed_plate();
            h.app.start("appearance.assign");
            let dialog = h.app.dialog.as_mut().unwrap();
            let Kind::Appearance(k) = &mut dialog.kind else { panic!("appearance editor") };
            k.apply_to = ApplyTo::Features;
            dialog.inputs[0] = ApplyTo::Features.input();
            if in_view {
                h.app.viewport.hover = Some(wall.clone());
            } else {
                h.app.viewport.hover_feature = Some(bore);
            }
            let under = |app: &SolveApp| {
                if in_view { appearance_targets::hovered(app, app.viewport.hover.as_ref()).len() } else { lit(app, bore).len() }
            };
            assert_eq!(under(&h.app), 0);
            let _ = crate::viewport::round_pick_feedback(&h.app);
            let _ = crate::viewport::build_highlight(&h.app);
            assert!(!named(&h.app), "pointing at it worked the names out");
            assert!(crate::timeline::name_followed(&h.app));
            crate::timeline::finish_naming();
            assert!(named(&h.app));
            assert_eq!(under(&h.app), 1);
        }

        // A click does not wait: it takes the feature of the face it meets.
        let (mut h, bore) = unnamed_plate();
        h.call("ui.view", json!({"view": "top"}));
        h.call("ui.view", json!({"view": "fit"}));
        h.frames(2);
        h.app.start("appearance.assign");
        let dialog = h.app.dialog.as_mut().unwrap();
        let Kind::Appearance(k) = &mut dialog.kind else { panic!("appearance editor") };
        k.apply_to = ApplyTo::Features;
        dialog.inputs[0] = ApplyTo::Features.input();
        assert!(!named(&h.app));
        assert_eq!(crate::viewport::candidate(&h.app, &[wall]).map(|(_, sel)| sel), Some(Sel::Feature { id: bore }));
        let block = h.app.session.doc.features[0].id;
        let on_top = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap()).to_screen(Vec3::new(10.0, 10.0, 10.0)).unwrap();
        h.call("ui.click", json!({"x": on_top.x, "y": on_top.y}));
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, [Sel::Feature { id: block }]);
    }

    /// A sketch has no faces. Selected with features when the dialog opens it is left out, as a click
    /// on it is, and the features get the look; with nothing else selected the dialog opens on bodies.
    #[test]
    fn a_selected_sketch_is_not_taken_with_the_features() {
        let (mut h, pocket) = machined_plate();
        h.app.run("sketch.create", json!({"plane": "xy"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center": [-20, 0], "radius": 3})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        let sketch = h.app.session.doc.features.last().unwrap().id;
        h.app.session.selection = vec![Sel::Feature { id: sketch }, Sel::Feature { id: pocket }];
        h.app.start("appearance.assign");
        h.frames(3);
        let input = &h.app.dialog.as_ref().unwrap().inputs[0];
        assert_eq!((input.label, input.items.as_slice()), ("Features", &[Sel::Feature { id: pocket }][..]));
        h.step(&json!({"click":{"handle":"dialog:ok"}})).unwrap();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.status);
        assert_eq!(h.app.session.doc.appearances.features.keys().collect::<Vec<_>>(), [&pocket]);

        h.app.session.selection = vec![Sel::Feature { id: sketch }];
        h.app.start("appearance.assign");
        let input = &h.app.dialog.as_ref().unwrap().inputs[0];
        assert_eq!((input.label, input.items.len()), ("Bodies", 0));
    }

    /// Remove override says what it did: the message that an inherited appearance is back shows only
    /// when one was taken off, and for a face that shows a feature's look it says so.
    #[test]
    fn remove_override_tells_when_nothing_was_removed() {
        let (mut h, pocket) = machined_plate();
        h.app.run("appearance.assign", json!({"features": [pocket], "color": "#2040c0"})).unwrap();
        let face = |at: Vec3, app: &SolveApp| {
            let Hit::Face { body, index, point } = hit(app, at) else { panic!("a face") };
            Sel::Face { body, index, point }
        };
        let painted = face(Vec3::new(30.0, 30.0, 7.0), &h.app);
        let floor = face(Vec3::new(25.0, 20.0, 4.0), &h.app);
        let remove = |h: &mut crate::scenario::Harness, sel: Sel| {
            h.app.session.selection = vec![sel];
            h.app.start("appearance.assign");
            h.frames(3);
            let undo = h.app.session.undo.len();
            h.step(&json!({"click":{"handle":"dialog:button::Remove override"}})).unwrap();
            h.frames(2);
            let Kind::Appearance(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("appearance editor") };
            let note = k.note.clone().unwrap();
            let steps = h.app.session.undo.len() - undo;
            h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();
            (note, steps)
        };
        assert_eq!(remove(&mut h, painted.clone()), ("Inherited appearance restored".to_owned(), 1));
        // The wall shows the pocket's look now, as the floor did before.
        for shown in [painted, floor] {
            let (note, steps) = remove(&mut h, shown);
            assert!(steps == 0 && note.contains("the feature that made it") && !note.contains("restored"), "{note}");
        }
        assert_eq!(remove(&mut h, Sel::Body { name: "Plate".into() }).1, 1);
        let (note, steps) = remove(&mut h, Sel::Body { name: "Plate".into() });
        assert!(steps == 0 && !note.contains("restored") && !note.is_empty(), "{note}");
    }

    /// A selected component opens the dialog on bodies, as before there was a choice of components.
    #[test]
    fn a_selected_component_opens_the_editor_on_bodies() {
        let (mut h, _) = machined_plate();
        h.app.run("component.from_bodies", json!({"bodies": ["Plate"]})).unwrap();
        let path = h.app.session.doc.first_path(h.app.session.doc.components[0].id);
        h.app.session.selection = vec![Sel::Occurrence { path }];
        h.app.start("appearance.assign");
        let dialog = h.app.dialog.as_ref().unwrap();
        let Kind::Appearance(k) = &dialog.kind else { panic!("appearance editor") };
        assert_eq!((k.apply_to, dialog.inputs[0].label), (ApplyTo::Bodies, "Bodies"));
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:Apply To"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Apply To:Components"}})).unwrap();
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].label, "Components");
    }

    /// Components are picked like bodies: a click on a part takes its placement, whose component
    /// gets the look, and the component's menu opens the editor on it.
    #[test]
    fn apply_to_components_takes_the_placement_clicked() {
        let (mut h, _) = machined_plate();
        h.app.run("component.from_bodies", json!({"bodies": ["Plate"]})).unwrap();
        let component = h.app.session.doc.components[0].id;
        let path = h.app.session.doc.first_path(component);
        h.app.run("select.clear", json!({})).unwrap();
        h.app.start("appearance.assign");
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:Apply To"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Apply To:Components"}})).unwrap();
        let world = crate::open_meshing::session_world(&h.app.session);
        let body = world.bodies[0].name.clone();
        let top = Hit::Face { body, index: 0, point: Vec3::new(5.0, 5.0, 10.0) };
        let mut d = h.app.dialog.take().unwrap();
        let picked = d.candidate(&h.app.session, &top).unwrap();
        assert_eq!(picked, Sel::Occurrence { path: path.clone() });
        d.pick(&h.app.session, picked);
        h.app.dialog = Some(d);
        h.frames(3);
        assert!(h.widget("Every placement of the component will show the appearance.").is_some());
        let commands = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(commands[0].1["components"], json!([h.app.session.doc.components[0].name]));
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();

        let menu = crate::context_menu::items(&h.app, &crate::context_menu::Target::Component { id: component });
        let row = menu.iter().chain(menu.iter().flat_map(|i| &i.children)).find(|i| i.id == "ui.appearance").unwrap().clone();
        crate::context_menu::run_item(&mut h.app, &row, egui::pos2(0.0, 0.0));
        let dialog = h.app.dialog.as_ref().unwrap();
        assert_eq!((dialog.inputs[0].label, dialog.inputs[0].items.as_slice()), ("Components", &[Sel::Occurrence { path }][..]));
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:cancel"}})).unwrap();

        // A name two components have would mean neither: then it is the id.
        h.app.run("component.create", json!({"name": "Twin"})).unwrap();
        let mut doc = (*h.app.session.doc).clone();
        assert_eq!(appearance_targets::component_target(&doc, component), doc.components[0].name);
        doc.components[0].name = "Twin".into();
        assert_eq!(appearance_targets::component_target(&doc, component), component.to_string());
    }
}

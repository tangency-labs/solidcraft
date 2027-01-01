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
    /// Other standards' numbers for the same part.
    pub same_as: Vec<String>,
    /// `metric` or `inch`: the Unit system list shows the families of one at a time.
    pub system: String,
    /// Size names and their table rows.
    pub sizes: Vec<(String, Value)>,
    pub lengths: Option<Vec<f64>>,
    /// It has a metric thread, which the Modeled thread checkbox acts on.
    pub threaded: bool,
    /// The materials its parts are made in, the first its default; empty for a family that is
    /// bought as a unit, such as a bearing.
    pub materials: Vec<String>,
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
                same_as: f.get("same_as").and_then(Value::as_array).into_iter().flatten().filter_map(|s| s.as_str().map(str::to_string)).collect(),
                system: f.get("system").and_then(Value::as_str).unwrap_or("metric").to_string(),
                sizes,
                lengths: f.get("lengths").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()),
                threaded: f.get("threads").is_some_and(Value::is_array),
                materials: f
                    .get("materials")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|m| m.as_str().map(str::to_string)).collect())
                    .unwrap_or_default(),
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
    /// The thread's pitch: 0 the coarse one, else the size's fine pitch before it ([`fine_pitches`]).
    pub pitch: usize,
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
    /// How far the part is moved out of the face along each hole picked, negative into it: a length or an expression.
    pub offset: String,
    /// The part's thread is cut into its body, not cosmetic.
    pub modeled: bool,
    /// The gallery picked the family (`crate::parts_gallery`): its Type and Unit system lists
    /// would be a second way to the same choice, so the dialog shows the size and the rest only.
    pub from_gallery: bool,
    /// The diameter of the hole the size was taken from (none: not sized from a hole).
    pub hole: Option<f64>,
    /// The first pick was looked at for a size (`parts.hole_size`): asked once, so a hole no size
    /// fits is not asked about frame after frame, and a Length the person picks stays.
    pub looked: bool,
    /// The standard it is named by: 0 the family's own, else the entry of its `same_as` before it.
    pub standard: usize,
    /// Index into the family's materials (none: its first, the default).
    pub grade: Option<usize>,
    /// The person chose the size (in the gallery's search or in the Size list), so a picked hole
    /// does not size the part over their choice.
    pub sized: bool,
}

/// The dialog for Insert Part. Started from the gallery (`crate::parts_gallery`) it opens on the
/// family its card named, at the size the gallery's search named.
pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if !matches!(id, "parts.fastener" | "parts.insert" | "parts.library") {
        return None;
    }
    let mut pt = Pt {
        family: 0,
        size: 0,
        pitch: 0,
        length: None,
        typed_length: String::new(),
        name: String::new(),
        lib: None,
        flip: false,
        offset: "0 mm".into(),
        modeled: false,
        from_gallery: false,
        hole: None,
        looked: false,
        standard: 0,
        grade: None,
        sized: false,
    };
    if let Some(pick) = &app.parts_pick {
        pt.from_gallery = true;
        // The gallery has read the library already: reading it again costs most of a second.
        let lib = app.parts_gallery.library().map_or_else(|| library_read(app), <[Family]>::to_vec);
        if let Some(index) = lib.iter().position(|f| f.id == pick.family)
            && let Some(f) = lib.get(index)
        {
            pt.family = index;
            pt.sized = pick.size.is_some();
            let named = pick.size.as_ref().and_then(|size| pitched_sizes(f).find(|(.., name)| name == size));
            (pt.size, pt.pitch) = named.map_or_else(|| (default_size(f), 0), |(size, pitch, _)| (size, pitch));
            pt.length = selected_length(f, pt.size, None);
            // The search may name a material (`m2 a2`): the dialog opens on it.
            pt.grade = pick.grade.as_ref().and_then(|grade| f.materials.iter().position(|m| m.eq_ignore_ascii_case(grade)));
        }
        // The gallery already read it: the dialog's lists and its picture need not read it again.
        pt.lib = Some(lib);
    }
    // Standard Parts itself only lists the library: started from the app it opens the dialog
    // that shows it (#8735), which did nothing before.
    Some((Kind::Part(pt), vec![SelInput::new("parts.holes", FACES | EDGES, true)]))
}

/// The library, read without changing anything: the gallery needs it before its dialog exists.
pub(crate) fn library_read(app: &SolveApp) -> Vec<Family> {
    app.session.scratch().execute("parts.library", &json!({})).map(|v| families(&v)).unwrap_or_default()
}

/// The `picks` a call makes of the faces and edges the dialog has selected: one per pick, with
/// what names it exactly (the body, the face or edge, and a point on it).
fn pick_params(holes: &[Sel]) -> Vec<Value> {
    holes
        .iter()
        .filter_map(|h| match h {
            Sel::Face { body, index, point } => Some(json!({"type": "face", "body": body, "index": index, "point": [point.x, point.y, point.z]})),
            Sel::Edge { body, index, point } => Some(json!({"type": "edge", "body": body, "index": index, "point": [point.x, point.y, point.z]})),
            _ => None,
        })
        .collect()
}

/// What the engine reads of the hole a pick names: its diameter (mm) and the family's size it was
/// made for, where one fits (`parts.hole_size`, the rule `parts.insert` itself makes a part by).
fn hole_size(app: &SolveApp, family: &str, sel: &Sel) -> Option<(f64, Option<String>)> {
    let picks = pick_params(std::slice::from_ref(sel));
    let reply = app.session.scratch().execute("parts.hole_size", &json!({"family": family, "picks": picks})).ok()?;
    let diameter = reply.get("diameter").and_then(Value::as_f64)?;
    Some((diameter, reply.get("size").and_then(Value::as_str).map(str::to_string)))
}

/// The family's other standards that the size, length and thread chosen are in.
fn offered_standards<'a>(f: &'a Family, size: usize, length: Option<usize>, typed: &str, modeled: bool, scale: f64) -> Vec<&'a str> {
    let Some((name, _)) = f.sizes.get(size) else { return Vec::new() };
    let mm = chosen_length(f, size, length, typed, scale).ok().flatten();
    let listed = solidcraft_engine::cmd::part_standards(&f.id, name, mm, f.threaded && modeled);
    f.same_as.iter().map(String::as_str).filter(|s| listed.contains(s)).collect()
}

/// The insert command's parameters for the hole picks: one part seated in each.
/// `scale` is the design's length unit per millimetre, for a length typed without a unit.
pub fn insert_params(lib: &[Family], k: &Pt, holes: &[Sel], scale: f64) -> Result<Value, String> {
    let f = lib.get(k.family).ok_or("the parts library is empty")?;
    if chosen_length(f, k.size, k.length, &k.typed_length, scale).is_err() {
        return Err(tr!("parts.length_unread").to_string());
    }
    let mut p = pitched_recipe(f, k.size, k.pitch, k.length, &k.typed_length, scale).ok_or("pick a size")?;
    if f.threaded && k.modeled {
        p["thread"] = json!("modeled");
    }
    // Only a standard this very part is in: none for a fine pitch.
    if k.pitch == 0
        && let Some(standard) = k.standard.checked_sub(1).and_then(|i| f.same_as.get(i))
        && offered_standards(f, k.size, k.length, &k.typed_length, k.modeled, scale).contains(&standard.as_str())
    {
        p["standard"] = json!(standard);
    }
    // The list always shows a material, so every part inserted here is named with it.
    if let Some(grade) = f.materials.get(k.grade.unwrap_or(0)) {
        p["grade"] = json!(grade);
    }
    let picks = pick_params(holes);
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
    // Along the hole, so only where there is one. Nothing typed, or a plain zero, leaves the part on its face.
    let offset = k.offset.trim();
    if p.get("picks").is_some() && !offset.is_empty() && offset.trim_end_matches(char::is_alphabetic).trim_end() != "0" {
        p["offset"] = json!(offset);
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

/// Whether a length can be typed for a size: one of a family's list, whose parts are made to any
/// length. A size with its own lengths (a tee nut's heights) comes in those only.
fn takes_typed_length(f: &Family, size: usize) -> bool {
    f.lengths.is_some() && f.sizes.get(size).and_then(|(_, row)| row.get("lengths")).and_then(Value::as_array).is_none()
}

/// The Length list's entry in use: a listed length, or the entry after them, for a typed length
/// (#33242). With none chosen, the size's default.
fn selected_length(f: &Family, size: usize, selected: Option<usize>) -> Option<usize> {
    size_lengths(f, size).map(|ls| {
        let entries = ls.len() + usize::from(takes_typed_length(f, size));
        selected.filter(|i| *i < entries).unwrap_or_else(|| default_length(f, size, &ls))
    })
}

/// Whether the Length list stands on its last entry, the one for a typed length.
fn current_length_is_typed(f: &Family, size: usize, selected: Option<usize>) -> bool {
    takes_typed_length(f, size) && f.lengths.as_ref().is_some_and(|ls| selected_length(f, size, selected) == Some(ls.len()))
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

/// The length chosen: `Ok(None)` for a size without lengths, the listed length, or the typed
/// one. `Err` when the typed entry is chosen and its text is not a length.
fn chosen_length(f: &Family, size: usize, length: Option<usize>, typed: &str, scale: f64) -> Result<Option<f64>, ()> {
    let (Some(ls), Some(i)) = (size_lengths(f, size), length) else { return Ok(None) };
    match ls.get(i) {
        Some(mm) => Ok(Some(*mm)),
        None if !takes_typed_length(f, size) => Ok(None),
        None => typed_length_mm(f, typed, scale).map(Some).ok_or(()),
    }
}

/// The fine pitches (mm) a size also comes in, as the library lists them; none for most.
pub(crate) fn fine_pitches(f: &Family, size: usize) -> Vec<f64> {
    let listed = f.sizes.get(size).and_then(|(_, row)| row.get("fine_pitches")).and_then(Value::as_array);
    listed.into_iter().flatten().filter_map(Value::as_f64).collect()
}

/// A size with the thread pitch chosen for it, as the commands take it: `M10`, or `M10x1` for a fine one. A pitch
/// the size does not have is its coarse one.
pub(crate) fn pitched_size(f: &Family, size: usize, pitch: usize) -> Option<String> {
    let (name, _) = f.sizes.get(size)?;
    let fine = pitch.checked_sub(1).and_then(|i| fine_pitches(f, size).get(i).copied());
    Some(fine.map_or_else(|| name.clone(), |p| format!("{name}x{p}")))
}

/// Every size of a family as the commands take it, with its place in the family's sizes and its place in the Pitch
/// list: the coarse `M10` first, then `M10x1.25` and `M10x1`.
pub(crate) fn pitched_sizes(f: &Family) -> impl Iterator<Item = (usize, usize, String)> + '_ {
    (0..f.sizes.len())
        .flat_map(move |size| (0..=fine_pitches(f, size).len()).filter_map(move |pitch| pitched_size(f, size, pitch).map(|name| (size, pitch, name))))
}

/// The standards of a family's parts with a fine pitch, which the parts gallery's search finds it by.
pub(crate) fn fine_standards(family: &str) -> &'static str {
    match family {
        "hex_bolt" => "ISO 8765, ISO 8676",
        "hex_nut" => "ISO 8673",
        "socket_head_cap_screw" => "ISO 12474",
        _ => "",
    }
}

/// The entries of the Pitch list for a size: its coarse pitch, then its fine ones. Empty for a size with one pitch.
/// A thread's designation has its pitch in millimetres whatever the design's units, and so has the list.
pub(crate) fn pitch_labels(f: &Family, size: usize) -> Vec<String> {
    let fine = fine_pitches(f, size);
    let coarse = f.sizes.get(size).and_then(|(_, row)| row.get("pitch")).and_then(Value::as_f64);
    let Some(coarse) = coarse.filter(|_| !fine.is_empty()) else { return Vec::new() };
    let first = tr!("parts.pitch_coarse", pitch = &format!("{coarse} mm")).to_string();
    std::iter::once(first).chain(fine.iter().map(|p| format!("{p} mm"))).collect()
}

/// The catalog selection shared by the insert command and its preview. None when there is no
/// such size, or the length typed in is not one.
fn part_recipe(f: &Family, size_index: usize, length: Option<usize>, typed: &str, scale: f64) -> Option<Value> {
    pitched_recipe(f, size_index, 0, length, typed, scale)
}

/// [`part_recipe`] with a thread pitch, as [`Pt::pitch`] counts them.
fn pitched_recipe(f: &Family, size_index: usize, pitch: usize, length: Option<usize>, typed: &str, scale: f64) -> Option<Value> {
    let mut params = json!({"family": f.id, "size": pitched_size(f, size_index, pitch)?});
    if let Some(mm) = chosen_length(f, size_index, length, typed, scale).ok()? {
        params["length"] = json!(mm);
    }
    Some(params)
}

fn preview_resource(params: &Value) -> String {
    format!("parts.insert:{params}")
}

/// A family's picture: an insert of it with nothing chosen, head up at the origin, which is what
/// the gallery's cards show. `None` for a family the library has no sizes for.
pub(crate) fn picture_recipe(f: &Family) -> Option<Value> {
    let size = default_size(f);
    let mut recipe = part_recipe(f, size, selected_length(f, size, None), "", 1.0)?;
    if let Value::Object(params) = &mut recipe {
        params.insert("point".into(), json!([0.0, 0.0, 0.0]));
        params.insert("direction".into(), json!([0.0, 0.0, 1.0]));
    }
    Some(recipe)
}

/// The resource string of the picture a dialog's part has: what [`prepare_preview`] registers and
/// what the dialog's model view reads. Empty for a family with no part to draw. `scale` is the
/// design's unit scale, which a typed length is read in.
pub(crate) fn preview_resource_of(f: &Family, k: &Pt, scale: f64) -> String {
    pitched_recipe(f, k.size, k.pitch, selected_length(f, k.size, k.length), &k.typed_length, scale)
        .as_ref()
        .map(preview_resource)
        .unwrap_or_default()
}

/// [`preview_resource_of`] for a family's own picture: its default size at its default length,
/// which is what the gallery draws on the family's card.
pub(crate) fn family_picture_resource(f: &Family) -> String {
    let size = default_size(f);
    part_recipe(f, size, selected_length(f, size, None), "", 1.0).as_ref().map(preview_resource).unwrap_or_default()
}

/// The first read of the library, for a dialog the gallery didn't open: it opens on the family's
/// default size, which is not always the first in the list.
fn read_on_opening(app: &SolveApp, k: &mut Pt) {
    if k.lib.is_none() {
        let lib = library_read(app);
        if let Some(f) = lib.get(k.family) {
            k.size = default_size(f);
        }
        k.lib = Some(lib);
    }
}

/// Keep just the current catalog picture in the desktop host across changes and dialog reopenings.
pub(crate) fn prepare_preview(ctx: &egui::Context, app: &mut SolveApp, k: &mut Pt) {
    read_on_opening(app, k);
    let lib = k.lib.get_or_insert_with(|| library_read(app));
    let Some(f) = lib.get(k.family) else { return };
    let scale = crate::prefs::unit_scale(&app.session.doc.units).0;
    let Some(mut recipe) = pitched_recipe(f, k.size, k.pitch, selected_length(f, k.size, k.length), &k.typed_length, scale) else { return };
    let resource = preview_resource(&recipe);
    let slot = egui::Id::unique("sc_part_picture");
    let previous = ctx.data(|d| d.get_temp::<String>(slot));
    // A picture already drawn for this resource is shown as it is: the gallery hands its card's
    // over, so opening the dialog on that part draws nothing again. Its textures go with the
    // gallery though, so the picture is only there while they are.
    let drawn = ctx.data(|d| d.get_temp::<std::sync::Arc<crate::ui_kit::PreviewTextures>>(egui::Id::unique(resource.as_str())).is_some());
    if previous.as_deref() == Some(resource.as_str()) && drawn {
        return;
    }
    if let Some(previous) = previous {
        crate::tool_form::register_model_preview(ctx, &previous, None);
    }
    if drawn {
        ctx.data_mut(|d| d.insert_temp(slot, resource));
        return;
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
    read_on_opening(app, k);
    let lib = k.lib.get_or_insert_with(|| library_read(app));
    let Some(f) = lib.get(k.family) else {
        host.fields(vec![Field::hint("parts_unavailable", solidcraft_ui_text::tr_label("the parts library is not available"))]);
        return;
    };
    // The first hole picked sizes the part, while the size is still the family's own default: a
    // person who has picked a size keeps it, and a gallery card that named one is not overridden.
    // The engine says which size the hole was made for (#27506). It is asked once: asking on every
    // frame would keep putting the Length back to the default, so a length picked here could never
    // be kept.
    if !k.looked
        && !k.sized
        && k.size == default_size(f)
        && let Some(sel) = inputs.first().and_then(|i| i.items.first())
    {
        k.looked = true;
        if let Some((hole, size)) = hole_size(app, &f.id, sel) {
            k.hole = Some(hole);
            if let Some(index) = size.and_then(|size| f.sizes.iter().position(|(name, _)| *name == size)) {
                // The length index belonged to the size the hole changes: the new size takes its
                // own, unless a length was picked here, which stays.
                if k.length == selected_length(f, k.size, None) {
                    k.length = None;
                }
                k.size = index;
            }
        }
    }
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
    let pitches = pitch_labels(f, k.size);
    let pitch_names: Vec<_> = pitches.iter().map(String::as_str).collect();
    let mut pitch = k.pitch.min(pitches.len().saturating_sub(1));
    let fine_pitch = pitch.checked_sub(1).and_then(|i| fine_pitches(f, k.size).get(i).copied());
    let lengths: Vec<_> = size_lengths(f, k.size).iter().flatten().map(|mm| length_label(app, &f.id, *mm)).collect();
    // After a family's listed lengths comes one more entry, for a length typed in (#33242).
    let other = takes_typed_length(f, k.size).then(|| tr!("parts.length_other"));
    let length_names: Vec<_> = lengths.iter().map(String::as_str).chain(other).collect();
    let scale = crate::prefs::unit_scale(&app.session.doc.units).0;
    let typed = current_length_is_typed(f, k.size, k.length);
    let unread = typed && !k.typed_length.trim().is_empty() && typed_length_mm(f, &k.typed_length, scale).is_none();
    let typed_hint = if f.system == "inch" { "10 in" } else { "150 mm" };
    let offered = offered_standards(f, k.size, k.length, &k.typed_length, k.modeled, scale);
    let current_length = selected_length(f, k.size, k.length);
    let resource = pitched_recipe(f, k.size, k.pitch, current_length, &k.typed_length, scale).as_ref().map(preview_resource).unwrap_or_default();
    let mut length = current_length.unwrap_or(0);
    let systems = SYSTEMS.map(|s| s.1);
    // Picked in the gallery, the family is chosen already: its Type and Unit system lists would be
    // a second way to the same choice, so only what is left to say is asked for.
    let mut fields = Vec::new();
    if !k.from_gallery {
        fields.push(Field::choice("pt_system", "Unit system", &mut system, &systems));
        fields.push(Field::choice("pt_family", "Type", &mut family, &refs));
    }
    // A pick of the size already shown is still a choice: the control reports its own pick, so a
    // hole picked afterwards does not size the part over it.
    let mut size_picked = false;
    fields.push(Field::pick_choice("pt_size", "Size", &mut size, &sizes, &mut size_picked));
    if !pitch_names.is_empty() {
        fields.push(Field::choice("pt_pitch", tr!("parts.dimension.pitch"), &mut pitch, &pitch_names));
    }
    if current_length.is_some() {
        fields.push(Field::choice("pt_len", "Length", &mut length, &length_names));
    }
    if typed {
        fields.push(Field::text("pt_len_typed", tr!("parts.length_typed"), &mut k.typed_length, typed_hint));
        if unread {
            fields.push(Field::error_status("pt_len_unread", tr!("parts.length_unread")));
        }
    }
    // The same part by another standard's number, which its name and part number then carry.
    // `k.standard` counts in the family's whole list; the choice shows the ones this part is in.
    let standards: Vec<&str> = std::iter::once(f.standard.as_str()).chain(offered.iter().copied()).collect();
    let chosen = k.standard.checked_sub(1).and_then(|i| f.same_as.get(i));
    let shown_standard = chosen.and_then(|c| offered.iter().position(|s| s == c)).map_or(0, |i| i + 1);
    let mut standard = shown_standard;
    if !offered.is_empty() && fine_pitch.is_none() {
        fields.push(Field::choice("pt_standard", "Standard", &mut standard, &standards));
    }
    // What it is made of, for a family that comes in materials: a bearing is bought as a unit.
    let materials: Vec<&str> = f.materials.iter().map(String::as_str).collect();
    let mut grade = k.grade.unwrap_or(0).min(materials.len().saturating_sub(1));
    if !materials.is_empty() {
        fields.push(Field::choice("pt_grade", "Material", &mut grade, &materials));
    }
    fields.extend(thread_fields(f, &mut k.modeled));
    fields.push(Field::toggle("pt_flip", "Flip", &mut k.flip).target("sketch_palette:toggle:pt_flip"));
    // Along each hole picked: before one is, there is nothing to move along.
    if inputs.first().is_some_and(|i| !i.items.is_empty()) {
        fields.push(Field::expr("pt_offset", "Offset", &mut k.offset, "").with_help(tr!("parts.offset_help")));
    }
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
        .filter(|(key, _)| !matches!(key.as_str(), "size" | "default_length" | "default_size" | "in_standard" | "lengths" | "fine_pitches"))
        .map(|(key, value)| {
            let value = &fine_pitch.filter(|_| key == "pitch").map_or_else(|| value.clone(), |p| json!(p));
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
    if size_picked {
        k.sized = true;
    }
    if let Some(index) = next_family
        && let Some(next) = lib.get(index)
    {
        k.family = index;
        k.size = default_size(next);
        k.pitch = 0;
        k.length = selected_length(next, k.size, None);
        k.modeled &= next.threaded;
        k.standard = 0;
        // Another family comes in another set of materials: its default.
        k.grade = None;
    } else if size != k.size && size < f.sizes.len() {
        k.size = size;
        k.pitch = 0;
        k.sized = true;
        k.length = selected_length(f, size, None);
    } else {
        // A pitch belongs to the size it was picked for: a hole picked later does not size the part.
        k.sized |= pitch != k.pitch;
        k.pitch = pitch;
        k.length = selected_length(f, k.size, Some(length));
    }
    // Only a pick changes it: a standard hidden for one length is still chosen at another.
    if next_family.is_none() && standard != shown_standard {
        k.standard = standard.checked_sub(1).and_then(|i| offered.get(i)).and_then(|s| f.same_as.iter().position(|a| a == s)).map_or(0, |i| i + 1);
    }
    if next_family.is_none() && grade != k.grade.unwrap_or(0) && grade < materials.len() {
        k.grade = Some(grade);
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
        "barrel_diameter" => "parts.dimension.barrel_diameter",
        "bore" => "parts.dimension.bore",
        "boundary" => "parts.dimension.boundary",
        "crown_radius" => "parts.dimension.crown_radius",
        "d" => "parts.dimension.d",
        "dog_diameter" => "parts.dimension.dog_diameter",
        "dog_length" => "parts.dimension.dog_length",
        "fine_pitches" => "parts.dimension.fine_pitches",
        "flange_diameter" => "parts.dimension.flange_diameter",
        "flange_thickness" => "parts.dimension.flange_thickness",
        "free_height" => "parts.dimension.free_height",
        "head_diameter" => "parts.dimension.head_diameter",
        "head_height" => "parts.dimension.head_height",
        "height" => "parts.dimension.height",
        "id_chamfer" => "parts.dimension.id_chamfer",
        "inner" => "parts.dimension.inner",
        "lengths" => "parts.dimension.lengths",
        "max_round_length" => "parts.dimension.max_round_length",
        "od_chamfer" => "parts.dimension.od_chamfer",
        "outer" => "parts.dimension.outer",
        "pitch" => "parts.dimension.pitch",
        "point_flat_diameter" => "parts.dimension.point_flat_diameter",
        "recess" => "parts.dimension.recess",
        "recess_depth" => "parts.dimension.recess_depth",
        "shoulder" => "parts.dimension.shoulder",
        "socket" => "parts.dimension.socket",
        "socket_depth" => "parts.dimension.socket_depth",
        "thickness" => "parts.dimension.thickness",
        "thread" => "parts.dimension.thread",
        "thread_length" => "parts.dimension.thread_length",
        "width" => "parts.dimension.width",
        "opening" => "parts.dimension.opening",
        "slot_depth" => "parts.dimension.slot_depth",
        "slot_width" => "parts.dimension.slot_width",
        "wing_span" => "parts.dimension.wing_span",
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
                        ("pt_size", Element::Choice { selected, picked, .. }) => {
                            if let Some(size) = self.next_size.take() {
                                *selected = size;
                                // The control reports its own pick, as a click does.
                                if let Some(picked) = picked {
                                    *picked = true;
                                }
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
            same_as: Vec::new(),
            system: "metric".into(),
            sizes: vec![],
            lengths: None,
            threaded: false,
            materials: vec![],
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
        assert_eq!(part_recipe(tee, m6, Some(1), "", 1.0).map(|r| r["length"].clone()), Some(json!(13.3)));
        assert_eq!(part_recipe(tee, m6, selected_length(tee, m6, Some(5)), "", 1.0).map(|r| r["length"].clone()), Some(json!(10.3)));
        let shcs = &lib()[0];
        assert_eq!(size_lengths(shcs, 1), shcs.lengths.clone());
        // Only a family's list goes on to a typed length (#33242): a tee nut comes in its heights.
        assert!(takes_typed_length(shcs, 1) && !takes_typed_length(tee, m6));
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

    /// The materials a family comes in are its own list, the first its default, and a family
    /// bought as a unit has none (#24215). The material always reaches the command, so every part
    /// inserted from this dialog is named with what it is made of.
    #[test]
    fn the_material_reaches_the_insert() {
        let l = families(&json!({"families": [
            {"family": "socket_head_cap_screw", "name": "Socket head cap screw",
             "sizes": [{"size": "M3", "default_length": 8}], "lengths": [8, 10],
             "materials": ["8.8", "10.9", "12.9", "A2", "A4", "Aluminium"]},
            {"family": "bearing", "name": "Bearing", "sizes": [{"size": "608"}], "lengths": null},
        ]}));
        assert_eq!(l[0].materials.get(3).map(String::as_str), Some("A2"));
        assert!(l[1].materials.is_empty(), "a bearing is bought as a unit");
        let mut k = Pt {
            family: 0,
            size: 0,
            pitch: 0,
            length: None,
            typed_length: String::new(),
            name: String::new(),
            lib: None,
            flip: false,
            offset: "0 mm".into(),
            modeled: false,
            from_gallery: true,
            hole: None,
            looked: false,
            standard: 0,
            grade: None,
            sized: false,
        };
        assert_eq!(insert_params(&l, &k, &[], 1.0).unwrap()["grade"], json!("8.8"), "the list's first is the default");
        k.grade = Some(3);
        assert_eq!(insert_params(&l, &k, &[], 1.0).unwrap()["grade"], json!("A2"));
        k.family = 1;
        assert!(insert_params(&l, &k, &[], 1.0).unwrap().get("grade").is_none());
    }

    /// A hole pick seats the part (`picks`, preserving the picked face or edge), several picks
    /// seat it in each hole (#9341, #27268); without one it goes to the origin along Z.
    #[test]
    fn insert_params_for_picks() {
        let l = lib();
        let k = Pt {
            family: 0,
            size: 1,
            pitch: 0,
            length: Some(2),
            typed_length: String::new(),
            name: String::new(),
            lib: None,
            flip: false,
            offset: "0 mm".into(),
            modeled: false,
            from_gallery: false,
            hole: None,
            looked: false,
            standard: 0,
            grade: None,
            sized: false,
        };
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
            pitch: 0,
            length: None,
            typed_length: String::new(),
            name: "Front bearing".into(),
            lib: None,
            flip: false,
            offset: "0 mm".into(),
            modeled: false,
            from_gallery: false,
            hole: None,
            looked: false,
            standard: 0,
            grade: None,
            sized: false,
        };
        let p = insert_params(&l, &k, &[], 1.0).unwrap();
        assert_eq!(p["point"], json!([0.0, 0.0, 0.0]));
        assert_eq!(p["name"], "Front bearing");
        assert!(p.get("length").is_none());
        assert!(insert_params(&[], &k, &[], 1.0).is_err());
    }

    /// #31199: the offset goes with the holes picked, as it was typed, so an expression stays one. A plain zero is not
    /// sent, and neither is an offset without a hole.
    #[test]
    fn an_offset_is_inserted_with_the_holes_picked() {
        let l = lib();
        let hole = [Sel::Face { body: "Body1".into(), index: 3, point: Vec3::new(5.0, 0.0, 10.0) }];
        let mut app = SolveApp::new(Default::default(), Default::default());
        let Some((Kind::Part(mut k), inputs)) = start(&app, "parts.fastener") else { panic!("Insert Fastener opens") };
        app.parts_pick = None;
        for (typed, sent) in [("0 mm", None), ("", None), (" -2.5 mm ", Some("-2.5 mm")), ("gap - 8 mm", Some("gap - 8 mm"))] {
            k.offset = typed.into();
            assert_eq!(insert_params(&l, &k, &hole, 1.0).unwrap().get("offset"), sent.map(|t| json!(t)).as_ref(), "{typed:?}");
            assert!(insert_params(&l, &k, &[], 1.0).unwrap().get("offset").is_none(), "{typed:?} with no hole");
        }

        // A bare number is in the design's unit, as in every other length field; a zero of any unit is none.
        app.session.execute("document.units", &json!({"units": "in"})).unwrap();
        for (typed, mm) in [("1", Some(25.4)), ("-0.5", Some(-12.7)), ("2 mm", Some(2.0)), ("0", None), ("0 cm", None), ("", None)] {
            k.offset = typed.into();
            let d = crate::dialogs::Dialog::new(Kind::Part(k.clone()), vec![SelInput { items: hole.to_vec(), ..inputs[0].clone() }]);
            let (_, params) = crate::dialogs::apply_commands(&app, &d).unwrap().remove(0);
            let sent = params["offset"].as_str().map(|t| app.session.doc.eval(t, solidcraft_engine::doc::expr::Kind::Length).unwrap());
            assert_eq!(sent.is_some(), mm.is_some(), "{typed:?}: {params}");
            assert!(sent.zip(mm).is_none_or(|(a, b)| (a - b).abs() < 1e-9), "{typed:?}: {sent:?}, not {mm:?}");
        }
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
            pitch: 0,
            length: Some(length),
            typed_length: typed.into(),
            name: String::new(),
            lib: None,
            flip: false,
            offset: "0 mm".into(),
            modeled: false,
            from_gallery: false,
            hole: None,
            looked: false,
            standard: 0,
            grade: None,
            sized: false,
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
        let k = Pt {
            family: 0,
            size: 1,
            pitch: 0,
            length: Some(2),
            typed_length: String::new(),
            name: String::new(),
            lib: None,
            flip: true,
            offset: "0 mm".into(),
            modeled: false,
            from_gallery: false,
            hole: None,
            looked: false,
            standard: 0,
            grade: None,
            sized: false,
        };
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
        let k = Pt {
            family: washer,
            size: 0,
            pitch: 0,
            length: None,
            typed_length: String::new(),
            name: String::new(),
            lib: None,
            flip: false,
            offset: "0 mm".into(),
            modeled: true,
            from_gallery: false,
            hole: None,
            looked: false,
            standard: 0,
            grade: None,
            sized: false,
        };
        assert!(insert_params(&l, &k, &[], 1.0).unwrap().get("thread").is_none());
    }

    /// #42212: a size with fine pitches has a Pitch list, coarse first; the pitch picked goes into the size the
    /// command gets, and another size starts on its coarse pitch again.
    #[test]
    fn the_pitch_list_picks_a_fine_thread() {
        let _english = solidcraft_ui_text::scope("en");
        let chosen = |h: &crate::scenario::Harness| {
            let Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
            commands(&h.app, k, &[]).unwrap()[0].1["size"].clone()
        };
        let pitches = |h: &crate::scenario::Harness| {
            let Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
            pitch_labels(&k.lib.as_ref().unwrap()[k.family], k.size)
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.start("parts.insert");
        h.frames(3);
        assert_eq!((chosen(&h), pitches(&h).len()), (json!("M2"), 0), "M2 has one pitch and no list");
        crate::dialogs_thread::tests::choose(&mut h, "Size", "M10");
        h.frames(3);
        assert_eq!(chosen(&h), "M10");
        assert_eq!(pitches(&h), ["1.5 mm (coarse)", "1.25 mm", "1 mm"]);
        crate::dialogs_thread::tests::choose(&mut h, "Pitch", "1 mm");
        h.frames(3);
        assert_eq!(chosen(&h), "M10x1");
        crate::dialogs_thread::tests::choose(&mut h, "Size", "M12");
        h.frames(3);
        assert_eq!(chosen(&h), "M12", "another size starts on its coarse pitch");
    }

    /// A size picked in the list is the person's choice even when it is the one already shown: the
    /// Size control reports its own pick, so a hole picked afterwards does not size the part over
    /// it. The dialog opens on a socket head cap screw's default, M2, and the hole is M6's.
    #[test]
    fn a_size_picked_before_a_hole_stays() {
        let chosen = |h: &crate::scenario::Harness| {
            let Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
            commands(&h.app, k, &[]).unwrap()[0].1.clone()
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.run("solid.hole", json!({"position": [20, 15, 10], "diameter": 6.4})).unwrap();
        h.app.start("parts.insert");
        h.frames(3);
        let name = chosen(&h)["size"].clone();
        assert_eq!(name, json!("M2"), "the dialog opens on the family's default: {:?}", chosen(&h));
        // The person picks that same size in the list: the control reports the pick.
        crate::dialogs_thread::tests::choose(&mut h, "Size", "M2");
        h.frames(3);
        // Then a hole that would size the part to M6.
        let body = crate::open_meshing::session_world(&h.app.session).bodies.first().map(|b| b.name.clone()).unwrap();
        let world = crate::open_meshing::session_world(&h.app.session);
        let solid = world.body(&body).unwrap();
        let count = solid.body.faces(1e-6).map(|faces| faces.len()).unwrap_or(0);
        let wall = (0..count)
            .find(|i| matches!(solidcraft_engine::kernel::face_surface(&solid.body, *i), Some(solidcraft_engine::kernel::FaceSurface::Cylinder { radius, .. }) if (radius - 3.2).abs() < 1e-6))
            .expect("the hole's wall");
        h.app.session.selection = vec![Sel::Face { body: body.clone(), index: wall, point: Vec3::new(23.2, 15.0, 5.0) }];
        h.frames(4);
        assert_eq!(chosen(&h)["size"], json!("M2"), "the picked size stays: {:?}", chosen(&h));
    }

    /// A Length picked after a hole sized the part stays picked (#24972): the sizing runs once, so
    /// a later frame no longer puts the length back to the size's default. The hole is the one
    /// that sizes to the family's own default, the case where the old rule never stopped.
    #[test]
    fn a_length_picked_after_a_hole_stays() {
        use solidcraft_engine::kernel::FaceSurface;
        let chosen = |h: &crate::scenario::Harness| {
            let Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
            commands(&h.app, k, &[]).unwrap()[0].1.clone()
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        // 1.6 mm is M2's tap drill, and M2 is the size a socket head cap screw opens on.
        h.app.run("solid.hole", json!({"position": [20, 15, 10], "diameter": 1.6})).unwrap();
        let body = crate::open_meshing::session_world(&h.app.session).bodies.first().map(|b| b.name.clone()).unwrap();
        let world = crate::open_meshing::session_world(&h.app.session);
        let solid = world.body(&body).unwrap();
        let count = solid.body.faces(1e-6).map(|faces| faces.len()).unwrap_or(0);
        let wall = (0..count)
            .find(|i| matches!(solidcraft_engine::kernel::face_surface(&solid.body, *i), Some(FaceSurface::Cylinder { radius, .. }) if (radius - 0.8).abs() < 1e-6))
            .expect("the hole's wall");
        h.app.session.selection = vec![Sel::Face { body: body.clone(), index: wall, point: Vec3::new(20.8, 15.0, 5.0) }];
        h.app.start("parts.insert");
        h.frames(3);
        assert_eq!(chosen(&h)["size"], json!("M2"), "{:?}", chosen(&h));
        // Picking a length in the list sets it on the dialog, as the click does: 20 mm is the
        // eighth standard length, and M2's own default is 5 mm.
        let Kind::Part(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("not Insert Part") };
        k.length = Some(8);
        h.frames(4);
        assert_eq!(chosen(&h)["length"], json!(20.0), "the picked length stays: {:?}", chosen(&h));
    }

    /// The named body's wall of a bore of `radius` mm: what a person clicks in the hole.
    fn bore_wall(h: &crate::scenario::Harness, radius: f64) -> (String, usize) {
        use solidcraft_engine::kernel::FaceSurface;
        let body = crate::open_meshing::session_world(&h.app.session).bodies.first().map(|b| b.name.clone()).expect("a body");
        let world = crate::open_meshing::session_world(&h.app.session);
        let solid = world.body(&body).expect("the body");
        let count = solid.body.faces(1e-6).map(|faces| faces.len()).unwrap_or(0);
        let wall = (0..count)
            .find(|i| matches!(solidcraft_engine::kernel::face_surface(&solid.body, *i), Some(FaceSurface::Cylinder { radius: r, .. }) if (r - radius).abs() < 1e-6))
            .expect("the hole's wall");
        (body, wall)
    }

    /// A size the gallery's search named is the person's choice even where it is the family's own
    /// default, so a hole picked afterwards does not size the part over it (#27506, the Size case
    /// CodeRabbit found: M2 is what a socket head cap screw opens on).
    #[test]
    fn a_gallery_size_the_search_named_is_not_sized_over() {
        let chosen = |h: &crate::scenario::Harness| {
            let Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
            commands(&h.app, k, &[]).unwrap()[0].1.clone()
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.run("solid.hole", json!({"position": [20, 15, 10], "diameter": 6.4})).unwrap();
        let (body, wall) = bore_wall(&h, 3.2);
        h.app.parts_pick = Some(crate::parts_gallery::Pick { family: "socket_head_cap_screw".into(), size: Some("M2".into()), grade: None });
        h.app.session.selection = vec![Sel::Face { body, index: wall, point: Vec3::new(23.2, 15.0, 5.0) }];
        h.app.start("parts.insert");
        h.frames(4);
        assert_eq!(chosen(&h)["size"], json!("M2"), "the size the search named stays: {:?}", chosen(&h));
    }

    /// Opened from the gallery with no size named, the hole the part is dropped in sizes it — M6
    /// for a Ø6.4 mm hole — and does so once: a Length picked afterwards stays (#27506).
    #[test]
    fn a_hole_sizes_a_gallery_part_once() {
        let chosen = |h: &crate::scenario::Harness| {
            let Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
            commands(&h.app, k, &[]).unwrap()[0].1.clone()
        };
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.run("solid.hole", json!({"position": [20, 15, 10], "diameter": 6.4})).unwrap();
        let (body, wall) = bore_wall(&h, 3.2);
        h.app.parts_pick = Some(crate::parts_gallery::Pick { family: "socket_head_cap_screw".into(), size: None, grade: None });
        h.app.session.selection = vec![Sel::Face { body, index: wall, point: Vec3::new(23.2, 15.0, 5.0) }];
        h.app.start("parts.insert");
        h.frames(4);
        assert_eq!(chosen(&h)["size"], json!("M6"), "the hole sizes the part: {:?}", chosen(&h));
        // A length picked in the list is kept: the sizing ran once, on the frame the hole arrived.
        let Kind::Part(k) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("not Insert Part") };
        k.length = Some(8);
        h.frames(4);
        assert_eq!(chosen(&h)["length"], json!(20.0), "the picked length stays: {:?}", chosen(&h));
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

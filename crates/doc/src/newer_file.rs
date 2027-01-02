//! A design a newer SolidCraft saved: it opens, with a warning, and saving it loses nothing.
//!
//! A newer format number, or a change the file names that this build doesn't have, says a newer
//! build saved the file. It may use nothing this build lacks, so it is read as usual. When part of
//! it can't be read, that part stays out of the way and the rest opens:
//! - a feature this build can't read keeps its place on the timeline as
//!   [`FeatureKind::NewerFileFeature`](crate::FeatureKind::NewerFileFeature), which reports an error when evaluated;
//! - a parameter or a point cloud it can't read is left out;
//! - so is a joint or another record of the assembly it can't read, with the motion links, studies
//!   and traces that name a joint left out ([`read_assembly_around`]);
//! - any other top-level section it can't read is left out whole;
//! - a field it doesn't know, which typed reading would drop, is noticed by comparing the file
//!   with what was read; so is a setting it doesn't know of a weld in a symbol standard it doesn't
//!   know ([`without_newer_weld_settings`]).
//!
//! A top-level record list past its ceiling (features, parameters, components, occurrences, timeline
//! folders) is not salvaged in a newer file: it is refused with the update hint ([`unreadable`]),
//! before anything of it is built.
//!
//! All of these are named in [`NewerFile::not_understood`] and go back into the file when it is
//! saved ([`restore`]), as they came. What keeps them is the shared `solidcraft_format::newer`; what
//! is a design's (its features kept as placeholders, its parameters left out, the sections a design
//! can't open without) is here. Saving keeps the file's own format number and change list:
//! the file still holds what the newer build wrote, and a lower number would make that build
//! upgrade its own data as if it were old. What can't be put back because the design changed around
//! it ([`not_kept`]) is said in the reply to the save.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use solidcraft_format::newer::{leave_out_unreadable, looks_default, read_around, short};

use crate::format::{self, DESIGN, Newer};
use crate::{DocError, Document, Result};

pub use solidcraft_format::newer::NewerFile;

/// The app, as a newer file's notice names it.
const APP: &str = "SolidCraft";
/// How a [`RawFeature`] is written while it is inside this build; [`restore`] unwraps it.
const FOREIGN_TAG: &str = "newer_file_feature";
/// Sections a design can't open without: filled in when the file's can't be read.
const CORE: [&str; 3] = ["name", "params", "features"];
/// Fields a design container adds beside what a design holds; not unknown to this build.
const CONTAINER_ONLY: [&str; 6] = ["step_blob", "mesh_blob", "image_blob", "points_blob", "hdr_blob", "texture_blob"];

/// The longest list of point clouds read one at a time to find those this build can't read. A
/// longer one is left out whole.
const MAX_CLOUD_TRIES: usize = 1_000;

/// The lists of the assembly read one record at a time, and what the notice calls a record of each.
/// Not among them: what a solve or Update Links works out again (`poses`) and the item numbers,
/// which go by the whole list.
const ASSEMBLY_LISTS: [(&str, &str); 10] = [
    ("joints", "joint"),
    ("origins", "joint origin"),
    ("links", "motion link"),
    ("contact_sets", "contact set"),
    ("intended_contacts", "intended contact"),
    ("studies", "motion study"),
    ("traces", "motion trace"),
    ("exploded", "exploded view"),
    ("rigid_groups", "rigid group"),
    ("mirrors", "mirrored occurrence"),
];

/// The most records of an assembly read one at a time to find those this build can't read. An
/// assembly with more in the lists that don't read is left out whole.
const MAX_ASSEMBLY_TRIES: usize = 10_000;

/// How much of the name of a record of the assembly the notice says.
const MAX_NAME_CHARS: usize = 60;

/// A feature as a newer build wrote it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RawFeature(pub Box<Value>);

impl RawFeature {
    /// The kind of feature it says it is.
    pub fn kind(&self) -> &str {
        self.0.get("type").and_then(Value::as_str).unwrap_or("unnamed")
    }

    /// Why it doesn't build here.
    pub fn why(&self) -> String {
        format!("saved by a newer SolidCraft: this version can't read a `{}` feature. Update SolidCraft to build it; saving keeps it", self.kind())
    }
}

/// What a design `newer` says a newer build saved holds that this build doesn't read: nothing
/// left out of it yet (a design container's reader adds what it leaves out).
pub fn newer_file(newer: &Newer) -> NewerFile {
    NewerFile::new(APP, newer)
}

/// Read a design a newer build saved, or say why it truly can't be read.
pub(crate) fn read(
    mut raw: Value,
    version: u32,
    applied: Option<Vec<String>>,
    newer: Newer,
    drawing_text: Option<&[&serde_json::value::RawValue]>,
) -> Result<Document> {
    let applied_names = applied.as_deref();
    let mut file = newer_file(&newer);
    let (mut doc, read_as) = match format::decode(raw.clone(), version, applied_names, drawing_text) {
        Ok(doc) => (doc, raw),
        Err(_) => {
            // `file` takes what is left out of `raw`
            let around = |raw: &mut Value, file: &mut NewerFile| {
                let mut foreign = BTreeMap::new();
                let mut doc = salvage(raw, version, applied_names, file, &mut foreign, drawing_text)?;
                fill_foreign(&mut doc, foreign);
                Ok::<Document, String>(doc)
            };
            let aside = without_newer_weld_settings(&raw).and_then(|mut most| {
                let mut kept = newer_file(&newer);
                let doc = around(&mut most, &mut kept).ok()?;
                // Compared below with the file's own welds, which finds what was set aside. None where the
                // welds were left out all the same: then read as if nothing had been.
                *most.get_mut("welds")? = raw.get("welds")?.clone();
                Some((doc, most, kept))
            });
            if let Some((doc, most, kept)) = aside {
                file = kept;
                (doc, most)
            } else {
                let doc = around(&mut raw, &mut file).map_err(|why| unreadable(&newer, &why))?;
                (doc, raw)
            }
        }
    };
    doc.tangents_estimated = DESIGN.predates_change(version, applied_names, format::TANGENTS_EXACT);
    let mut upgraded = read_as;
    // Compared with what was read, the file's own shape after the same upgrade.
    format::upgrade(&mut upgraded, version, applied_names)?;
    let mut known = serde_json::to_value(&doc).map_err(|e| DocError::Invalid(format!("design file: {e}")))?;
    // Repairs are understood edits, not fields to restore from the newer file.
    // Keep unknown fields on surviving curves while aligning only repair-owned data.
    if let (Some(raw_features), Some(known_features)) =
        (upgraded.get_mut("features").and_then(Value::as_array_mut), known.get("features").and_then(Value::as_array))
    {
        for (raw, known) in raw_features.iter_mut().zip(known_features) {
            if let (Some(raw), Some(known)) = (raw.as_object_mut(), known.as_object()) {
                crate::pick_distances::leave_out_dropped(raw, known);
            }
            let (Some(raw), Some(known)) = (raw.get_mut("sketch"), known.get("sketch")) else { continue };
            let Some(repaired) = known.get("curves").and_then(Value::as_array) else { continue };
            if let Some(curves) = raw.get_mut("curves").and_then(Value::as_array_mut) {
                let mut original: BTreeMap<String, Value> = curves.drain(..).filter_map(|c| Some((c.get("id")?.as_str()?.to_owned(), c))).collect();
                for curve in repaired {
                    let mut value = curve.get("id").and_then(Value::as_str).and_then(|id| original.remove(id)).unwrap_or_else(|| curve.clone());
                    if let Some(object) = value.as_object_mut() {
                        for key in ["handles", "spline_handle_of", "spline_control_polygon_of", "cut_from", "construction"] {
                            if let Some(v) = curve.get(key) {
                                object.insert(key.into(), v.clone());
                            } else {
                                object.remove(key);
                            }
                        }
                    }
                    curves.push(value);
                }
            }
            // Dropped guides can remove constraints or remap surviving curve indices.
            if let (Some(original), Some(repaired)) =
                (raw.get_mut("constraints").and_then(Value::as_array_mut), known.get("constraints").and_then(Value::as_array))
            {
                let mut by_id: BTreeMap<String, Value> =
                    original.drain(..).filter_map(|value| Some((value.get("id")?.as_str()?.to_owned(), value))).collect();
                for constraint in repaired {
                    let mut value =
                        constraint.get("id").and_then(Value::as_str).and_then(|id| by_id.remove(id)).unwrap_or_else(|| constraint.clone());
                    if let (Some(target), Some(source)) = (value.as_object_mut(), constraint.as_object()) {
                        target.extend(source.clone());
                    }
                    original.push(value);
                }
            }
            if let Some(counters) = known.get("counters") {
                raw["counters"] = counters.clone();
            }
        }
    }
    // Files reads legacy plugin data and saves it as container parts. Exclude only this
    // understood top-level field: restoring stale legacy text would make a partial copy's
    // documented omissions look like new read failures on every reopen.
    if let Some(object) = upgraded.as_object_mut() {
        object.remove("plugin_data");
    }
    leave_read_parts(&mut upgraded);
    open_complexes(&mut upgraded);
    open_complexes(&mut known);
    file.compare(&upgraded, &known, FOREIGN_TAG, &CONTAINER_ONLY);
    // A file with a change this build doesn't know can still be from before one it does.
    format::keep_mesh_centres(&mut doc, version, applied_names);
    if newer.format > newer.reads_up_to {
        // The file's own number and list: it still holds what that build wrote.
        doc.format = DESIGN.format_string(newer.format);
        doc.format_pending = applied.unwrap_or_default();
    } else {
        // Upgraded to this build's format; the changes it doesn't know are still in it.
        doc.format_pending.extend(newer.unknown_changes.iter().cloned());
    }
    doc.newer_file = Some(Arc::new(file));
    Ok(doc)
}

/// Take out of `upgraded` the names of the parts a container's reader reads an import's records and
/// a point cloud's numbers from. Not in [`CONTAINER_ONLY`], which goes for every record: a newer
/// build may use these names in a record where this build doesn't read them, and there they are
/// unknown fields to keep.
fn leave_read_parts(upgraded: &mut Value) {
    let mut leave = |section: &str, field: &str, read: fn(&Value) -> bool| {
        for record in upgraded.get_mut(section).and_then(Value::as_array_mut).into_iter().flatten().filter(|record| read(record)) {
            if let Some(record) = record.as_object_mut() {
                record.remove(field);
            }
        }
    };
    leave("features", "records_blob", |feature| feature.get("type").and_then(Value::as_str) == Some("import"));
    leave("point_clouds", "complex_blob", |_| true);
}

/// Make each point cloud's `complex` in `design`, a design's JSON, one that fields can be kept in and
/// put back into one by one; [`close_complexes`] undoes it. Returns how many clouds there are.
/// - It is there even when empty, which a writer leaves out: a container's reader fills in the
///   segments and triangles only after the comparison, and an edit can empty it.
/// - Its columns are told apart by name, and a name may be on the points, the segments and the
///   triangles at once, so each is named with what it is on (`quality (triangle)`), and by its
///   number too when even that repeats.
fn open_complexes(design: &mut Value) -> usize {
    let mut count = 0;
    for cloud in design.get_mut("point_clouds").and_then(Value::as_array_mut).into_iter().flatten() {
        count += 1;
        let Some(cloud) = cloud.as_object_mut() else { continue };
        let complex = cloud.entry("complex").or_insert_with(|| json!({}));
        let mut repeats: BTreeMap<String, usize> = BTreeMap::new();
        for column in complex.get_mut("columns").and_then(Value::as_array_mut).into_iter().flatten() {
            let Some(name) = column.get("name").and_then(Value::as_str) else { continue };
            let on = column.get("on").and_then(Value::as_str).unwrap_or("point");
            let first = format!("{name} ({on})");
            let repeat = repeats.entry(first.clone()).or_insert(0);
            *repeat += 1;
            let told_apart = if *repeat == 1 { first } else { format!("{name} ({on}, {repeat})") };
            column["name"] = told_apart.into();
        }
    }
    count
}

/// Undo [`open_complexes`] on the first `count` point clouds of `design`: those after them were put
/// back as the file has them.
fn close_complexes(design: &mut Value, count: usize) {
    for cloud in design.get_mut("point_clouds").and_then(Value::as_array_mut).into_iter().flatten().take(count) {
        let Some(cloud) = cloud.as_object_mut() else { continue };
        let columns = cloud.get_mut("complex").and_then(|complex| complex.get_mut("columns")).and_then(Value::as_array_mut);
        for column in columns.into_iter().flatten() {
            let name = column.get("name").and_then(Value::as_str).and_then(|name| name.rsplit_once(" (")).map(|(name, _)| name.to_owned());
            if let Some(name) = name {
                column["name"] = name.into();
            }
        }
        if cloud.get("complex").and_then(Value::as_object).is_some_and(Map::is_empty) {
            cloud.remove("complex");
        }
    }
}

/// Why a design a newer build saved can't be read at all, with the hint to update.
pub(crate) fn unreadable(newer: &Newer, why: &str) -> DocError {
    DocError::Invalid(format!(
        "this design was saved by a newer SolidCraft (format {}, this version reads up to {}) and this version can't read it: {why}. Update SolidCraft to open it",
        newer.format, newer.reads_up_to
    ))
}

/// The most settings of one weld set aside.
const MAX_WELD_SETTINGS_ASIDE: usize = 16;

/// `raw` without the settings this build doesn't know of the welds whose symbol standard it doesn't know: a newer
/// standard may ask some of its own (a joint standard's number), and one of them would leave out every weld of
/// the design. A weld in a standard we have keeps them, and isn't read: they may change its bead. None where
/// nothing was taken.
fn without_newer_weld_settings(raw: &Value) -> Option<Value> {
    if !raw.get("welds")?.as_array()?.iter().any(in_newer_standard) {
        return None;
    }
    let mut most = raw.clone();
    let mut taken = false;
    for weld in most.get_mut("welds")?.as_array_mut()?.iter_mut().filter(|weld| in_newer_standard(weld)) {
        taken |= !take_unknown_settings(weld).is_empty();
    }
    taken.then_some(most)
}

/// Whether `weld`, a saved one, names a symbol standard this build doesn't know.
fn in_newer_standard(weld: &Value) -> bool {
    let name = weld.get("settings").and_then(|settings| settings.get("symbol_standard")).and_then(Value::as_str);
    name.is_some_and(|name| crate::weld_standard_unknown::shown(name).is_some())
}

/// Take the settings this build doesn't know off `weld`, a saved one, [`MAX_WELD_SETTINGS_ASIDE`] at most: their names.
fn take_unknown_settings(weld: &mut Value) -> Vec<String> {
    let mut taken = Vec::new();
    let Some(settings) = weld.get_mut("settings") else { return taken };
    for _ in 0..MAX_WELD_SETTINGS_ASIDE {
        let Err(why) = crate::weld::WeldSettings::deserialize(&*settings) else { break };
        let why = why.to_string();
        let key = why.strip_prefix("unknown field `").and_then(|rest| rest.split_once("`, expected")).map(|(key, _)| key);
        // (a field inside one of its settings is not one of them)
        let gone = key.zip(settings.as_object_mut()).and_then(|(key, settings)| settings.remove_entry(key));
        let Some((key, _)) = gone else { break };
        taken.push(key);
    }
    taken
}

/// Read the design around what can't be read, which moves to `file`. `raw` ends as what was read.
fn salvage(
    raw: &mut Value,
    version: u32,
    applied: Option<&[String]>,
    file: &mut NewerFile,
    foreign: &mut BTreeMap<u64, Value>,
    drawing_text: Option<&[&serde_json::value::RawValue]>,
) -> std::result::Result<Document, String> {
    let piece = |key: &str, value: &Value| {
        let mut stub = json!({"name": "", "params": [], "features": []});
        stub[key] = value.clone();
        format::check_piece(stub, version, applied)
    };
    let Some(top) = raw.as_object_mut() else { return Err("expected a JSON object".into()) };
    // A feature it can't read keeps its place; a parameter it can't read stays out.
    if let Some(Value::Array(features)) = top.get_mut("features") {
        let mut free = features.iter().filter_map(|f| f.get("id").and_then(Value::as_u64)).max().unwrap_or(0).saturating_add(1);
        for feature in features.iter_mut() {
            if let Err(why) = piece("features", &json!([feature])) {
                file.not_understood.push(feature_note(feature, &why.to_string()));
                *feature = wrapped(std::mem::take(feature), &mut free, foreign);
            }
        }
    }
    if let Some(Value::Array(params)) = top.get_mut("params") {
        params.retain(|param| match piece("params", &json!([param])) {
            Ok(()) => true,
            Err(why) => {
                let name = param.get("name").and_then(Value::as_str).unwrap_or("unnamed");
                let note = format!("parameter `{name}` ({})", short(&why.to_string(), "design"));
                file.keep_element("params", param.clone(), note);
                false
            }
        });
    }
    // So does a point cloud it can't read, when that is what the section doesn't read for.
    if let Some(Value::Array(clouds)) = top.get_mut("point_clouds")
        && clouds.len() <= MAX_CLOUD_TRIES
        && piece("point_clouds", &json!(clouds)).is_err()
    {
        let mut at = 0;
        clouds.retain(|cloud| {
            let read = piece("point_clouds", &json!([cloud]));
            if let Err(why) = &read {
                file.keep_record("point_clouds", at, cloud.clone(), cloud_note(cloud, &why.to_string()));
            }
            at += 1;
            read.is_ok()
        });
    }
    read_assembly_around(top, file, piece);
    // Any other section, by itself.
    leave_out_unreadable(top, file, "design", piece);
    if !top.get("name").is_some_and(Value::is_string) {
        top.insert("name".into(), json!("Untitled"));
    }
    for key in ["params", "features"] {
        top.entry(key).or_insert_with(|| json!([]));
    }
    read_around(top, file, &CORE, "design", |top: &Map<String, Value>| format::decode(Value::Object(top.clone()), version, applied, drawing_text))
}

/// Leave the records of the assembly this build can't read out of it, and with them the motion links,
/// studies and traces that name a joint left out. Does nothing to an assembly that doesn't read
/// without them either: that one is left out whole.
fn read_assembly_around(top: &mut Map<String, Value>, file: &mut NewerFile, piece: impl Fn(&str, &Value) -> Result<()>) {
    let Some(assembly) = top.get("assembly") else { return };
    if piece("assembly", assembly).is_ok() {
        return;
    }
    let Some(mut rest) = assembly.as_object().cloned() else { return };
    let mut out: Vec<(&str, Value, String)> = Vec::new();
    let mut tries = MAX_ASSEMBLY_TRIES;
    for (list, noun) in ASSEMBLY_LISTS {
        let Some(Value::Array(records)) = rest.get_mut(list) else { continue };
        if piece("assembly", &json!({ list: &*records })).is_ok() {
            continue;
        }
        let Some(left) = tries.checked_sub(records.len()) else { return };
        tries = left;
        records.retain(|record| {
            let Err(why) = piece("assembly", &json!({ list: [record] })) else { return true };
            out.push((list, record.clone(), format!("{} ({})", named(noun, record), short(&why.to_string(), "design"))));
            false
        });
    }
    // What names a record left out goes with it: links and studies name joints, and a trace a joint or a study.
    let gone = |out: &[(&str, Value, String)], of: &str| -> BTreeMap<u64, String> {
        out.iter().filter(|(list, ..)| *list == of).filter_map(|(_, record, _)| Some((id_of(record)?, name_of(record)))).collect()
    };
    let joints = gone(&out, "joints");
    for (list, noun) in ASSEMBLY_LISTS {
        let studies = gone(&out, "studies");
        let Some(Value::Array(records)) = rest.get_mut(list) else { continue };
        records.retain(|record| {
            let joint = joints_named(list, record).into_iter().find_map(|id| Some(("joint", joints.get(&id)?)));
            let Some((kind, name)) = joint.or_else(|| Some(("motion study", studies.get(&study_named(list, record)?)?))) else { return true };
            out.push((list, record.clone(), format!("{} (it uses {kind} `{name}`)", named(noun, record))));
            false
        });
    }
    let rest = Value::Object(rest);
    if out.is_empty() || piece("assembly", &rest).is_err() {
        return;
    }
    top.insert("assembly".into(), rest);
    // An id of a record left out is taken: it goes back when the design is saved. Before the rest is
    // read, which already gives ids to what has none.
    if let Some(next) = out.iter().filter_map(|(_, record, _)| id_of(record)).max().and_then(|id| id.checked_add(1))
        && top.get("next_id").and_then(Value::as_u64).is_none_or(|counter| counter < next)
    {
        top.insert("next_id".into(), json!(next));
    }
    for (list, record, note) in out {
        file.keep_within("assembly", list, record, note);
    }
}

fn id_of(record: &Value) -> Option<u64> {
    record.get("id").and_then(Value::as_u64)
}

/// A record's name as the notice says it, a long one cut: it is said again for each link, study and
/// trace that uses the record.
fn name_of(record: &Value) -> String {
    let name = record.get("name").and_then(Value::as_str).unwrap_or("unnamed");
    match name.char_indices().nth(MAX_NAME_CHARS) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.to_owned(),
    }
}

/// A record of the assembly as the notice names it: some kinds have no name.
fn named(noun: &str, record: &Value) -> String {
    match record.get("name").and_then(Value::as_str) {
        Some(_) => format!("{noun} `{}`", name_of(record)),
        None => format!("a {noun}"),
    }
}

/// The joints a saved record of the assembly's `list` names.
fn joints_named(list: &str, record: &Value) -> Vec<u64> {
    let all = |key: &str| record.get(key).and_then(Value::as_array).into_iter().flatten();
    match list {
        "links" => ["a", "b"].iter().filter_map(|side| record.get(side)?.as_u64()).collect(),
        "studies" => all("keys").filter_map(|key| key.get("joint")?.as_u64()).collect(),
        "traces" => {
            let driven = record.get("motion").and_then(|motion| motion.get("joint")?.as_u64());
            all("seeds").filter_map(|seed| seed.get(0)?.as_u64()).chain(driven).collect()
        }
        _ => Vec::new(),
    }
}

/// The motion study a saved record of the assembly's `list` names.
fn study_named(list: &str, record: &Value) -> Option<u64> {
    (list == "traces").then(|| record.get("motion")?.get("study")?.as_u64()).flatten()
}

/// The occurrences a saved record of the assembly's `list` names. For an origin, those inside its
/// occurrence down to the part too ([`crate::joints::JointOrigin::occurrences`]).
fn occurrences_named(list: &str, record: &Value) -> Vec<u64> {
    let ids = |v: Option<&Value>| v.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect::<Vec<u64>>();
    let of = |v: Option<&Value>| {
        let mut named = ids(v.and_then(|v| v.get("inside")));
        named.extend(v.and_then(|v| v.get("occurrence")?.as_u64()));
        named
    };
    match list {
        "joints" | "intended_contacts" => [of(record.get("a")), of(record.get("b"))].concat(),
        "origins" => of(record.get("origin")),
        "traces" => [ids(record.get("occurrence")), of(record.get("point"))].concat(),
        "contact_sets" => ids(record.get("occurrences")),
        "exploded" => record.get("moves").and_then(Value::as_array).into_iter().flatten().filter_map(|m| m.get(0)?.as_u64()).collect(),
        "mirrors" => ["occurrence", "source"].iter().filter_map(|key| record.get(key)?.as_u64()).collect(),
        "rigid_groups" => record.get("members").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_u64).collect(),
        _ => Vec::new(),
    }
}

/// Put back what was left out of the file, `value` being the design's JSON. Of the assembly, only what
/// still has the parts, joints and studies it names: an edit here may have deleted them.
fn restore_left_out(file: &NewerFile, value: &mut Value) -> Vec<String> {
    let ids = |list: Option<&Value>| -> BTreeSet<u64> { list.and_then(Value::as_array).into_iter().flatten().filter_map(id_of).collect() };
    let assembly = value.get("assembly");
    let list = |key: &str| assembly.and_then(|assembly| assembly.get(key));
    // (0 is the design itself)
    let mut occurrences = ids(value.get("occurrences"));
    occurrences.insert(0);
    let mirrored: BTreeSet<u64> =
        list("mirrors").and_then(Value::as_array).into_iter().flatten().filter_map(|m| m.get("occurrence")?.as_u64()).collect();
    let placed = |key: &str, record: &Value| occurrences_named(key, record).iter().all(|o| occurrences.contains(o));
    let mut joints = ids(list("joints"));
    joints.extend(file.left_out_within("assembly", "joints").filter(|joint| placed("joints", joint)).filter_map(id_of));
    let jointed = |key: &str, record: &Value| joints_named(key, record).iter().all(|joint| joints.contains(joint));
    let mut studies = ids(list("studies"));
    studies.extend(file.left_out_within("assembly", "studies").filter(|study| jointed("studies", study)).filter_map(id_of));
    file.restore_into_where(value, |_, key, record| {
        placed(key, record)
            && jointed(key, record)
            && study_named(key, record).is_none_or(|study| studies.contains(&study))
            // (an occurrence mirrored again here keeps that mirror)
            && !(key == "mirrors" && occurrences_named(key, record).first().is_some_and(|o| mirrored.contains(o)))
    })
}

impl Document {
    /// The name of every joint, with those of a newer file this build left out: they go back when the
    /// design is saved, so a new joint's automatic name leaves theirs alone.
    pub fn joint_names(&self) -> BTreeSet<&str> {
        let left_out = self.newer_file.iter().flat_map(|file| file.left_out_within("assembly", "joints"));
        self.assembly.joints.iter().map(|joint| joint.name.as_str()).chain(left_out.filter_map(|joint| joint.get("name")?.as_str())).collect()
    }
}

/// How the notice names a point cloud, as the file has it, that this build can't read.
pub fn cloud_note(cloud: &Value, why: &str) -> String {
    let name = cloud.get("name").and_then(Value::as_str).unwrap_or("unnamed");
    format!("point cloud `{name}` ({})", short(why, "design"))
}

fn feature_note(feature: &Value, why: &str) -> String {
    let name = feature.get("name").and_then(Value::as_str).unwrap_or("unnamed");
    let kind = feature.get("type").and_then(Value::as_str).unwrap_or("unnamed");
    let why = short(why, "design");
    if why.starts_with("unknown variant") {
        format!("feature `{name}`, a `{kind}` feature this version doesn't know")
    } else {
        format!("feature `{name}`, a `{kind}` feature ({why})")
    }
}

/// A feature this build can't read as this build reads it: the fields every feature has, which stay
/// editable. Its `raw` is filled in after reading ([`fill_foreign`]), so nothing in a feature this
/// build can't read is judged by this build's rules. `free` gives an id to one the file left
/// without.
fn wrapped(raw: Value, free: &mut u64, foreign: &mut BTreeMap<u64, Value>) -> Value {
    let id = raw.get("id").and_then(Value::as_u64).unwrap_or_else(|| {
        let id = *free;
        *free = free.saturating_add(1);
        id
    });
    let name = raw.get("name").and_then(Value::as_str).unwrap_or("Unknown feature").to_string();
    let suppressed = raw.get("suppressed").and_then(Value::as_bool).unwrap_or(false);
    let component = raw.get("component").and_then(Value::as_u64).unwrap_or(0);
    foreign.insert(id, raw);
    json!({"id": id, "name": name, "suppressed": suppressed, "component": component, "type": FOREIGN_TAG, "raw": null})
}

/// Give the features [`wrapped`] left without one what the file said.
fn fill_foreign(doc: &mut Document, mut foreign: BTreeMap<u64, Value>) {
    for feature in &mut doc.features {
        if let crate::FeatureKind::NewerFileFeature { raw } = &mut feature.kind
            && let Some(value) = foreign.remove(&feature.id)
        {
            *raw.0 = value;
        }
    }
}

/// A feature back as the file had it, with the changes this build can make to any feature.
fn unwrapped(feature: &mut Value) {
    let Some(wrapper) = feature.as_object_mut() else { return };
    let Some(Value::Object(mut raw)) = wrapper.remove("raw") else { return };
    for key in ["id", "name", "suppressed", "component"] {
        match wrapper.get(key) {
            // Left out as a writer leaves it out, unless the file said it.
            Some(v) if key != "id" && !raw.contains_key(key) && looks_default(v) => {}
            Some(v) => {
                raw.insert(key.into(), v.clone());
            }
            None => {
                raw.remove(key);
            }
        }
    }
    *feature = Value::Object(raw);
}

/// Write back what the design holds of the file a newer build saved, into `value`, the design's
/// JSON. Returns what couldn't go back ([`not_kept`]).
pub fn restore(doc: &Document, value: &mut Value) -> Vec<String> {
    let Some(file) = &doc.newer_file else { return Vec::new() };
    if let Some(Value::Array(features)) = value.get_mut("features") {
        for feature in features.iter_mut().filter(|f| f.get("type").and_then(Value::as_str) == Some(FOREIGN_TAG)) {
            unwrapped(feature);
        }
    }
    let clouds = open_complexes(value);
    // A weld put in a symbol standard this build knows has no use for what its old one asked, and that setting would
    // keep every weld out at the next opening. Asked before anything goes back: welds left out whole go back whole.
    let known = |weld: &&Value| !in_newer_standard(weld);
    let id = |weld: &Value| weld.get("id").and_then(Value::as_u64);
    let ours: BTreeSet<u64> = value.get("welds").and_then(Value::as_array).into_iter().flatten().filter(known).filter_map(id).collect();
    let mut lost = restore_left_out(file, value);
    close_complexes(value, clouds);
    for weld in value.get_mut("welds").and_then(Value::as_array_mut).into_iter().flatten() {
        if id(weld).is_none_or(|id| !ours.contains(&id)) {
            continue;
        }
        let number = weld.get("number").and_then(Value::as_u64).unwrap_or_default();
        let named = |key: String| {
            format!("setting `{}` of weld W{number}, which the symbol standard it had asked for", key.chars().take(60).collect::<String>())
        };
        lost.extend(take_unknown_settings(weld).into_iter().map(named));
    }
    lost
}

/// What of the file a newer build saved the next save can't keep, because the design was changed
/// around it. Empty almost always.
pub fn not_kept(doc: &Document) -> Vec<String> {
    let Ok(mut value) = serde_json::to_value(doc) else { return Vec::new() };
    restore(doc, &mut value)
}

#[cfg(test)]
#[path = "newer_file_tests.rs"]
mod tests;

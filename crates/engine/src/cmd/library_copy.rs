//! A design's copies of library entries (#12982), in one place: copying an entry into the design
//! (`material.assign` and `appearance.assign` with `entry`, `frame.member` with `library`, with a receipt; `library.apply` from a
//! file, without one), saying whether each copy is up to date (`library.entry.status`) and bringing
//! copies up to date (`library.entry.update`). The receipt is doc's `LibraryOrigin`; the values it
//! keeps are hashed by io's one rule, `Definition::values_hash`, on both sides of a comparison.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::UserMaterial;
use solidcraft_doc::appearance::{Appearances, Look};
use solidcraft_doc::frame_library::{self, LibraryProfile};
use solidcraft_doc::library_origin::{LibraryOrigin, entry_parts};
use solidcraft_io::catalog::{Definition, Entry, LibraryMaterial};
use solidcraft_io::library::{self, Kind, Located};

use super::libraries::{parse, reply};
use crate::params::bad;
use crate::schema::libraries::{
    LibraryCopiesStatus, LibraryCopiesUpdated, LibraryCopy, LibraryEntryStatusParams, LibraryEntryUpdateParams, UpdatedCopy,
};
use crate::{Result, Session};

/// The longest qualified entry id: a library id, `/`, an entry id, each at most 64 bytes.
const MAX_ENTRY_ID: usize = 129;
/// The most names or entries one call takes, as a design holds at most 1000 materials.
const MAX_NAMED: usize = 1000;

/// What [`Located`] says, as `library.entry.status` and `library.entry.picks` word it: the state, and why
/// when the entry can't be used.
pub(super) fn located(found: &Located) -> (&'static str, Option<String>) {
    match found {
        Located::Usable(_) => ("usable", None),
        Located::EntryMissing(why) => ("entry_missing", Some(why.clone().unwrap_or_else(|| "its library no longer has it".into()))),
        Located::LibraryUnavailable(why) => ("library_unavailable", Some(why.clone())),
        Located::LibraryNotListed => ("library_not_listed", Some("no listed place holds its library (library.places.list)".into())),
    }
}

/// An entry id's shape: `<library id>/<entry id>`, as `library.entry.list` gives it.
pub(super) fn entry_id(cmd: &str, id: &str) -> Result<()> {
    if id.len() > MAX_ENTRY_ID || entry_parts(id).is_none() {
        return Err(bad(cmd, "`entry` is a library entry's id, <library id>/<entry id>, as library.entry.list gives it"));
    }
    Ok(())
}

/// A command's `entry` parameter: absent (or null), or a string. Any other value is refused, so a
/// wrong type is never read as "no entry" (for `appearance.assign` that would clear the look).
pub(super) fn entry_param<'a>(cmd: &str, p: &'a Value) -> Result<Option<&'a str>> {
    match p.get("entry") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) => Ok(Some(id)),
        Some(_) => Err(bad(cmd, "`entry` is a library entry's id, <library id>/<entry id>, as library.entry.list gives it")),
    }
}

/// The usable entry `id` of the session's libraries, or why it can't be used.
pub(super) fn usable(s: &Session, cmd: &str, id: &str) -> Result<Entry> {
    entry_id(cmd, id)?;
    match s.libraries.locate(id) {
        Located::Usable(entry) => Ok(entry.clone()),
        other => Err(bad(cmd, format!("library entry {id} can't be used: {}", located(&other).1.unwrap_or_default()))),
    }
}

/// The receipt of a copy of `entry` as it is now.
pub(super) fn receipt(cmd: &str, entry: &Entry) -> Result<LibraryOrigin> {
    let values = entry.definition.values_hash().map_err(|e| bad(cmd, e.to_string()))?;
    LibraryOrigin::new(&entry.id, &entry.revision, &values).ok_or_else(|| bad(cmd, format!("library entry {} has no receipt's shape", entry.id)))
}

/// The refusal of an entry of a kind `cmd` doesn't take: what it is and the command that takes it.
pub(super) fn wrong_kind(cmd: &str, entry: &Entry) -> crate::EngineError {
    let what = match Kind::of(&entry.definition) {
        Kind::Material => "a material: material.assign takes it",
        Kind::Appearance => "an appearance: appearance.assign takes it",
        Kind::Profile => "a frame profile: frame.member takes it (`library`)",
    };
    bad(cmd, format!("library entry {} is {what}", entry.id))
}

/// Copies `material` into the design as `name` (default: its own name), with `origin` (none for a
/// copy from a file). A design material of that name with the same values and receipt is reused;
/// one with others is refused. Returns the material's name in the design and whether it was reused.
pub(super) fn copy_material(
    s: &mut Session,
    cmd: &str,
    material: &LibraryMaterial,
    name: Option<&str>,
    origin: Option<LibraryOrigin>,
) -> Result<(String, bool)> {
    let wanted = name.unwrap_or(&material.name).trim();
    if wanted.is_empty() || wanted.len() > 128 || wanted.chars().any(char::is_control) {
        return Err(bad(cmd, "invalid physical material name"));
    }
    let mut copy = material.to_material(wanted.to_string());
    copy.origin = origin;
    if let Some(existing) = s.doc.user_materials.iter().find(|m| m.name.eq_ignore_ascii_case(wanted)) {
        copy.name = existing.name.clone();
        if *existing != copy {
            return Err(bad(cmd, "physical material name conflicts; choose a new name explicitly"));
        }
        return Ok((copy.name, true));
    }
    copy.name = super::materials::new_name(s, cmd, wanted, None)?;
    super::materials::room(s, cmd)?;
    let name = copy.name.clone();
    s.doc_mut().user_materials.push(copy);
    Ok((name, false))
}

/// `material.assign`'s `entry`: the design material it names or is copied to, and whether an earlier
/// copy was reused. One of SolidCraft's 14 old built-in materials is named, never copied (`None`).
pub(super) fn material(s: &mut Session, cmd: &str, id: &str) -> Result<(String, Option<bool>)> {
    let entry = usable(s, cmd, id)?;
    if let Some(name) = library::built_in_material(&entry) {
        let name = s.doc.material_name(name).ok_or_else(|| bad(cmd, format!("unknown material `{name}` (see material.list)")))?;
        return Ok((name, None));
    }
    let Definition::Material(material) = &entry.definition else {
        return Err(wrong_kind(cmd, &entry));
    };
    let origin = receipt(cmd, &entry)?;
    // An unchanged copy of this entry is reused whatever it has been renamed to: the receipt and
    // the values say it is the same, and the name is not part of either.
    let unchanged = |m: &UserMaterial| {
        m.origin.as_ref() == Some(&origin) && *m == UserMaterial { origin: Some(origin.clone()), ..material.to_material(m.name.clone()) }
    };
    if let Some(kept) = s.doc.user_materials.iter().find(|m| unchanged(m)) {
        return Ok((kept.name.clone(), Some(true)));
    }
    let (name, reused) = copy_material(s, cmd, material, None, Some(origin))?;
    Ok((name, Some(reused)))
}

/// The look keys of `appearance.assign`; `entry` gives the look in their place.
const LOOK_KEYS: [&str; 6] = ["appearance", "color", "emissive", "name", "opacity", "pbr"];

/// `appearance.assign`'s `entry`: the entry's look, with its receipt.
pub(super) fn look(s: &Session, cmd: &str, id: &str, p: &Value) -> Result<Look> {
    if LOOK_KEYS.iter().any(|key| p.get(*key).is_some()) {
        return Err(bad(cmd, "give `entry` or the look keys (appearance, color, emissive, name, opacity, pbr), not both"));
    }
    let entry = usable(s, cmd, id)?;
    let Definition::Appearance(look) = &entry.definition else {
        return Err(wrong_kind(cmd, &entry));
    };
    Ok(Look { origin: Some(receipt(cmd, &entry)?), ..look.to_look() })
}

/// A copy compared with its entry as the session's libraries hold it now.
struct Compared {
    state: &'static str,
    changed_here_too: Option<bool>,
    why: Option<String>,
    /// The entry, when its library has it.
    entry: Option<Entry>,
}

/// Compares a copy whose values hash to `now` with its entry, which must be of the copy's own `kind`. A copy whose values can't be hashed counts as changed here.
fn compare(s: &Session, origin: &LibraryOrigin, now: std::result::Result<String, String>, kind: Kind) -> Compared {
    let refused = |state, why: String| Compared { state, changed_here_too: None, why: Some(why), entry: None };
    if origin.is_damaged() {
        return refused(
            "receipt_damaged",
            "the file held its library receipt in a shape no receipt has, so it isn't trusted; saving leaves it out".into(),
        );
    }
    let entry = match s.libraries.locate(origin.entry()) {
        Located::Usable(entry) => entry.clone(),
        other => {
            let (state, why) = located(&other);
            return refused(state, why.unwrap_or_default());
        }
    };
    let kind_now = Kind::of(&entry.definition);
    if kind_now != kind {
        return refused("entry_missing", format!("{} is now a {} entry", entry.id, kind_now.name()));
    }
    let changed_here = now.as_deref() != Ok(origin.values());
    let why = now.err();
    let (state, changed_here_too) = match (entry.revision == origin.revision(), changed_here) {
        (false, _) => ("out_of_date", Some(changed_here)),
        (true, true) => ("changed_here", None),
        (true, false) => ("up_to_date", None),
    };
    Compared { state, changed_here_too, why, entry: Some(entry) }
}

fn material_now(material: &UserMaterial) -> std::result::Result<String, String> {
    Definition::material_values_hash(material).map_err(|e| e.to_string())
}

fn look_now(look: &Look) -> std::result::Result<String, String> {
    Definition::look_values_hash(look).map_err(|e| e.to_string())
}

fn profile_now(profile: &LibraryProfile) -> std::result::Result<String, String> {
    Definition::profile_values_hash(profile).map_err(|e| e.to_string())
}

fn listed(kind: &str, name: &str, targets: Option<usize>, origin: &LibraryOrigin, compared: Compared) -> LibraryCopy {
    let receipt = |text: &str| (!origin.is_damaged()).then(|| text.to_string());
    LibraryCopy {
        kind: kind.into(),
        name: name.into(),
        targets,
        entry: receipt(origin.entry()),
        revision: receipt(origin.revision()),
        state: compared.state.into(),
        changed_here_too: compared.changed_here_too,
        current_revision: compared.entry.map(|e| e.revision),
        why: compared.why,
    }
}

/// Every look in `appearances` copied from a library, once each, with how many bodies, faces and
/// components show it. Grouped by the look's saved form, so a hostile design's many overrides cost
/// a sort, not a comparison of every pair.
fn copied_looks(appearances: &Appearances) -> Vec<(Look, usize)> {
    let looks = appearances.bodies.values().chain(appearances.faces.iter().map(|f| &f.look)).chain(appearances.components.values());
    let mut groups: BTreeMap<String, (Look, usize)> = BTreeMap::new();
    for look in looks.filter(|l| l.origin.is_some()) {
        let key = serde_json::to_string(look).unwrap_or_default();
        groups.entry(key).or_insert_with(|| (look.clone(), 0)).1 += 1;
    }
    groups.into_values().collect()
}

/// The design materials `names` gives, each copied from a library; every one when `names` is `None`.
fn copied_materials<'a>(s: &'a Session, cmd: &str, names: Option<&[String]>) -> Result<Vec<&'a UserMaterial>> {
    let Some(names) = names else { return Ok(s.doc.user_materials.iter().filter(|m| m.origin.is_some()).collect()) };
    if names.len() > MAX_NAMED {
        return Err(bad(cmd, format!("at most {MAX_NAMED} materials")));
    }
    names
        .iter()
        .map(|name| {
            let material = s
                .doc
                .user_materials
                .iter()
                .find(|m| m.name.eq_ignore_ascii_case(name.trim()))
                .ok_or_else(|| bad(cmd, format!("the design defines no material `{name}`")))?;
            if material.origin.is_none() {
                return Err(bad(cmd, format!("`{}` was not copied from a library", material.name)));
            }
            Ok(material)
        })
        .collect()
}

/// The design's frame profiles `names` gives (by id or name), each copied from a library; every one
/// when `names` is `None`.
fn copied_profiles<'a>(s: &'a Session, cmd: &str, names: Option<&[String]>) -> Result<Vec<&'a LibraryProfile>> {
    let Some(names) = names else { return Ok(s.doc.frame_profiles.iter().filter(|p| p.origin.is_some()).collect()) };
    if names.len() > MAX_NAMED {
        return Err(bad(cmd, format!("at most {MAX_NAMED} profiles")));
    }
    names
        .iter()
        .map(|name| {
            let profile =
                frame_library::find(&s.doc.frame_profiles, name).ok_or_else(|| bad(cmd, format!("the design has no frame profile `{name}`")))?;
            if profile.origin.is_none() {
                return Err(bad(cmd, format!("`{}` was not copied from a library", profile.name)));
            }
            Ok(profile)
        })
        .collect()
}

pub(super) fn status(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.entry.status";
    let request: LibraryEntryStatusParams = parse(cmd, p)?;
    let mut copies = Vec::new();
    let materials = if request.materials.is_none() && request.profiles.is_some() { Some(&[][..]) } else { request.materials.as_deref() };
    for material in copied_materials(s, cmd, materials)? {
        if let Some(origin) = &material.origin {
            copies.push(listed("material", &material.name, None, origin, compare(s, origin, material_now(material), Kind::Material)));
        }
    }
    if request.materials.is_none() || request.profiles.is_some() {
        for profile in copied_profiles(s, cmd, request.profiles.as_deref())? {
            if let Some(origin) = &profile.origin {
                copies.push(listed("profile", &profile.name, None, origin, compare(s, origin, profile_now(profile), Kind::Profile)));
            }
        }
    }
    if request.looks.unwrap_or(request.materials.is_none() && request.profiles.is_none()) {
        s.doc.appearances.check_budget().map_err(|e| bad(cmd, e.to_string()))?;
        for (look, targets) in copied_looks(&s.doc.appearances) {
            if let Some(origin) = &look.origin {
                copies.push(listed("appearance", &look.name, Some(targets), origin, compare(s, origin, look_now(&look), Kind::Appearance)));
            }
        }
    }
    reply(cmd, LibraryCopiesStatus { copies, param_warnings: Vec::new() })
}

/// The entry a copy is updated to: `None` when it is up to date already. A copy changed in this
/// design needs `discard`; one that can't be compared is refused with the reason.
fn update_to(cmd: &str, name: &str, compared: Compared, discard: bool) -> Result<Option<Entry>> {
    let changed_here = compared.state == "changed_here" || compared.changed_here_too == Some(true);
    match compared.state {
        "up_to_date" => Ok(None),
        "changed_here" | "out_of_date" if changed_here && !discard => Err(bad(
            cmd,
            format!("`{name}` was changed in this design; give discard_changes: true to replace those changes with the library's values"),
        )),
        "changed_here" | "out_of_date" => Ok(compared.entry),
        _ => Err(bad(cmd, format!("`{name}` can't be updated: {}", compared.why.unwrap_or_default()))),
    }
}

pub(super) fn update(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "library.entry.update";
    let request: LibraryEntryUpdateParams = parse(cmd, p)?;
    if request.looks.len() > MAX_NAMED {
        return Err(bad(cmd, format!("at most {MAX_NAMED} looks")));
    }
    if !request.all && request.materials.is_empty() && request.looks.is_empty() && request.profiles.is_empty() {
        return Err(bad(cmd, "give `materials`, `looks`, `profiles` or `all: true`"));
    }
    s.doc.appearances.check_budget().map_err(|e| bad(cmd, e.to_string()))?;
    let names: Vec<String> =
        copied_materials(s, cmd, (!request.all).then_some(request.materials.as_slice()))?.into_iter().map(|m| m.name.clone()).collect();
    let looks = copied_looks(&s.doc.appearances);
    let entries: BTreeSet<&str> = if request.all {
        looks.iter().filter_map(|(look, _)| look.origin.as_ref()).map(LibraryOrigin::entry).collect()
    } else {
        for id in &request.looks {
            entry_id(cmd, id)?;
            if !looks.iter().any(|(look, _)| look.origin.as_ref().is_some_and(|o| o.entry() == id)) {
                return Err(bad(cmd, format!("no look in the design was copied from {id}")));
            }
        }
        request.looks.iter().map(String::as_str).collect()
    };
    let mut copies = Vec::new();
    let mut materials = s.doc.user_materials.clone();
    let mut changed = false;
    for name in &names {
        let Some(old) = materials.iter_mut().find(|m| m.name == *name) else { continue };
        let Some(origin) = old.origin.clone() else { continue };
        let entry = update_to(cmd, name, compare(s, &origin, material_now(old), Kind::Material), request.discard_changes)?;
        let (revision, updated) = match entry {
            Some(entry) => {
                let Definition::Material(values) = &entry.definition else { continue };
                let mut new = values.to_material(old.name.clone());
                new.origin = Some(receipt(cmd, &entry)?);
                *old = new;
                changed = true;
                (entry.revision, true)
            }
            None => (origin.revision().to_string(), false),
        };
        copies.push(UpdatedCopy { kind: "material".into(), name: name.clone(), targets: None, entry: origin.entry().into(), revision, updated });
    }
    let ids: Vec<String> =
        copied_profiles(s, cmd, (!request.all).then_some(request.profiles.as_slice()))?.into_iter().map(|p| p.id.clone()).collect();
    let mut profiles = s.doc.frame_profiles.clone();
    let mut rebuild = false;
    for id in &ids {
        let Some(old) = profiles.iter_mut().find(|p| p.id == *id) else { continue };
        let Some(origin) = old.origin.clone() else { continue };
        let entry = update_to(cmd, &old.name, compare(s, &origin, profile_now(old), Kind::Profile), request.discard_changes)?;
        let (revision, updated) = match entry {
            Some(entry) => {
                let Definition::Profile(values) = &entry.definition else { continue };
                // The design's own id and name stay, so its members and their names do too.
                *old = LibraryProfile { id: old.id.clone(), name: old.name.clone(), origin: Some(receipt(cmd, &entry)?), ..(**values).clone() };
                rebuild = true;
                (entry.revision, true)
            }
            None => (origin.revision().to_string(), false),
        };
        copies.push(UpdatedCopy { kind: "profile".into(), name: old.name.clone(), targets: None, entry: origin.entry().into(), revision, updated });
    }
    let mut appearances = s.doc.appearances.clone();
    for (look, targets) in looks.iter().filter(|(look, _)| look.origin.as_ref().is_some_and(|o| entries.contains(o.entry()))) {
        let Some(origin) = &look.origin else { continue };
        let entry = update_to(cmd, &look.name, compare(s, origin, look_now(look), Kind::Appearance), request.discard_changes)?;
        let (revision, updated) = match entry {
            Some(entry) => {
                let Definition::Appearance(values) = &entry.definition else { continue };
                let new = Look { origin: Some(receipt(cmd, &entry)?), ..values.to_look() };
                if let Some((next, _)) = appearances.replacing(look, &new, None).map_err(|e| bad(cmd, e.to_string()))? {
                    appearances = next;
                    changed = true;
                }
                (entry.revision, true)
            }
            None => (origin.revision().to_string(), false),
        };
        copies.push(UpdatedCopy {
            kind: "appearance".into(),
            name: look.name.clone(),
            targets: Some(*targets),
            entry: origin.entry().into(),
            revision,
            updated,
        });
    }
    // Nothing to change leaves the design, its history and its revision as they were.
    if changed || rebuild {
        let doc = s.doc_mut();
        doc.user_materials = materials;
        doc.appearances = appearances;
        doc.frame_profiles = profiles;
    }
    // Members follow the design's copy of their profile.
    if rebuild {
        s.refresh();
    }
    reply(cmd, LibraryCopiesUpdated { copies, param_warnings: Vec::new() })
}

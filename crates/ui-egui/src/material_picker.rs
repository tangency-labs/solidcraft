//! The Material row of Frame Member and Endplate Connector: the design's materials, those starred
//! or used lately, and the library's. The choice is only kept in the dialog: OK sends it, and the
//! preview leaves it out ([`strip`]), so looking through grades copies none into the design.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use solidcraft_engine::doc::physical_material::PropertyData;
use solidcraft_engine::doc::{BodyOrigin, DEFAULT_MATERIAL, Document, Feature, FeatureKind, FeatureMaterial, MaterialSource, UserMaterial};
use solidcraft_engine::io::catalog::{Definition, Entry};
use solidcraft_engine::io::library::built_in_material;
use solidcraft_engine::{Sel, Session};

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Accessory, Field, GroupedOption};

/// The key of Physical Material's row that takes the bodies' own material off.
pub(crate) const FOLLOW: &str = "follow";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Choice {
    #[default]
    NotSet,
    /// A connector's plates have their members' materials.
    Member,
    /// A material of the design, or one SolidCraft always has.
    Named(String),
    /// A library entry's id, copied into the design by OK.
    Entry(String),
}

impl Choice {
    pub(crate) fn of(f: &Feature) -> Choice {
        match &f.material {
            None => Choice::NotSet,
            Some(FeatureMaterial::Member) => Choice::Member,
            Some(FeatureMaterial::Named(name)) => Choice::Named(name.clone()),
        }
    }
    fn key(&self) -> String {
        match self {
            Choice::NotSet => "none".into(),
            Choice::Member => "member".into(),
            Choice::Named(name) => format!("name:{name}"),
            Choice::Entry(id) => format!("entry:{id}"),
        }
    }
    fn of_key(key: &str) -> Option<Choice> {
        match key {
            "none" => Some(Choice::NotSet),
            "member" => Some(Choice::Member),
            _ => (key.strip_prefix("name:").map(|n| Choice::Named(n.into()))).or_else(|| key.strip_prefix("entry:").map(|e| Choice::Entry(e.into()))),
        }
    }
}

/// A dialog's Material: what is chosen, and what the step has now (for a new one, what its command
/// gives it when nothing is sent).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Setting {
    pub choice: Choice,
    saved: Choice,
}

impl Setting {
    pub(crate) fn saved(choice: Choice) -> Setting {
        Setting { saved: choice.clone(), choice }
    }
    /// A new frame's: the material of the last frame, if it has one the design still has.
    pub(crate) fn new_frame(doc: &Document) -> Setting {
        let last = doc.features.iter().rev().find(|f| matches!(f.kind, FeatureKind::FrameMember { .. }));
        let gone = |choice: &Choice| matches!(choice, Choice::Named(name) if doc.material_name(name).is_none());
        Setting { choice: last.map(Choice::of).filter(|choice| !gone(choice)).unwrap_or_default(), saved: Choice::NotSet }
    }
    /// Adds the choice to the step's parameters, unless the step has it anyway: a saved material
    /// that is missing from the design never stands in the way of another edit.
    pub(crate) fn send(&self, params: &mut Value) {
        if self.choice == self.saved {
            return;
        }
        match &self.choice {
            Choice::NotSet => params["material"] = Value::Null,
            Choice::Member => params["material"] = json!("member"),
            // `member` alone is a connector's setting.
            Choice::Named(name) if name.eq_ignore_ascii_case("member") => params["material"] = json!({"named": name}),
            Choice::Named(name) => params["material"] = json!(name),
            Choice::Entry(id) => params["entry"] = json!(id),
        }
    }
}

/// Takes the material out of a preview's commands: the shape doesn't depend on it, and a library
/// material is only copied by OK.
pub(crate) fn strip(cmds: &mut Vec<(String, Value)>) {
    cmds.retain(|(id, _)| id != "material.assign");
    for (id, params) in cmds {
        let target = if id == "timeline.redefine" { params.get_mut("params") } else { Some(params) };
        if let Some(Value::Object(fields)) = target {
            fields.remove("material");
            fields.remove("entry");
        }
    }
}

/// `7.80 g/cm³` or, with a yield strength on its card, `7.80 g/cm³, yield 355 MPa`.
fn values(density: f64, card: Option<&UserMaterial>) -> String {
    let density = format!("{density:.2}");
    let pa = card.and_then(|m| m.physical_card.as_ref()).and_then(|card| {
        card.card().properties.iter().find_map(|p| match p.data {
            PropertyData::YieldStrength { pa } => Some(pa),
            _ => None,
        })
    });
    match pa {
        Some(pa) => tr!("ui.material.values_yield", density = &density, strength = &format!("{:.0}", pa / 1e6)).to_string(),
        None => tr!("ui.material.values", density = &density).to_string(),
    }
}

fn named_values(doc: &Document, name: &str) -> Option<String> {
    doc.material_density(name).map(|density| values(density, doc.user_material(name)))
}

fn entry_values(entry: &Entry) -> String {
    match &entry.definition {
        Definition::Material(m) => values(m.density_g_cm3, Some(&m.to_material(m.name.clone()))),
        Definition::Appearance(_) => String::new(),
    }
}

/// The list: the settings, this design's materials, the starred and recent entries, the library's.
/// An entry whose name the design already has is left out: its copy is under the design's.
pub(crate) fn options(s: &Session, member: bool) -> Vec<GroupedOption> {
    let row = |choice: Choice, label: &str, detail: String, heading: &str| GroupedOption {
        key: choice.key(),
        label: label.into(),
        detail,
        heading: heading.into(),
    };
    let mut out = Vec::new();
    if member {
        out.push(row(Choice::Member, tr!("ui.material.same_as_member"), String::new(), ""));
    }
    out.push(row(Choice::NotSet, tr!("ui.material.not_set"), named_values(&s.doc, DEFAULT_MATERIAL).unwrap_or_default(), ""));
    for m in &s.doc.user_materials {
        out.push(row(Choice::Named(m.name.clone()), &m.name, values(m.density, Some(m)), tr!("ui.material.in_design")));
    }
    let entries: Vec<(&Entry, &str, Choice)> = s
        .libraries
        .set()
        .entries()
        .filter_map(|(_, listed)| listed.entry().ok())
        .filter_map(|entry| {
            let Definition::Material(m) = &entry.definition else { return None };
            if let Some(name) = built_in_material(entry) {
                return (name != DEFAULT_MATERIAL).then(|| (entry, name, Choice::Named(name.into())));
            }
            s.doc.material_name(&m.name).is_none().then(|| (entry, m.name.as_str(), Choice::Entry(entry.id.clone())))
        })
        .collect();
    let picks = &s.library_picks;
    let picked = |id: &String| picks.favorites.contains(id) || picks.recent.contains(id);
    let starred = picks.favorites.iter().chain(picks.recent.iter().filter(|id| !picks.favorites.contains(*id)));
    let starred = starred.filter_map(|id| entries.iter().find(|(entry, ..)| entry.id == *id));
    out.extend(starred.map(|(entry, name, choice)| row(choice.clone(), name, entry_values(entry), tr!("ui.material.picked"))));
    let rest = entries.iter().filter(|(entry, ..)| !picked(&entry.id));
    out.extend(rest.map(|(entry, name, choice)| row(choice.clone(), name, entry_values(entry), tr!("ui.material.library"))));
    out
}

/// What is chosen, as the closed list shows it, and the line under it.
pub(crate) fn shown(s: &Session, choice: &Choice, members: &[String]) -> (String, String) {
    let default = || format!("{:.2}", s.doc.material_density(DEFAULT_MATERIAL).unwrap_or_default());
    match choice {
        Choice::NotSet => (tr!("ui.material.not_set").to_string(), tr!("ui.material.not_set_note", density = &default()).to_string()),
        Choice::Named(name) => {
            let note = named_values(&s.doc, name).unwrap_or_else(|| tr!("ui.material.missing", material = name, density = &default()).to_string());
            (name.clone(), note)
        }
        Choice::Entry(id) => match s.libraries.set().get(id) {
            Some(entry) => {
                let name = if let Definition::Material(m) = &entry.definition { m.name.clone() } else { id.clone() };
                (name, entry_values(entry))
            }
            None => (id.clone(), tr!("ui.material.missing", material = id, density = &default()).to_string()),
        },
        Choice::Member => {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for body in members {
                *counts.entry(s.doc.body_material(body)).or_default() += 1;
            }
            let note = match counts.iter().next() {
                None => String::new(),
                Some((one, _)) if counts.len() == 1 => {
                    let values = named_values(&s.doc, one).unwrap_or_default();
                    tr!("ui.material.with_values", material = one, values = &values).to_string()
                }
                Some(_) => {
                    let each = counts.iter().map(|(m, n)| tr!("ui.material.count", material = m, number = &n.to_string()).to_string());
                    each.collect::<Vec<_>>().join(", ")
                }
            };
            (tr!("ui.material.same_as_member").to_string(), note)
        }
    }
}

/// The Material row and the line under it. `members`: the bodies a connector's ends are on, one an
/// end; none for a frame.
pub(crate) fn row(s: &Session, host: &mut impl ToolBody, id: &str, setting: &mut Setting, members: Option<&[String]>) {
    let (current, note) = shown(s, &setting.choice, members.unwrap_or_default());
    let mut selected = None;
    let key = setting.choice.key();
    let options = || options(s, members.is_some());
    let list = Accessory::Grouped { label: "Material", current: &current, current_key: &key, options: &options, selected: &mut selected };
    host.show([Field::accessory(id, list)]);
    if !note.is_empty() {
        host.show([Field::hint(&format!("{id}_note"), &note)]);
    }
    if let Some(choice) = selected.as_deref().and_then(Choice::of_key) {
        setting.choice = choice;
    }
}

/// The bodies the faces `picks` are on, by the names the design keeps their materials under.
pub(crate) fn members(s: &Session, picks: &[Sel]) -> Vec<String> {
    let world = crate::open_meshing::session_world(s);
    let source = |body: &String| world.body(body).and_then(|placed| placed.source_name.clone()).unwrap_or_else(|| body.clone());
    picks.iter().filter_map(|pick| if let Sel::Face { body, .. } = pick { Some(source(body)) } else { None }).collect()
}

/// The bodies of step `id` with a material of their own.
pub(crate) fn own(doc: &Document, id: u64) -> Vec<String> {
    let of_step = |o: &BodyOrigin| o.step == id;
    let bodies = doc.body_origins.iter().filter(|(_, o)| of_step(o)).map(|(body, _)| body);
    bodies.filter(|body| doc.material_source(body) == Some(MaterialSource::Own)).cloned().collect()
}

#[derive(PartialEq, Eq)]
enum From {
    Frame,
    Connector,
    Original,
}

/// Physical Material's first row for `bodies`, which all have something to follow: *From the frame
/// (S355J2)*, and whether they follow it now. None when one has nothing to follow.
pub(crate) fn follow_row(doc: &Document, bodies: &[String]) -> Option<(String, bool)> {
    if bodies.is_empty() || !bodies.iter().all(|b| doc.follows_a_material(b)) {
        return None;
    }
    let followed = |b: &String| doc.followed_material(b);
    let from = |b: &String| match doc.body_origins.get(b).and_then(|o| doc.feature(o.step)).map(|f| &f.kind) {
        // A copy of a tube or plate that has its own.
        _ if matches!(followed(b), Some((MaterialSource::Copy(_), _))) => From::Original,
        Some(FeatureKind::FrameMember { .. }) => From::Frame,
        Some(FeatureKind::FrameEndPlate { .. }) => From::Connector,
        _ => From::Original,
    };
    let material = |b: &String| followed(b).map_or(DEFAULT_MATERIAL, |(_, m)| m).to_string();
    let first = bodies.first()?;
    let common = material(first);
    let name = if bodies.iter().skip(1).all(|b| material(b) == common) { common } else { tr!("material.selection.mixed").to_string() };
    let follows = bodies.iter().all(|b| doc.material_source(b) != Some(MaterialSource::Own));
    let label = match bodies.iter().all(|b| from(b) == from(first)).then(|| from(first)) {
        Some(From::Frame) => tr!("ui.material.from_frame", material = &name),
        Some(From::Connector) => tr!("ui.material.from_connector", material = &name),
        Some(From::Original) => tr!("ui.material.from_original", material = &name),
        None => tr!("ui.material.from_each", material = &name),
    };
    Some((label.to_string(), follows))
}

#[cfg(test)]
#[path = "material_picker_tests.rs"]
mod tests;

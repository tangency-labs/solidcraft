//! `component.links_check`, and what `component.update_links` does with `realign` (#24249).
//!
//! A linked component holds a copy of its design's bodies: their B-rep records, the names this
//! design gives them, the materials they take and what the link last took from each. The check
//! reads the design file again (as Update Links does, through the same readers and the same
//! folder rules) and says where the two differ, without changing anything. Whether the file is no
//! longer what the link read is `component.links`' own answer (its `changed`), not worked out again.
//!
//! Bodies are told apart by identity first: the same name, once on each side. The others by
//! geometry: the same volume and centre of mass in the design's own frame, within a tolerance,
//! each body with one other and refused where it fits several. Never by place in the list.
//!
//! `realign` runs inside Update Links: the update replaces the bodies as it always did, except
//! that, with `names`, a body that changed name in its design (or moved in its list) is found by
//! that identity or that geometry, else by its faces and place as every update tells it, and keeps
//! what this design says of it (joints, features, materials). A body that is gone leaves nothing
//! to a new one. Then the bodies take the names
//! the design gives them (through `body.rename`'s own rename), and with `materials` the materials,
//! importing the definitions this design lacks.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;
use solidcraft_doc::{DesignLink, Document, FeatureKind, LinkedBodyProperties};

use super::{
    ImportSource, LinkedRead, Opening, SourceProperties, component_key, feature_body_context, inherit_material, link_inherited_linked_copies,
    link_refused, linked_stem, material_fingerprint, old_source_body_names, read_link, reply, resolve, same_material_properties, source_bodies,
};
use crate::params::bad;
use crate::schema::component_link::{BodyDrift, LinkCheck, LinkCheckStatus, LinksCheckResult, MissingMaterial, RealignChange, RealignRefusal};
use crate::{Result, Session};

/// Volumes closer than this, relative to their size, are the same.
const VOLUME_TOLERANCE: f64 = 1e-5;
/// Centres of mass closer than this (mm) are the same.
const CENTER_TOLERANCE_MM: f64 = 1e-3;
/// The most bodies of the file an ambiguous body names among those it fits (`child`); how many it
/// fits is told whole.
const MAX_NAMED_CANDIDATES: usize = 8;

/// A body's volume (mm³), centre of mass (mm), area (mm²) and box (mm), in the frame of the design
/// file it comes from.
#[derive(Clone, Copy, Debug)]
struct Shape {
    volume: f64,
    center: [f64; 3],
    area: f64,
    bounds: [[f64; 3]; 2],
}

impl Shape {
    /// Whether `other` may be this solid: the same volume and centre of mass, within measuring
    /// noise. What pairs bodies; whether a pair's geometry changed is [`Shape::unchanged`].
    fn same(&self, other: &Shape) -> bool {
        (self.volume - other.volume).abs() <= VOLUME_TOLERANCE * (1.0 + self.volume.abs().max(other.volume.abs()))
            && self.center.iter().zip(&other.center).all(|(a, b)| (a - b).abs() <= CENTER_TOLERANCE_MM)
    }

    /// Whether `other` is this solid as the kernel measures it: [`Shape::same`], and the same area
    /// and box, so a solid whose dimensions changed but kept its volume and centre (a 10 mm cube
    /// made a 20 × 10 × 5 block about the same centre) is not taken as unchanged.
    fn unchanged(&self, other: &Shape) -> bool {
        self.same(other)
            && (self.area - other.area).abs() <= VOLUME_TOLERANCE * (1.0 + self.area.abs().max(other.area.abs()))
            && self.bounds.iter().flatten().zip(other.bounds.iter().flatten()).all(|(a, b)| (a - b).abs() <= CENTER_TOLERANCE_MM)
    }
}

/// A body of a design's payload: the name its source gives it, and its shape when it can be measured.
#[derive(Clone, Debug)]
struct Held {
    name: String,
    shape: Option<Shape>,
}

/// The shapes of the bodies a payload (STEP text or records) builds, in order.
fn payload_shapes(step: &str, records: Option<&solidcraft_kernel::ImportRecords>) -> Option<Vec<Option<Shape>>> {
    let import = match records {
        Some(records) => solidcraft_kernel::records_import_shared(records).ok()?,
        None if !step.is_empty() => solidcraft_kernel::step_import_shared(step).ok()?,
        None => return None,
    };
    Some(import_shapes(&import))
}

/// The shapes of the bodies of an import already read, in order.
fn import_shapes(import: &solidcraft_kernel::StepImport) -> Vec<Option<Shape>> {
    import
        .bodies
        .iter()
        .map(|b| {
            solidcraft_kernel::measure_mass(&b.body).ok().map(|m| Shape {
                volume: m.volume,
                center: [m.centroid.x, m.centroid.y, m.centroid.z],
                area: m.area,
                bounds: [[m.bbox.min.x, m.bbox.min.y, m.bbox.min.z], [m.bbox.max.x, m.bbox.max.y, m.bbox.max.z]],
            })
        })
        .collect()
}

/// `names` as bodies with these `shapes`; with no shapes where there are not as many.
fn with_shapes(names: Vec<String>, shapes: Option<Vec<Option<Shape>>>) -> Vec<Held> {
    match shapes.filter(|shapes| shapes.len() == names.len()) {
        Some(shapes) => names.into_iter().zip(shapes).map(|(name, shape)| Held { name, shape }).collect(),
        None => names.into_iter().map(|name| Held { name, shape: None }).collect(),
    }
}

/// The bodies of a payload, `names` giving each its name; with no shapes where the payload does
/// not build as many bodies as there are names.
fn held_bodies(step: &str, records: Option<&solidcraft_kernel::ImportRecords>, names: Vec<String>) -> Vec<Held> {
    with_shapes(names, payload_shapes(step, records))
}

/// The bodies of an import already read, `names` giving each its name.
fn held_of_import(import: &solidcraft_kernel::StepImport, names: Vec<String>) -> Vec<Held> {
    with_shapes(names, Some(import_shapes(import)))
}

/// The places of the bodies whose volume and centre of mass another body of `shapes` has too:
/// nothing but their place tells them apart.
fn lookalikes(shapes: &[Option<Shape>]) -> HashSet<usize> {
    let fits = |i: usize, a: &Shape| shapes.iter().enumerate().any(|(k, b)| k != i && b.as_ref().is_some_and(|b| a.same(b)));
    shapes.iter().enumerate().filter(|(i, a)| a.as_ref().is_some_and(|a| fits(*i, a))).map(|(i, _)| i).collect()
}

/// How two bodies were told to be one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Via {
    /// The same name, once on each side.
    Name,
    /// The same volume and centre of mass, and no other body that fits either.
    Geometry,
    /// The names the design gives its faces, and its place: a body resized or moved as well.
    Faces,
}

impl Via {
    fn word(self) -> &'static str {
        match self {
            Via::Name => "name",
            Via::Geometry => "geometry",
            Via::Faces => "faces",
        }
    }
}

/// What [`pair_bodies`] made of two lists of bodies.
struct Pairing {
    /// `(held, file, how)`, in the file's order: one body of each, never twice.
    pairs: Vec<(usize, usize, Via)>,
    /// Bodies of `held` whose geometry fits several bodies of the file, or one that fits another
    /// body of `held` as well: not told, and left unpaired. With each, how many bodies of the file
    /// it fits and the first [`MAX_NAMED_CANDIDATES`] of them.
    ambiguous: Vec<(usize, usize, Vec<usize>)>,
    /// Bodies of the file an ambiguous body of `held` fits.
    ambiguous_file: HashSet<usize>,
    /// Bodies of `held` nothing in the file is.
    unmatched_held: Vec<usize>,
    /// Bodies of the file nothing in `held` is.
    unmatched_file: Vec<usize>,
}

/// Pair the bodies of `held` (what a design holds) with those of `file` (what the design file
/// gives), one to one: first those with the same name, unique on both sides, then those with the
/// same volume and centre of mass that fit no other body. A body that fits several is not paired.
fn pair_bodies(held: &[Held], file: &[Held]) -> Pairing {
    let unique = |bodies: &[Held]| -> HashMap<String, usize> {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for body in bodies {
            *counts.entry(body.name.as_str()).or_insert(0) += 1;
        }
        bodies
            .iter()
            .enumerate()
            .filter(|(_, body)| !body.name.is_empty() && counts.get(body.name.as_str()) == Some(&1))
            .map(|(i, body)| (body.name.clone(), i))
            .collect()
    };
    let (held_names, file_names) = (unique(held), unique(file));
    let mut found: Vec<Option<(usize, Via)>> = vec![None; held.len()];
    let mut taken = vec![false; file.len()];
    for (i, body) in held.iter().enumerate() {
        if held_names.get(&body.name) == Some(&i)
            && let Some(&j) = file_names.get(&body.name)
        {
            if let Some(slot) = found.get_mut(i) {
                *slot = Some((j, Via::Name));
            }
            if let Some(flag) = taken.get_mut(j) {
                *flag = true;
            }
        }
    }
    let free_held: Vec<usize> = (0..held.len()).filter(|i| found.get(*i).is_some_and(Option::is_none)).collect();
    let free_file: Vec<usize> = (0..file.len()).filter(|j| !taken.get(*j).copied().unwrap_or(true)).collect();
    let fits = |i: usize, j: usize| match (held.get(i).and_then(|b| b.shape.as_ref()), file.get(j).and_then(|b| b.shape.as_ref())) {
        (Some(a), Some(b)) => a.same(b),
        _ => false,
    };
    let mut ambiguous: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    let mut ambiguous_file: HashSet<usize> = HashSet::new();
    for &i in &free_held {
        let candidates: Vec<usize> = free_file.iter().copied().filter(|&j| fits(i, j)).collect();
        if candidates.len() == 1 && free_held.iter().filter(|&&k| fits(k, candidates[0])).count() == 1 {
            if let Some(slot) = found.get_mut(i) {
                *slot = Some((candidates[0], Via::Geometry));
            }
        } else if !candidates.is_empty() {
            // All of them are left unpaired; only a few are kept to name, so many alike bodies on
            // each side do not keep (and report) every body of one side for each of the other.
            ambiguous_file.extend(candidates.iter().copied());
            ambiguous.push((i, candidates.len(), candidates.into_iter().take(MAX_NAMED_CANDIDATES).collect()));
        }
    }
    let mut pairs: Vec<(usize, usize, Via)> = found.iter().enumerate().filter_map(|(i, m)| m.map(|(j, via)| (i, j, via))).collect();
    pairs.sort_by_key(|(_, j, _)| *j);
    let matched_file: HashSet<usize> = pairs.iter().map(|(_, j, _)| *j).collect();
    let ambiguous_held: HashSet<usize> = ambiguous.iter().map(|(i, _, _)| *i).collect();
    let unmatched_held = (0..held.len()).filter(|i| found.get(*i).is_some_and(Option::is_none) && !ambiguous_held.contains(i)).collect();
    let unmatched_file = (0..file.len()).filter(|j| !matched_file.contains(j) && !ambiguous_file.contains(j)).collect();
    Pairing { pairs, ambiguous, ambiguous_file, unmatched_held, unmatched_file }
}

/// `names`, the first of `count` names, as one text: `A, B and 3 more`.
fn some_of(names: Vec<String>, count: usize) -> String {
    let more = count.saturating_sub(names.len());
    if more > 0 { format!("{} and {more} more", names.join(", ")) } else { names.join(", ") }
}

/// Whether a body of this design that has the material `parent` takes what its design file
/// gives: the same built-in material, or a definition with the same properties (this design may
/// hold it as a `(linked N)` copy of the same name).
fn materials_agree(doc: &Document, parent: &str, source: &SourceProperties) -> bool {
    match &source.definition {
        None => parent.eq_ignore_ascii_case(&source.material),
        Some(definition) => doc.user_material(parent).is_some_and(|held| {
            linked_stem(&held.name).eq_ignore_ascii_case(linked_stem(&definition.name)) && same_material_properties(definition, held)
        }),
    }
}

/// `component.links_check`.
pub(super) fn links_check(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.links_check";
    let only = match p.get("component") {
        None => None,
        Some(_) => Some(component_key(s, p, "component", cmd)?),
    };
    if let Some(c) = only
        && !s.doc.links.contains_key(&c)
    {
        let name = s.doc.components.iter().find(|x| x.id == c).map_or_else(|| c.to_string(), |x| x.name.clone());
        return Err(bad(cmd, format!("{name}: that component is not linked to a design")));
    }
    // A linked design saved without the bodies of its own links reads them as it opens.
    let _reading = Opening::enter(s.path.as_deref(), LinkedRead::All);
    // Which files are no longer what their link read is `component.links`' own comparison.
    let listing = super::list_links_for(s, only)?;
    let changed_by_comp: std::collections::HashMap<u64, bool> = listing["links"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["component"].as_u64()?, entry["changed"].as_bool()?)))
        .collect();
    let s = &*s;
    let validation = s.validation();
    let mut files = LinkedFiles::default();
    let mut links = Vec::new();
    for (comp, link) in &s.doc.links {
        if only.is_some_and(|c| c != *comp) {
            continue;
        }
        if solidcraft_doc::progress::cancelled() {
            break;
        }
        let changed = changed_by_comp.get(comp).copied();
        links.push(check_link(s, *comp, link, changed, validation, &mut files));
    }
    reply(cmd, LinksCheckResult { links, param_warnings: Vec::new() })
}

/// What a design file gives a link, as [`compare`] uses it.
struct FileSide {
    bodies: Vec<Held>,
    properties: Vec<SourceProperties>,
    warnings: Vec<String>,
}

/// What tells two reads of one design file apart: the file, the configuration row, its creation
/// identity and the parameters built, and whether the design's components are kept.
type FileKey = (std::path::PathBuf, Option<u64>, Option<u64>, BTreeMap<String, String>, bool);

/// The design files one check has read, each once for each way it is linked, however many
/// components link it. A file that can't be read is not tried again either.
#[derive(Default)]
struct LinkedFiles(HashMap<FileKey, std::result::Result<std::rc::Rc<FileSide>, String>>);

impl LinkedFiles {
    /// What the file `link` names (`file`) gives, read as Update Links reads it: a link that keeps
    /// the design's components holds the bodies of each component's first placement only, so the
    /// file's bodies are taken the same way.
    fn read(
        &mut self,
        file: &std::path::Path,
        link: &DesignLink,
        own: Option<&str>,
        validation: solidcraft_kernel::Validation,
    ) -> std::result::Result<std::rc::Rc<FileSide>, String> {
        let structure = super::tree::Keep::of(link.tree.as_ref()).structure();
        let key = (file.to_path_buf(), link.configuration, link.configuration_identity, link.parameters.clone(), structure);
        self.0
            .entry(key)
            .or_insert_with(|| {
                let bytes = read_link(file, own, false).map_err(|e| e.to_string())?;
                let ((_, read, _, _, properties, _, notes), ..) =
                    source_bodies(file, &bytes, link, super::StepImportMode::default(), validation, structure, false).map_err(|e| e.to_string())?;
                let warnings = read.warnings.iter().cloned().chain(notes).collect();
                Ok(std::rc::Rc::new(FileSide { bodies: held_of_import(&read.import, read.body_names.clone()), properties, warnings }))
            })
            .clone()
    }
}

/// One link against its design file.
fn check_link(
    s: &Session,
    comp: u64,
    link: &DesignLink,
    changed: Option<bool>,
    validation: solidcraft_kernel::Validation,
    files: &mut LinkedFiles,
) -> LinkCheck {
    let name = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone());
    let mut check = LinkCheck {
        component: comp,
        name,
        path: link.path.clone(),
        status: LinkCheckStatus::Unchecked,
        changed,
        reason: None,
        diverged: Vec::new(),
        bodies: Vec::new(),
        missing_materials: Vec::new(),
        warnings: Vec::new(),
    };
    match compare(s, comp, link, validation, files, &mut check) {
        Ok(()) => {
            if changed == Some(true) {
                check.status = LinkCheckStatus::Stale;
            } else if !check.diverged.is_empty() || !check.missing_materials.is_empty() {
                check.status = LinkCheckStatus::Diverged;
            } else if changed == Some(false) {
                check.status = LinkCheckStatus::Clean;
            } else {
                check.status = LinkCheckStatus::Unchecked;
                check.reason = Some("the link has no saved file digest, so whether the file changed since it was last read cannot be told".into());
            }
        }
        Err(why) => {
            // A file that changed is stale whether or not its bodies can be compared.
            check.status = if changed == Some(true) { LinkCheckStatus::Stale } else { LinkCheckStatus::Unchecked };
            check.reason = Some(why);
        }
    }
    check
}

/// Fill `check` with how the bodies `link` holds differ from the design file it names, or say why
/// they can't be compared.
fn compare(
    s: &Session,
    comp: u64,
    link: &DesignLink,
    validation: solidcraft_kernel::Validation,
    files: &mut LinkedFiles,
    check: &mut LinkCheck,
) -> std::result::Result<(), String> {
    let own = s.path.as_deref();
    if link.path.is_empty() {
        return Err("its design came from this session and has no file".into());
    }
    if !link.is_design() {
        return Err("the file is a STEP file or an importer's, not a design: only its change is told".into());
    }
    link_refused(own, &link.path).map_err(|e| e.to_string())?;
    let file = resolve(own, &link.path);
    let gone = || "its linked bodies are gone; break the link or insert the design again".to_string();
    let feature = s.doc.feature(link.feature).filter(|f| f.component == comp).ok_or_else(gone)?;
    let FeatureKind::Import { step, records, .. } = &feature.kind else { return Err(gone()) };
    let shown = file.display().to_string();
    let held_names = old_source_body_names(step, records.as_deref(), &shown, solidcraft_io::StepNames::default(), false)
        .filter(|names| !names.is_empty())
        .ok_or_else(|| "this design holds none of its bodies (it was saved without them): run component.update_links".to_string())?;
    let held = held_bodies(step, records.as_deref(), held_names);
    let given = files.read(&file, link, own, validation)?;
    let FileSide { bodies: file_bodies, properties, warnings } = &*given;
    check.warnings.extend(warnings.iter().cloned());
    let (effective, _) = feature_body_context(s, link.feature);
    let assembly = |i: usize| effective.get(i).filter(|n| !n.is_empty()).cloned().or_else(|| held.get(i).map(|b| b.name.clone())).unwrap_or_default();
    let volume = |shape: Option<&Shape>| shape.map(|x| x.volume);
    let center = |shape: Option<&Shape>| shape.map(|x| x.center);
    let pairing = pair_bodies(&held, file_bodies);
    let (mut names, mut materials, mut geometry, mut bodies) = (false, false, false, false);
    let mut unmeasured: Vec<String> = Vec::new();
    for &(i, j, via) in &pairing.pairs {
        let (Some(mine), Some(theirs)) = (held.get(i), file_bodies.get(j)) else { continue };
        let body = assembly(i);
        let parent_material = s.doc.body_material(&body);
        let source = properties.get(j);
        let mut differs: Vec<String> = Vec::new();
        if body != theirs.name {
            differs.push("name".into());
            names = true;
        }
        if source.is_some_and(|source| !materials_agree(&s.doc, &parent_material, source)) {
            differs.push("material".into());
            materials = true;
        }
        match (&mine.shape, &theirs.shape) {
            (Some(a), Some(b)) if !a.unchanged(b) => {
                differs.push("geometry".into());
                geometry = true;
            }
            (Some(_), Some(_)) => {}
            // Not measured on one side: not compared, which is not the same as unchanged.
            _ => unmeasured.push(body.clone()),
        }
        if !differs.is_empty() {
            check.bodies.push(BodyDrift {
                body: Some(body),
                child: Some(theirs.name.clone()),
                matched_by: Some(via.word().into()),
                differs,
                material: Some(parent_material),
                child_material: source.map(|source| source.material.clone()),
                volume_mm3: volume(mine.shape.as_ref()),
                child_volume_mm3: volume(theirs.shape.as_ref()),
                center_mm: center(mine.shape.as_ref()),
                child_center_mm: center(theirs.shape.as_ref()),
            });
        }
    }
    if !unmeasured.is_empty() {
        let count = unmeasured.len();
        unmeasured.truncate(MAX_NAMED_CANDIDATES);
        check.warnings.push(format!("the geometry of {} could not be measured on both sides, so it was not compared", some_of(unmeasured, count)));
    }
    for &i in &pairing.unmatched_held {
        let Some(mine) = held.get(i) else { continue };
        let body = assembly(i);
        check.bodies.push(BodyDrift {
            material: Some(s.doc.body_material(&body)),
            body: Some(body),
            child: None,
            matched_by: None,
            differs: vec!["removed".into()],
            child_material: None,
            volume_mm3: volume(mine.shape.as_ref()),
            child_volume_mm3: None,
            center_mm: center(mine.shape.as_ref()),
            child_center_mm: None,
        });
        bodies = true;
    }
    for (i, count, named) in &pairing.ambiguous {
        let Some(mine) = held.get(*i) else { continue };
        let body = assembly(*i);
        let fitting: Vec<String> = named.iter().filter_map(|j| file_bodies.get(*j)).map(|b| b.name.clone()).collect();
        check.bodies.push(BodyDrift {
            material: Some(s.doc.body_material(&body)),
            body: Some(body),
            child: Some(some_of(fitting, *count)),
            matched_by: None,
            differs: vec!["ambiguous".into()],
            child_material: None,
            volume_mm3: volume(mine.shape.as_ref()),
            child_volume_mm3: None,
            center_mm: center(mine.shape.as_ref()),
            child_center_mm: None,
        });
        bodies = true;
    }
    for &j in &pairing.unmatched_file {
        let Some(theirs) = file_bodies.get(j) else { continue };
        check.bodies.push(BodyDrift {
            body: None,
            child: Some(theirs.name.clone()),
            matched_by: None,
            differs: vec!["added".into()],
            material: None,
            child_material: properties.get(j).map(|source| source.material.clone()),
            volume_mm3: None,
            child_volume_mm3: volume(theirs.shape.as_ref()),
            center_mm: None,
            child_center_mm: center(theirs.shape.as_ref()),
        });
        bodies = true;
    }
    // Materials the file defines that this design's library does not have.
    let mut missing: BTreeMap<String, (f64, Vec<String>)> = BTreeMap::new();
    for (j, source) in properties.iter().enumerate() {
        let Some(definition) = &source.definition else { continue };
        if s.doc.material_name(&definition.name).is_none() {
            let user = file_bodies.get(j).map_or_else(|| format!("#{j}"), |b| b.name.clone());
            missing.entry(definition.name.clone()).or_insert_with(|| (definition.density, Vec::new())).1.push(user);
        }
    }
    materials |= !missing.is_empty();
    check.missing_materials = missing.into_iter().map(|(name, (density, bodies))| MissingMaterial { name, density_g_cm3: density, bodies }).collect();
    for (flag, word) in [(names, "names"), (materials, "materials"), (geometry, "geometry"), (bodies, "bodies")] {
        if flag {
            check.diverged.push(word.into());
        }
    }
    Ok(())
}

/// What `component.update_links` decided about the bodies of a link, for its `realigned` and
/// `refused` lists.
pub(super) enum Event {
    /// A body of this design now follows the body it is in the linked design.
    Followed { component: u64, name: String, body: String, was: String, now: String, via: Via },
    /// Bodies the update could not tell apart or match.
    Refused { component: u64, name: String, bodies: Vec<String>, reason: String },
}

/// What `component.update_links` was asked to realign, and what it noted on the way.
#[derive(Default)]
pub(super) struct RealignState {
    /// Bodies follow their identity, then take their design's names.
    pub(super) names: bool,
    /// Bodies take their design's materials.
    pub(super) materials: bool,
    /// What each linked design gave, per body, as the update read it.
    pub(super) captured: Vec<(u64, Vec<SourceProperties>)>,
    /// What the update decided about each link's bodies as it replaced them.
    pub(super) events: Vec<Event>,
    /// `(component, body of its design by place)` of the bodies the update could not tell from
    /// the others: they keep the names they have, as nothing says which body they were.
    pub(super) unsettled: HashSet<(u64, usize)>,
}

/// `realign` and `dry_run` of `component.update_links`: what to realign (nothing: neither) and
/// whether to change nothing.
pub(super) fn realign_request(p: &Value, cmd: &str) -> Result<(RealignState, bool)> {
    let (names, materials) = match p.get("realign") {
        None | Some(Value::Null) => (false, false),
        Some(Value::String(word)) if word == "names" => (true, false),
        Some(Value::String(word)) if word == "materials" => (false, true),
        Some(Value::String(word)) if word == "all" => (true, true),
        Some(_) => return Err(bad(cmd, "`realign` must be names, materials or all")),
    };
    let dry_run = match p.get("dry_run") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return Err(bad(cmd, "`dry_run` must be true or false")),
    };
    Ok((RealignState { names, materials, ..Default::default() }, dry_run))
}

/// What `realign: names` knows of the bodies of a link as the update replaces them: which body of
/// the design file is which body this design holds ([`pair_bodies`]), and which look alike.
pub(super) struct Identity {
    /// The bodies this design holds, by their place in the link.
    held: Vec<Held>,
    /// The bodies the design file gives now.
    file: Vec<Held>,
    /// For each body of `file`, the place of the body of `held` it is, and how that was told.
    places: Vec<Option<(usize, Via)>>,
    /// Bodies of `held` that fit several bodies of the file ([`Pairing::ambiguous`]).
    ambiguous: Vec<(usize, usize, Vec<usize>)>,
    ambiguous_held: HashSet<usize>,
    ambiguous_file: HashSet<usize>,
}

impl Identity {
    /// `old` is what the link holds, whose bodies this design calls `old_names`; `new_import` what
    /// the file gives now, with the names `new_names`. `None` when the held bodies' own names
    /// cannot be read, or are not one to each of `old_names`.
    pub(super) fn of(
        old: &ImportSource,
        new_import: &solidcraft_kernel::StepImport,
        file: &str,
        old_names: &[String],
        new_names: &[String],
    ) -> Option<Identity> {
        let was = old_source_body_names(&old.0, old.1.as_deref(), file, solidcraft_io::StepNames::default(), false)?;
        if was.len() != old_names.len() {
            return None;
        }
        let held = held_bodies(&old.0, old.1.as_deref(), was);
        let file = held_of_import(new_import, new_names.to_vec());
        let Pairing { pairs, ambiguous, ambiguous_file, .. } = pair_bodies(&held, &file);
        let mut places = vec![None; file.len()];
        for (i, j, via) in pairs {
            if let Some(place) = places.get_mut(j) {
                *place = Some((i, via));
            }
        }
        let ambiguous_held = ambiguous.iter().map(|(i, _, _)| *i).collect();
        Some(Identity { held, file, places, ambiguous, ambiguous_held, ambiguous_file })
    }

    /// The place of the body this design holds that the file's body `j` is, by name or geometry.
    pub(super) fn place(&self, j: usize) -> Option<usize> {
        self.places.get(j).copied().flatten().map(|(i, _)| i)
    }

    /// Whether the held body `i` and the file's body `j` have the same volume and centre of mass
    /// but others do as well, so that nothing tells whether they are one.
    pub(super) fn alike(&self, i: usize, j: usize) -> bool {
        let shape = |bodies: &[Held], k: usize| bodies.get(k).and_then(|b| b.shape);
        self.ambiguous_held.contains(&i)
            && self.ambiguous_file.contains(&j)
            && shape(&self.held, i).zip(shape(&self.file, j)).is_some_and(|(a, b)| a.same(&b))
    }

    /// Notes in `state` what the update made of the bodies of the component `comp`, called
    /// `cname`: `slots` has, for each body of the file, the place of the held body it took over.
    /// `old_names` are the names this design gives the held bodies, `prior_unsettled` the places
    /// an earlier update could not tell.
    pub(super) fn note(
        &self,
        state: &mut RealignState,
        comp: u64,
        cname: &str,
        slots: &[Option<usize>],
        old_names: &[String],
        prior_unsettled: &std::collections::BTreeSet<usize>,
    ) {
        let mut refuse = |bodies: Vec<String>, reason: String| {
            state.events.push(Event::Refused { component: comp, name: cname.to_string(), bodies, reason });
        };
        for (i, count, named) in &self.ambiguous {
            let mut bodies: Vec<String> = self.held.get(*i).map(|b| b.name.clone()).into_iter().collect();
            let fitting: Vec<String> = named.iter().filter_map(|j| self.file.get(*j)).map(|b| b.name.clone()).collect();
            bodies.extend(fitting.iter().cloned());
            let summary = some_of(fitting, *count);
            refuse(
                bodies,
                format!(
                    "its volume and centre of mass fit several bodies of the design ({summary}), so it is not told which is which; they keep the places the update gave them"
                ),
            );
        }
        let taken: HashSet<usize> = slots.iter().flatten().copied().collect();
        let gone: Vec<String> = (0..self.held.len())
            .filter(|i| !taken.contains(i) && !self.ambiguous_held.contains(i))
            .filter_map(|i| self.held.get(i))
            .map(|b| b.name.clone())
            .collect();
        let came = slots.iter().enumerate().filter(|(j, slot)| slot.is_none() && !self.ambiguous_file.contains(j));
        let came: Vec<String> = came.filter_map(|(j, _)| self.file.get(j)).map(|b| b.name.clone()).collect();
        if !gone.is_empty() && !came.is_empty() {
            let reason = format!(
                "nothing tells that a body of the design is one of these under another name, so {} is taken as deleted and {} as new",
                gone.join(", "),
                came.join(", ")
            );
            refuse(gone.into_iter().chain(came).collect(), reason);
        }
        let mut carried: Vec<String> = Vec::new();
        for (j, slot) in slots.iter().enumerate() {
            let Some(after) = self.file.get(j) else { continue };
            let Some((i, before)) = slot.and_then(|i| self.held.get(i).map(|before| (i, before))) else {
                if self.ambiguous_file.contains(&j) {
                    state.unsettled.insert((comp, j));
                }
                continue;
            };
            let local = old_names.get(i).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| before.name.clone());
            // It keeps what this design says of the body, but not told for sure: neither is its name.
            if self.ambiguous_held.contains(&i) || self.ambiguous_file.contains(&j) {
                state.unsettled.insert((comp, j));
                continue;
            }
            if prior_unsettled.contains(&i) && local != after.name {
                state.unsettled.insert((comp, j));
                carried.extend([local, after.name.clone()]);
                continue;
            }
            if i != j || before.name != after.name {
                let via = self.places.get(j).copied().flatten().filter(|(k, _)| *k == i).map_or(Via::Faces, |(_, via)| via);
                state.events.push(Event::Followed {
                    component: comp,
                    name: cname.to_string(),
                    body: local,
                    was: before.name.clone(),
                    now: after.name.clone(),
                    via,
                });
            }
        }
        if !carried.is_empty() {
            state.events.push(Event::Refused {
                component: comp,
                name: cname.to_string(),
                bodies: carried,
                reason: "an earlier update could not tell which body of the design these were, and nothing since tells which is which".into(),
            });
        }
    }
}

/// What `realign` does after the update has replaced the bodies: the bodies take the names and
/// the materials their designs give them. Returns every change made and every body refused.
pub(super) fn realign_after(s: &mut Session, state: RealignState) -> Result<(Vec<RealignChange>, Vec<RealignRefusal>)> {
    let mut changes: Vec<RealignChange> = Vec::new();
    let mut refused: Vec<RealignRefusal> = Vec::new();
    for event in state.events {
        match event {
            Event::Followed { component, name, body, was, now, via } => changes.push(RealignChange {
                component,
                name,
                kind: "identity".into(),
                body,
                from: Some(was),
                to: now,
                matched_by: Some(via.word().into()),
            }),
            Event::Refused { component, name, bodies, reason } => refused.push(RealignRefusal { component, name, bodies, reason }),
        }
    }
    if !(state.names || state.materials) {
        return Ok((changes, refused));
    }
    let before = s.doc.clone();
    let mut done: HashSet<u64> = HashSet::new();
    for (comp, properties) in &state.captured {
        if !done.insert(*comp) {
            continue;
        }
        let Some(link) = s.doc.links.get(comp).cloned() else { continue };
        if !link.is_design() || link.path.is_empty() {
            continue;
        }
        let name = s.doc.components.iter().find(|c| c.id == *comp).map(|c| c.name.clone()).unwrap_or_default();
        if state.names {
            let unsettled: HashSet<usize> = state.unsettled.iter().filter(|(c, _)| c == comp).map(|(_, j)| *j).collect();
            rename_bodies(s, *comp, &name, &link, &unsettled, &mut changes, &mut refused);
        }
        if state.materials {
            realign_materials(s, *comp, &name, &link, properties, &mut changes, &mut refused)?;
        }
    }
    // Nothing to change leaves the design as it was, with no undo step of its own.
    if *s.doc == *before {
        s.doc = before;
    } else {
        s.refresh();
    }
    Ok((changes, refused))
}

/// The bodies of `link`'s feature that are in the model now, by the names this design gives them.
fn alive_bodies(s: &Session, feature: u64) -> HashSet<String> {
    s.model.state().bodies.iter().filter(|b| b.feature == feature).map(|b| b.name.clone()).collect()
}

/// The bodies of a linked design take the names their design gives them, through the rename
/// `body.rename` does, so the materials, looks and later features that name a body follow it. A
/// body that cannot take its name (another body has it) keeps its name and is refused, and so does
/// one the update could not tell from the others (`unsettled`, by place in the design), or that
/// the design holds a lookalike of ([`lookalikes`]).
fn rename_bodies(
    s: &mut Session,
    comp: u64,
    name: &str,
    link: &DesignLink,
    unsettled: &HashSet<usize>,
    changes: &mut Vec<RealignChange>,
    refused: &mut Vec<RealignRefusal>,
) {
    let file = resolve(s.path.as_deref(), &link.path).display().to_string();
    let Some(FeatureKind::Import { step, records, .. }) = s.doc.feature(link.feature).map(|f| &f.kind) else { return };
    let Some(sources) = old_source_body_names(step, records.as_deref(), &file, solidcraft_io::StepNames::default(), false) else { return };
    let (assembly, _) = feature_body_context(s, link.feature);
    let alive = alive_bodies(s, link.feature);
    let renamed = |from: &str, to: &str| RealignChange {
        component: comp,
        name: name.to_string(),
        kind: "name".into(),
        body: from.to_string(),
        from: Some(from.to_string()),
        to: to.to_string(),
        matched_by: None,
    };
    let refusal = |from: String, to: String, why: &str| RealignRefusal {
        component: comp,
        name: name.to_string(),
        reason: format!("{from} keeps its name instead of {to}: {why}"),
        bodies: vec![from, to],
    };
    // Measured only when some body with a non-unique source name is to take another name.
    let mut source_counts: HashMap<&str, usize> = HashMap::new();
    for source in &sources {
        let to = source.trim();
        if !to.is_empty() {
            *source_counts.entry(to).or_default() += 1;
        }
    }
    let mut alike: Option<HashSet<usize>> = None;
    let mut settled_slots: Vec<usize> = Vec::new();
    let mut blocked: Vec<(String, String, String)> = Vec::new();
    for (slot, source) in sources.iter().enumerate() {
        let to = source.trim();
        let Some(from) = assembly.get(slot).filter(|n| !n.is_empty() && alive.contains(n.as_str())).cloned() else { continue };
        if to.is_empty() || from == to {
            if from == to && link.unsettled.contains(&slot) {
                settled_slots.push(slot);
            }
            continue;
        }
        if unsettled.contains(&slot) {
            continue;
        }
        if link.unsettled.contains(&slot) {
            refused.push(refusal(
                from,
                to.to_string(),
                "an earlier update could not tell which body of the design this is, and nothing since tells which it is",
            ));
            continue;
        }
        // Only refuse lookalikes here when the source shares the target name across multiple slots;
        // unique unchanged source names locally renamed in the assembly keep their slot binding.
        if source_counts.get(to).copied().unwrap_or(0) > 1
            && alike.get_or_insert_with(|| lookalikes(&payload_shapes(step, records.as_deref()).unwrap_or_default())).contains(&slot)
        {
            refused.push(refusal(
                from,
                to.to_string(),
                "the design holds a body of the same volume and centre of mass, and nothing tells which of them it is",
            ));
            continue;
        }
        blocked.push((from, to.to_string(), String::new()));
    }
    if !settled_slots.is_empty()
        && let Some(kept) = s.doc_mut().links.get_mut(&comp)
    {
        for slot in settled_slots {
            kept.unsettled.remove(&slot);
        }
    }
    // A name another body has now may be free once that body is renamed (a chain): go on while
    // some rename goes through.
    loop {
        let tried = blocked.len();
        let mut next = Vec::new();
        for (from, to, _) in blocked {
            match rename_now(s, &from, &to) {
                Ok(()) => changes.push(renamed(&from, &to)),
                Err(why) => next.push((from, to, why)),
            }
        }
        blocked = next;
        if blocked.is_empty() || blocked.len() == tried {
            break;
        }
    }
    // What is left is blocked by a body that stays as it is, or is a cycle (a swap). Only a rename
    // whose target is the name another blocked rename gives up can be part of a cycle: refuse the
    // others, then look again, since refusing one can break a chain.
    loop {
        let gives_up: HashSet<String> = blocked.iter().map(|(from, _, _)| from.clone()).collect();
        let (cycle, stuck): (Vec<_>, Vec<_>) = blocked.into_iter().partition(|(_, to, _)| gives_up.contains(to));
        let stable = stuck.is_empty();
        for (from, to, why) in stuck {
            refused.push(refusal(from, to, &why));
        }
        blocked = cycle;
        if stable {
            break;
        }
    }
    if blocked.is_empty() {
        return;
    }
    // Each body of a cycle steps aside to a name of its own, then takes its name. All of them or
    // none: a failure puts the design back as it was before the first step.
    let snapshot = s.doc.clone();
    let mark = changes.len();
    let mut staged: Vec<(String, String, String)> = Vec::new();
    let mut failure: Option<String> = None;
    let mut reserved: HashSet<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    reserved.extend(blocked.iter().map(|(_, to, _)| to.clone()));
    for (from, to, _) in &blocked {
        let mut aside = format!("{from} (renaming)");
        if !reserved.insert(aside.clone()) {
            aside = (2..).map(|n| format!("{from} (renaming {n})")).find(|candidate| reserved.insert(candidate.clone())).unwrap_or(aside);
        }
        match rename_now(s, from, &aside) {
            Ok(()) => staged.push((from.clone(), aside, to.clone())),
            Err(why) => {
                failure = Some(why);
                break;
            }
        }
    }
    if failure.is_none() {
        for (from, aside, to) in &staged {
            match rename_now(s, aside, to) {
                Ok(()) => changes.push(renamed(from, to)),
                Err(why) => {
                    failure = Some(why);
                    break;
                }
            }
        }
    }
    if let Some(why) = failure {
        s.doc = snapshot;
        s.refresh();
        changes.truncate(mark);
        let why = format!("the swap of names it belongs to could not be done ({why}), so none of it was");
        for (from, to, _) in blocked {
            refused.push(refusal(from, to, &why));
        }
    }
}

/// Rename the body `from` to `to`, as `body.rename` does. The design is as it was when it can't.
/// The model is refreshed after a rename, which the next one reads.
fn rename_now(s: &mut Session, from: &str, to: &str) -> std::result::Result<(), String> {
    let held = s.doc.clone();
    // As Relink: a name a Remove feature's body holds is refused, not moved aside.
    match super::super::browser::rename_one(s, "component.update_links", from, to, false) {
        Ok(_) => {
            s.refresh();
            Ok(())
        }
        Err(e) => {
            if !std::sync::Arc::ptr_eq(&s.doc, &held) {
                s.doc = held;
                s.refresh();
            }
            Err(e.to_string())
        }
    }
}

/// The bodies of a linked design take the materials their design gives them, and the definitions
/// of those this design lacks come into its library (a definition this design already has with
/// other properties is added as a `(linked N)` copy, as inheriting a material always does).
fn realign_materials(
    s: &mut Session,
    comp: u64,
    name: &str,
    link: &DesignLink,
    properties: &[SourceProperties],
    changes: &mut Vec<RealignChange>,
    refused: &mut Vec<RealignRefusal>,
) -> Result<()> {
    let (assembly, _) = feature_body_context(s, link.feature);
    let alive = alive_bodies(s, link.feature);
    let candidates = link_inherited_linked_copies(&s.doc);
    let mut inherited = s.doc.links.get(&comp).map(|l| l.inherited.clone()).unwrap_or_default();
    if inherited.len() < properties.len() {
        inherited.resize(properties.len(), LinkedBodyProperties::default());
    }
    let mut baseline_changed = false;
    for (slot, source) in properties.iter().enumerate() {
        let Some(body) = assembly.get(slot).filter(|n| !n.is_empty() && alive.contains(n.as_str())).cloned() else { continue };
        let known = s.doc.user_materials.len();
        // The design's own material, or a linked copy of that name: not the material the body
        // took before, which an update reuses when only the name changed (`Alloy A` renamed
        // `Alloy B`), since realigning is to take the name the design gives.
        let wanted = match inherit_material(s.doc_mut(), source, None, &candidates) {
            Ok(material) => material,
            Err(e) => {
                refused.push(RealignRefusal { component: comp, name: name.to_string(), bodies: vec![body], reason: e.to_string() });
                continue;
            }
        };
        if s.doc.user_materials.len() > known {
            changes.push(RealignChange {
                component: comp,
                name: name.to_string(),
                kind: "material_definition".into(),
                body: body.clone(),
                from: None,
                to: wanted.clone(),
                matched_by: None,
            });
        }
        let current = s.doc.body_material(&body);
        if !current.eq_ignore_ascii_case(&wanted) {
            s.doc_mut().materials.insert(body.clone(), wanted.clone());
            changes.push(RealignChange {
                component: comp,
                name: name.to_string(),
                kind: "material".into(),
                body: body.clone(),
                from: Some(current),
                to: wanted.clone(),
                matched_by: None,
            });
        }
        // What the link last took from the body follows, so a later update starts from it.
        let fingerprint = material_fingerprint(&s.doc, &wanted)?;
        if let Some(held) = inherited.get_mut(slot)
            && (held.material != wanted || held.material_fingerprint != fingerprint)
        {
            held.material.clone_from(&wanted);
            held.material_fingerprint = fingerprint;
            baseline_changed = true;
        }
    }
    if baseline_changed && let Some(kept) = s.doc_mut().links.get_mut(&comp) {
        kept.inherited = inherited;
    }
    Ok(())
}

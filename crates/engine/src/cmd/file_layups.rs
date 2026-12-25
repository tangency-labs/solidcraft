//! The layups of composite parts an imported STEP file describes (#36640): `inspect.layups`, and
//! the `file_layups` of an import's reply. The kernel reads them from the STEP text the design
//! holds ([`solidcraft_kernel::step_read_layups`]) each time they are asked for, so nothing is
//! saved for them. Here each layup gets the bodies the design has of its part now.
//!
//! The values are the file's own words. What the design did to a body since is not worked into
//! them. A mirrored body gets no layup but a message: its angles turn the other way, and no rule
//! for that is settled yet.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use solidcraft_doc::{Document, Feature, FeatureKind, ModelBody};
use solidcraft_kernel::api::import::{PartLayup, ReadLayups};
use solidcraft_kernel::api::record::step::layups as read;

use super::CommandSpec;
use crate::params::{bad, str_};
use crate::schema::layups::{
    FileLayups, LayupArea, LayupCount, LayupDocument, LayupFinding, LayupMaterial, LayupPlace, LayupPly, LayupReference, LayupTable, LayupsParams,
    PartLayup as PartLayupReply,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CONTRACT: TypedContract<LayupsParams> = TypedContract::new();

/// Most plies and areas one reply lists.
const MAX_ROWS: usize = 200_000;

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("inspect.layups", "Inspect Composite Layups", crate::checked!("inspect.layups", layups))
        .icon("measure")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<FileLayups>)
        .params(
            "body?: name (default every part) \
             → parts: [{part?, id?, bodies: [names], source: file, \
             tables: [{id, name?, description?, kind: plies|zone (not read yet: percentage|assembly|smeared|unstated), record, layers, thickness? (of all layers), \
             plies: [{layer (from 1 at the base surface), layer_name?, id, name?, kind: ply|core|filament_laminate|laminate, material?: {name?, number?, category?, specifications?}, thickness?, angle_deg?, \
             reference?: {id, name?, kind: frame|curve|cylinder|pole|points|user_defined, origin?, direction? (of 0°), normal? (angles turn about it by the right-hand rule), offset_deg?, reversed?}, findings?}], counts?, findings?}], \
             areas?: [{id, name?, kind (no_splice_area, strategy_point, ..., user_defined or other), record, user_type?, extent?: area|line|point, table?, layer?, ply?, places?: [{id, name?, description?, geometry?, point?}], documents?: [{number, name?}], findings?}], \
             counts?: [{what, stated, read?}], findings?: [{kind, detail}]}], not_read?: [sentences]. \
             What imported STEP files state of the layups of composite parts, in mm and degrees and in the part's coordinates in the file; read from the STEP text the design holds, compared with no shape, and nothing is changed. A mirrored part gets the finding mirrored_part and no table",
        )];

fn layups(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.layups";
    let only = match p.get("body") {
        None | Some(Value::Null) => None,
        Some(_) => Some(str_(p, "body").ok_or_else(|| bad(cmd, "`body` must be a body name"))?),
    };
    let st = s.world_state()?;
    if let Some(name) = only
        && st.body(name).is_none()
    {
        return Err(bad(cmd, format!("no body `{name}`")));
    }
    let listed = st.bodies.iter().filter(|b| only.is_none_or(|n| b.name == n));
    let found = file_layups(s, listed, None, only.is_none()).unwrap_or_default();
    serde_json::to_value(found).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The layups imported files describe for `bodies`; `None` when there is nothing to say of any.
/// `feature`: one import only, else all of the design's. `whole`: `bodies` are all there are, so
/// what the files say beyond them is said too.
pub(super) fn file_layups<'a>(s: &Session, bodies: impl Iterator<Item = &'a ModelBody>, feature: Option<u64>, whole: bool) -> Option<FileLayups> {
    let mut read: Vec<(&Feature, ReadLayups)> = Vec::new();
    let mut out = FileLayups::default();
    for f in built(&s.doc).filter(|f| feature.is_none_or(|id| f.id == id)) {
        let FeatureKind::Import { step, body_index, .. } = &f.kind else { continue };
        if step.is_empty() {
            continue;
        }
        match solidcraft_kernel::step_read_layups(step, *body_index, f.closed_surface_models, f.body_names.len()) {
            Ok(layups) if layups.parts.is_empty() && layups.not_read.is_empty() => {}
            Ok(layups) => read.push((f, layups)),
            Err(e) => out.not_read.push(format!("the layups of `{}`: {e}", f.name)),
        }
    }
    let mut shown = if read.is_empty() { HashMap::new() } else { imported_bodies(&s.doc, bodies, read.iter().map(|(f, _)| *f)) };
    let mut rows = 0;
    for (f, layups) in read {
        if whole {
            out.not_read.extend(layups.not_read);
        }
        for part in layups.parts {
            let mut of_part: Vec<Shown> = Vec::new();
            for b in &part.bodies {
                let here = shown.remove(&(f.id, b.index)).unwrap_or_default();
                of_part.extend(here.into_iter().map(|(name, turned)| Shown { name, mirrored: turned != b.mirrored, scaled: b.scaled }));
            }
            if of_part.is_empty() && !whole {
                continue;
            }
            rows += part.layup.areas.len() + part.layup.tables.iter().map(|t| t.plies.len()).sum::<usize>();
            if rows > MAX_ROWS {
                out.not_read.push(format!("the layup of \"{}\" and the ones after it: there are over {MAX_ROWS} plies and areas", part.layup.name));
                return Some(out);
            }
            out.parts.push(part_layup(part, of_part));
        }
    }
    out.says_something().then_some(out)
}

/// The features the design is made of now.
fn built(doc: &Document) -> impl Iterator<Item = &Feature> {
    doc.features.iter().take(doc.marker.unwrap_or(usize::MAX)).filter(|f| !f.suppressed)
}

/// A body the design has of a part with a layup.
struct Shown {
    name: String,
    mirrored: bool,
    scaled: bool,
}

/// Which of `bodies` the design has of the imports `features`, by the import and the body's place
/// in the file: the imported bodies themselves, the pieces they were split into and their copies.
/// Each with whether the design has mirrored it.
fn imported_bodies<'a, 'f>(
    doc: &Document,
    bodies: impl Iterator<Item = &'a ModelBody>,
    features: impl Iterator<Item = &'f Feature>,
) -> HashMap<(u64, usize), Vec<(String, bool)>> {
    let mut imported: HashMap<&str, (u64, usize)> = HashMap::new();
    for f in features {
        for (i, name) in f.body_names.iter().enumerate().filter(|(_, n)| !n.trim().is_empty()) {
            imported.entry(name.trim()).or_insert((f.id, i));
        }
    }
    let copies = Copies::of(doc);
    let mut out: HashMap<(u64, usize), Vec<(String, bool)>> = HashMap::new();
    for body in bodies {
        if let Some((from, mirrored)) = copies.origin(doc, body.split_from.as_deref().unwrap_or_else(|| body.definition_name()), &imported) {
            out.entry(from).or_default().push((body.name.clone(), mirrored));
        }
    }
    out
}

/// What the design's mirrors and copies made.
struct Copies<'a> {
    /// Each body such a feature made, and whether it is mirrored.
    made: HashMap<&'a str, bool>,
    /// Bodies a mirror joined with their own image.
    joined: HashSet<&'a str>,
}

impl<'a> Copies<'a> {
    fn of(doc: &'a Document) -> Copies<'a> {
        let mut out = Copies { made: HashMap::new(), joined: HashSet::new() };
        for f in built(doc) {
            let mirrored = match &f.kind {
                FeatureKind::Mirror { bodies, combine, .. } => {
                    if *combine {
                        out.joined.extend(bodies.iter().map(|b| b.0.as_str()));
                    }
                    true
                }
                FeatureKind::Pattern { .. } | FeatureKind::Move { copy: true, .. } => false,
                _ => continue,
            };
            out.made.extend(f.body_names.iter().map(|name| (name.as_str(), mirrored)));
        }
        out
    }

    /// The imported body `name` is or was copied from, and whether it is mirrored.
    fn origin(&self, doc: &'a Document, name: &str, imported: &HashMap<&str, (u64, usize)>) -> Option<((u64, usize), bool)> {
        let mut mirrored = self.joined.contains(name);
        let mut seed: &str = name;
        // Each step goes back to an earlier copy, so there are no more of them than copies.
        for _ in 0..=self.made.len() {
            if let Some(from) = imported.get(seed) {
                return Some((*from, mirrored));
            }
            mirrored ^= *self.made.get(seed)?;
            seed = doc.copy_seed_body(seed)?;
        }
        None
    }
}

/// `part` as the reply gives it for `bodies`.
fn part_layup(part: PartLayup, bodies: Vec<Shown>) -> PartLayupReply {
    let layup = part.layup;
    let names = |mirrored: bool| -> Vec<String> { bodies.iter().filter(|b| b.mirrored == mirrored).map(|b| b.name.clone()).collect() };
    let (upright, mirrored) = (names(false), names(true));
    let mut out = PartLayupReply {
        part: layup.name,
        id: layup.part,
        bodies: upright,
        source: "file".into(),
        tables: Vec::new(),
        areas: Vec::new(),
        counts: Vec::new(),
        findings: Vec::new(),
    };
    if !mirrored.is_empty() {
        let (are, they) = if mirrored.len() == 1 { ("is", "its") } else { ("are", "their") };
        let detail = format!("{} {are} mirrored: {they} angles turn the other way, so no layup is given yet", listed(&mirrored));
        out.findings.push(finding(read::LayupFindingKind::MirroredPart, detail));
        if out.bodies.is_empty() {
            out.bodies = mirrored;
            return out;
        }
    }
    let scaled: Vec<String> = bodies.iter().filter(|b| b.scaled && !b.mirrored).map(|b| b.name.clone()).collect();
    if !scaled.is_empty() {
        let detail = format!("the file places {} scaled or sheared: the values are the part's before that", listed(&scaled));
        out.findings.push(finding(read::LayupFindingKind::ScaledPart, detail));
    }
    out.tables = layup.tables.into_iter().map(table).collect();
    out.areas = layup.areas.into_iter().map(area).collect();
    out.counts = counts(layup.counts);
    out.findings.extend(findings(layup.findings));
    out
}

/// The first few of `names`, and how many more there are.
fn listed(names: &[String]) -> String {
    const SHOWN: usize = 5;
    let mut out = names.iter().take(SHOWN).map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ");
    if names.len() > SHOWN {
        out += &format!(" and {} more", names.len() - SHOWN);
    }
    out
}

fn table(t: read::LayupTable) -> LayupTable {
    LayupTable {
        thickness: t.thickness().map(round),
        id: t.id,
        name: t.name,
        description: t.description,
        kind: t.kind.word().into(),
        record: t.record,
        layers: t.layers,
        plies: t.plies.into_iter().map(ply).collect(),
        counts: counts(t.counts),
        findings: findings(t.findings),
    }
}

fn ply(p: read::LayupPly) -> LayupPly {
    LayupPly {
        layer: p.layer,
        layer_name: p.layer_name,
        id: p.id,
        name: p.name,
        kind: p.kind.word().into(),
        material: p.material.map(|m| LayupMaterial { name: m.name, number: m.number, category: m.category, specifications: m.specifications }),
        thickness: p.thickness.map(round),
        angle_deg: p.angle.map(degrees),
        reference: p.reference.map(|r| LayupReference {
            id: r.id,
            name: r.name,
            kind: r.kind.word().into(),
            origin: r.origin.map(|p| p.map(round)),
            direction: r.direction.map(|d| d.map(round)),
            normal: r.normal.map(|d| d.map(round)),
            offset_deg: r.offset.map(degrees),
            reversed: r.reversed,
        }),
        findings: findings(p.findings),
    }
}

fn area(a: read::LayupArea) -> LayupArea {
    LayupArea {
        id: a.id,
        name: a.name,
        kind: a.kind,
        record: a.record,
        user_type: a.user_type,
        extent: a.extent.map(|e| e.word().into()),
        table: a.table,
        layer: a.layer,
        ply: a.ply,
        places: a
            .places
            .into_iter()
            .map(|p| LayupPlace { id: p.id, name: p.name, description: p.description, geometry: p.geometry, point: p.point.map(|p| p.map(round)) })
            .collect(),
        documents: a.documents.into_iter().map(|d| LayupDocument { number: d.number, name: d.name }).collect(),
        findings: findings(a.findings),
    }
}

fn counts(counts: Vec<read::StatedCount>) -> Vec<LayupCount> {
    counts.into_iter().map(|c| LayupCount { what: c.what, stated: c.stated, read: c.read }).collect()
}

fn findings(findings: Vec<read::LayupFinding>) -> Vec<LayupFinding> {
    findings.into_iter().map(|f| finding(f.kind, f.detail)).collect()
}

fn finding(kind: read::LayupFindingKind, detail: String) -> LayupFinding {
    LayupFinding { kind: kind.word().into(), detail }
}

/// Millimetres to a nanometre, with no negative zero.
fn round(x: f64) -> f64 {
    (x * 1e6).round() / 1e6 + 0.0
}

fn degrees(radians: f64) -> f64 {
    round(radians.to_degrees())
}

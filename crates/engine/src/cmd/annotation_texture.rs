//! Surface textures on the model (`annotation.texture.*`, #36560): an indication
//! ([`solidcraft_geom::surface_texture::Indication`]) on one face, read on an annotation plane, by
//! the rules frames and datums keep ([`super::annotation`]). Adding and editing refuse what the
//! record or the pick refuses. A face that is lost or split later is reported by `annotation.list`
//! and `annotation.check`, and the texture is never moved to another face. Values stay in the unit
//! they were given in, whatever unit the design has.

use std::cell::LazyCell;
use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::annotations::{Annotations, ModelControls, ModelTexture};
use solidcraft_geom::surface_texture::{AcceptanceRule, AmplitudeUnit, Indication, Specification, ToleranceType};

use super::CommandSpec;
use super::annotation::{attention, json, plane_now, plane_of, read_controls, references};
use crate::params::bad;
use crate::schema::annotation::{ChangeResult, ItemResult};
use crate::schema::annotation_texture::{TextureAddParams, TextureEditParams, TextureParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const ADD: &str = "annotation.texture.add";
const EDIT: &str = "annotation.texture.edit";
const DELETE: &str = "annotation.texture.delete";
const INSPECT: &str = "annotation.texture.inspect";

const ADD_CONTRACT: TypedContract<TextureAddParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<TextureEditParams> = TypedContract::new();
const TEXTURE_CONTRACT: TypedContract<TextureParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(ADD, "Add Model Surface Texture", crate::checked!("annotation.texture.add", add))
        .icon("drawing_surface_texture").contract(&ADD_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("plane: id; controls: {face: a face}; at: [x, y] the symbol's tip, mm on the plane; indication: {specification: {standard: \"iso_21920_1_2021\", lines: [{parameter: Ra|Rz|Rp|Rv|Rq|Rmax|Rt|Pt, tolerance: upper|lower, limit_um, acceptance: maximum|sixteen_percent|median}]} | {standard: \"asme_y14_36_2018\", unit: micrometre|microinch, lines: [{parameter: Ra|Rq|Rz|Rt|Rp|Rv, maximum, minimum?}]}, kind: any_process|removal_required|removal_prohibited, lay?, process?, all_round?}; dry_run? → the surface texture, its text, reference and status. Values stay in the unit given, whatever unit the design has. acceptance has no default. What the record can't hold (a filter, an areal parameter, another standard) is refused, never left out or replaced. One undo step."),
    CommandSpec::new(EDIT, "Edit Model Surface Texture", crate::checked!("annotation.texture.edit", edit))
        .icon("edit").contract(&EDIT_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("texture: id; set: {controls?, at?, indication? (the whole indication, as annotation.texture.add takes it)}; dry_run? → what changed. One undo step if changed."),
    CommandSpec::new(DELETE, "Delete Model Surface Texture", crate::checked!("annotation.texture.delete", delete))
        .icon("delete").doc_only().contract(&TEXTURE_CONTRACT).output(output_schema_for::<ChangeResult>)
        .params("texture: id → removed. One undo step."),
    CommandSpec::new(INSPECT, "Inspect Model Surface Texture", crate::checked!("annotation.texture.inspect", inspect))
        .icon("inspect").noundo().read_only().contract(&TEXTURE_CONTRACT).output(output_schema_for::<ItemResult>)
        .params("texture: id → the saved record, its text, the face it references by persistent name, its status (a lost or split face reads lost, and the texture is kept) and why it needs attention. Read-only."),
];

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let request: TextureAddParams = crate::schema::read(ADD, p)?;
    let plane = plane_of(s, request.plane, ADD)?;
    let controls = read_controls(s, &s.doc, &plane, &request.controls.0, ADD)?;
    let id = s.doc.next_item_id()?;
    let texture = ModelTexture { id, controls, at: request.at, indication: request.indication.0 };
    let mut probe = s.doc.annotations.clone();
    probe.plane_mut(plane.id).ok_or_else(|| bad(ADD, "the plane no longer exists"))?.textures.push(texture);
    probe.validate().map_err(|e| bad(ADD, e.to_string()))?;
    if request.dry_run {
        let mut reply = texture_reply(s, &probe, id)?;
        reply.dry_run = true;
        return json(reply);
    }
    s.doc_mut().allocate_id()?;
    s.doc_mut().annotations = probe;
    json(texture_reply(s, &s.doc.annotations, id)?)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let request: TextureEditParams = crate::schema::read(EDIT, p)?;
    let id = request.texture;
    let (plane, old) =
        s.doc.annotations.texture(id).map(|(p, t)| (p.clone(), t.clone())).ok_or_else(|| bad(EDIT, format!("no surface texture {id}")))?;
    let mut new = old.clone();
    if let Some(controls) = &request.set.controls {
        new.controls = read_controls(s, &s.doc, &plane, &controls.0, EDIT)?;
    }
    if let Some(at) = request.set.at {
        new.at = at;
    }
    if let Some(indication) = request.set.indication {
        new.indication = indication.0;
    }
    let changed: Vec<String> =
        [("controls", new.controls != old.controls), ("at", new.at != old.at), ("indication", new.indication != old.indication)]
            .into_iter()
            .filter(|(_, differs)| *differs)
            .map(|(field, _)| field.to_owned())
            .collect();
    let mut probe = s.doc.annotations.clone();
    if let Some(slot) = probe.plane_mut(plane.id).and_then(|p| p.textures.iter_mut().find(|t| t.id == id)) {
        *slot = new;
    }
    probe.validate().map_err(|e| bad(EDIT, e.to_string()))?;
    let reply = ChangeResult { id, changed: changed.clone(), needs_attention: Vec::new(), dry_run: request.dry_run };
    if !request.dry_run && !changed.is_empty() {
        s.doc_mut().annotations = probe;
    }
    json(reply)
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<TextureParams>(DELETE, p)?.texture;
    let plane = s.doc.annotations.texture(id).map(|(p, _)| p.id).ok_or_else(|| bad(DELETE, format!("no surface texture {id}")))?;
    if let Some(plane) = s.doc_mut().annotations.plane_mut(plane) {
        plane.textures.retain(|t| t.id != id);
    }
    json(ChangeResult { id, changed: vec!["removed".into()], needs_attention: Vec::new(), dry_run: false })
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::schema::read::<TextureParams>(INSPECT, p)?.texture;
    json(texture_reply(s, &s.doc.annotations, id)?)
}

pub(super) fn texture_reply(s: &Session, annotations: &Annotations, id: u64) -> Result<ItemResult> {
    let (plane, texture) = annotations.texture(id).ok_or_else(|| bad(INSPECT, format!("no surface texture {id}")))?;
    let now = LazyCell::new(|| plane_now(s, plane));
    let (status, attention) = attention(s, annotations, plane, || &now, &texture.controls, id);
    Ok(ItemResult {
        kind: "texture".into(),
        id: id.into(),
        plane: Some(plane.id),
        sketch: None,
        component: plane.component,
        record: json(texture)?,
        inspection: None,
        text: texture.indication.text().ok(),
        references: references(&texture.controls),
        status,
        attention,
        frames: Vec::new(),
        dry_run: false,
    })
}

/// A microinch in micrometres, exactly.
const MICROINCH_UM: f64 = 0.0254;

/// One limit an indication asks for.
struct Limit {
    parameter: &'static str,
    upper: bool,
    /// The value in micrometres: only to compare it with another's.
    um: f64,
    /// The rule for accepting measured values, where the standard's record has one.
    rule: Option<AcceptanceRule>,
    /// As the indication gives it: "at most 0.8 µm (maximum rule)".
    text: String,
}

impl Limit {
    /// Whether no surface keeps both, or they ask for different things of the same parameter: another
    /// value, or another acceptance rule, which one indication refuses for an upper and a lower limit
    /// too ([`Indication::validate`]).
    fn conflicts(&self, other: &Limit) -> bool {
        // Two values are one when they differ by no more than converting a unit rounds.
        let slack = 1e-9 * self.um.max(other.um);
        let values = if self.upper == other.upper {
            (self.um - other.um).abs() > slack
        } else {
            let (lower, upper) = if self.upper { (other.um, self.um) } else { (self.um, other.um) };
            lower > upper + slack
        };
        values || matches!((self.rule, other.rule), (Some(a), Some(b)) if a != b)
    }
}

/// The limits `indication` asks for, in the order of its lines.
fn limits(indication: &Indication) -> Vec<Limit> {
    let sense = |upper: bool| if upper { "at most" } else { "at least" };
    match &indication.specification {
        Specification::Iso21920_1_2021 { lines } => lines
            .iter()
            .map(|line| {
                let upper = line.tolerance == ToleranceType::Upper;
                let rule = match line.acceptance {
                    AcceptanceRule::Maximum => "maximum rule",
                    AcceptanceRule::SixteenPercent => "16% rule",
                    AcceptanceRule::Median => "median rule",
                };
                Limit {
                    parameter: line.parameter.name(),
                    upper,
                    um: line.limit_um,
                    rule: Some(line.acceptance),
                    text: format!("{} {} µm ({rule})", sense(upper), line.limit_um),
                }
            })
            .collect(),
        Specification::AsmeY14_36_2018 { unit, lines } => {
            let (scale, name) = match unit {
                AmplitudeUnit::Micrometre => (1.0, "µm"),
                AmplitudeUnit::Microinch => (MICROINCH_UM, "µin"),
            };
            let limit = |parameter: &'static str, upper: bool, value: f64| Limit {
                parameter,
                upper,
                um: value * scale,
                rule: None,
                text: format!("{} {value} {name}", sense(upper)),
            };
            lines
                .iter()
                .flat_map(|line| {
                    let name = line.parameter.name();
                    std::iter::once(limit(name, true, line.maximum)).chain(line.minimum.map(|minimum| limit(name, false, minimum)))
                })
                .collect()
        }
    }
}

/// What a limit is on: a face of the model ([`solidcraft_doc::Document::found_face`]) and a parameter.
type LimitOn = ((Vec<u64>, usize, usize), &'static str);

/// The surface textures that ask of a parameter something else than an earlier one, in plane order,
/// on the same face of the model now does: by texture, why, once for each parameter, with the first
/// it contradicts. Each is read against all the earlier ones, so two that contradict each other are
/// found whatever a third one says. A texture whose face isn't found as one face is on none.
pub(super) fn conflicts(s: &Session) -> BTreeMap<u64, Vec<String>> {
    // The limits given on a face for a parameter, each with the first texture that gives it.
    let mut given: BTreeMap<LimitOn, Vec<(u64, Limit)>> = BTreeMap::new();
    let mut out: BTreeMap<u64, Vec<String>> = BTreeMap::new();
    for texture in s.doc.annotations.planes.iter().flat_map(|p| &p.textures) {
        let ModelControls::Face { face, .. } = &texture.controls else { continue };
        let Some(found) = s.doc.found_face(&s.model, face) else { continue };
        let mut told: Vec<&str> = Vec::new();
        for limit in limits(&texture.indication) {
            let earlier = given.entry((found.clone(), limit.parameter)).or_default();
            if !told.contains(&limit.parameter)
                && let Some((id, other)) = earlier.iter().find(|(id, other)| *id != texture.id && limit.conflicts(other))
            {
                told.push(limit.parameter);
                out.entry(texture.id)
                    .or_default()
                    .push(format!("it asks for {} {}, and surface texture {id} on the same face for {}", limit.parameter, limit.text, other.text));
            }
            // One given before contradicts the same ones.
            if !earlier.iter().any(|(_, other)| (other.upper, other.um, other.rule) == (limit.upper, limit.um, limit.rule)) {
                earlier.push((texture.id, limit));
            }
        }
    }
    out
}

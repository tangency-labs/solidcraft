//! A design's history as a command script (#886): `timeline.export_script` writes the steps
//! that rebuild the design (`solidcraft-cli eval` / `run` replay them), and `timeline.add`
//! appends one recorded feature, as the design file holds it, so every feature kind replays
//! exactly: same ids, names, parameter names and stored edge and face names. Trimming the
//! script after a step gives the design as it was at that step.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};
use solidcraft_doc::config::Column;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::text_params::{self, TextParam};
use solidcraft_doc::{Document, Feature, FeatureKind, Param, expr};

use super::CommandSpec;
use crate::params::{bad, str_};
use crate::schema::browser::{DESIGN_UNITS, DesignUnits};
use crate::schema::timeline_clipboard::{AddParams, AddResult, ExportScriptParams, ExportScriptResult, Script, ScriptAbout, ScriptStep};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD_CONTRACT: TypedContract<AddParams> = TypedContract::new();
const EXPORT_SCRIPT_CONTRACT: TypedContract<ExportScriptParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("timeline.add", "Add Recorded Feature", crate::checked!("timeline.add", add))
        .icon("new")
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<AddResult>)
        .params(
        "feature: a feature as the design file and timeline.inspect hold it ({type, name?, id?, …}; the name is kept even when another \
         feature has it, the id is kept and refused when another feature has it, so later steps can refer to them; design_units, which timeline.inspect gives, is the unit its arithmetic \
         without one was typed in: 1/4 from a design in inches stays 1/4 in here); params?: [{name, expression, unit?, comment?}] (the model parameters its sketch \
         dimensions use); format?: the design format the feature is written in (solidcraft/N, default this build's; the format steps \
         from it run on the feature as they run on a design of that format as it opens; a replayed script gives each step its \
         about.format; a newer format is read as this build's); format_pending?: [names] (the pending changes that format has, \
         as a design file's format_pending; only with format); the feature goes at the marker → feature, name, error, warning",
    ),
    CommandSpec::new("timeline.export_script", "Export Command Script", crate::checked!("timeline.export_script", export_script))
        .icon("export")
        .noundo()
        .doc_only()
        .contract(&EXPORT_SCRIPT_CONTRACT)
        .output(output_schema_for::<ExportScriptResult>)
        .params(
        "path?: write the script to this file → script: {commands: [...]} that rebuilds the design (solidcraft-cli eval/run), \
         steps, path (as given), absolute_path (with path: the file written as an absolute path, left out when it can't be worked out), bytes (with path: the size of the file written), omitted: what the script leaves out (appearances, folders, views, configurations a replay cannot rebuild, print-face assignments, cable routes). \
         Components, their placements and joints are exported. Refused as not supported yet: nested components or a nested \
         occurrence path; bodies moved between components; a Cable body; a model parameter outside a sketch dimension; a timeline reordered \
         relative to creation order in a design with components or placements; an occurrence the replay would name differently; \
         a component whose first placement is missing or another's; a joint made as an assembly constraint; a joint whose snap \
         the export cannot express; a motion link on a joint the design does not keep; a gear, rack-and-pinion, screw or cam \
         coupling; a standard part whose builder output was changed or cannot be rebuilt from its library entry, or whose rebuilt \
         features would not keep their ids; a linked design whose import feature is suppressed, missing or changed, or would not keep its id; a reference to an item the \
         design does not have. Also listed in omitted, having no step: identification colours, drawings, notes, design notes, model annotations, welds, \
         weld standard and symbol appearance, bodies excluded from mass, masses given to bodies, component mass overrides, joint dynamics, \
         BOM types of placed parts, saved BOM item numbers, intended contacts, links from mirrored parts to their sources, \
         named selections, spur gear settings, collision shapes, material contact properties, body visual styles, edge display of bodies, construction plane sizes, \
         the design's Front and Top, plugin data, render settings, bend notes, plugin screens, the materials imported files gave their bodies",
    ),
];

/// Most model parameters one `timeline.add` step may bring (a sketch's dimensions).
const MAX_STEP_PARAMS: usize = solidcraft_sketch::MAX_CONSTRAINTS;

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.add";
    let raw = p
        .get("feature")
        .and_then(Value::as_object)
        .ok_or_else(|| bad(cmd, "`feature` must be a feature object, as a design file or timeline.inspect has it"))?;
    // A `timeline.inspect` result holds the feature's fields under `definition`. A Form holds its
    // cage in a field of its own named `definition`, beside its other fields, as the design file and
    // the exported script have it (#24962). Unwrapping that field loses the cage, so a feature that
    // is refused unwrapped is read again as written, and kept when its kind holds the `definition`.
    let format = recorded_format(cmd, p)?;
    let params = step_params(cmd, p.get("params"))?;
    let units = match raw.get("design_units") {
        None | Some(Value::Null) => None,
        Some(Value::String(u)) if DESIGN_UNITS.contains(&u.as_str()) => Some(u.clone()),
        Some(other) => return Err(bad(cmd, format!("`feature.design_units` {}", DesignUnits::refusal(other)))),
    };
    let read = |format: &RecordedFormat| -> Result<Option<(Recorded, Map<String, Value>)>> {
        let unwrapped = step_feature(raw, true, &s.doc, format);
        match recorded_feature(cmd, &unwrapped, format, &params) {
            Ok(f) => Ok(f.map(|f| (f, unwrapped))),
            Err(e) => {
                let verbatim = step_feature(raw, false, &s.doc, format);
                match recorded_feature(cmd, &verbatim, format, &params) {
                    Ok(Some(f))
                        if raw.contains_key("definition") && serde_json::to_value(&f.feature).is_ok_and(|v| v.get("definition").is_some()) =>
                    {
                        Ok(Some((f, verbatim)))
                    }
                    _ => Err(e),
                }
            }
        }
    };
    // A step whose format's steps leave a name they could not resolve is read as this build's
    // format, as every step was before #34235 (`recorded_feature`).
    let read = match read(&format)? {
        Some(read) => read,
        None => read(&RecordedFormat::current())?.ok_or_else(|| bad(cmd, "invalid feature"))?,
    };
    let (Recorded { mut feature, params, dropped }, step_raw) = read;
    capture_pick_names(s, &step_raw, &mut feature);
    let id = s.doc_mut().insert_feature(feature, params)?;
    // A length typed as arithmetic without a unit (`1/4`, `w+1`) keeps the size it had in a design
    // with other units, as a pasted feature's does (#43131). Its parameters are this design's.
    let mut other_size = None;
    if let Some(units) = units.filter(|units| *units != s.doc.units) {
        let values = s.doc.param_values().0;
        let added = s.doc_mut().feature_mut(id);
        let left = added.map(|added| super::clipboard_foreign::keep_foreign_units(&mut added.kind, &units, &values)).unwrap_or_default();
        if !left.is_empty() {
            let left = left.iter().map(|e| format!("`{e}`")).collect::<Vec<_>>().join(", ");
            other_size = Some(format!(
                "{left} was typed in a design whose unit is {units}, and is read in {} here, so the size may differ: give its numbers a unit",
                s.doc.units
            ));
        }
    }
    s.refresh();
    let name = s.doc.feature(id).map(|f| f.name.clone()).unwrap_or_default();
    let r = s.model.result(id);
    let said: Vec<String> = dropped.into_iter().chain(other_size).chain(r.and_then(|r| r.warning.clone())).collect();
    let reply = AddResult {
        feature: id,
        name,
        error: r.and_then(|r| r.error.clone()),
        warning: (!said.is_empty()).then(|| said.join("; ")),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// A `timeline.add` step's feature, with what `timeline.inspect` reports beside it dropped, its type
/// as the design file names it, and legacy name references resolved. With `unwrap`, the fields of
/// a `definition` object join the feature's own; a field the feature already has keeps its value.
fn step_feature(raw: &Map<String, Value>, unwrap: bool, doc: &Document, format: &RecordedFormat) -> Map<String, Value> {
    let mut raw = raw.clone();
    if unwrap && let Some(Value::Object(def)) = raw.remove("definition") {
        for (k, v) in def {
            raw.entry(k).or_insert(v);
        }
    }
    for meta in ["omitted", "inputs", "error", "warning", "boolean_diagnostics", "rolled_back", "type_name", "design_units"] {
        raw.remove(meta);
    }
    if let Some(kind_str) = raw.get("type").and_then(Value::as_str)
        && let Some(canonical) = FeatureKind::type_name_to_kind_key(kind_str)
    {
        raw.insert("type".into(), json!(canonical));
    }
    resolve_legacy_names(&mut raw, doc);
    // A step whose format gets `v85/extrude-reference-points-name-no-face.rs` as it is read
    // (`recorded_feature`) has the names taken out there, once; this stands in for it where that
    // step doesn't run, by the step's format and `format_pending` both.
    if !format.runs(REFERENCE_POINTS_NAME_NO_FACE) {
        drop_legacy_reference_point_names(&mut raw);
    }
    raw
}

/// An extrude step recorded before the point stored with a To or From construction plane or
/// point stopped naming a face (#8527) holds a name for each set pick. Its reference points'
/// names are taken out, exactly the way opening a saved design migrates them
/// (`format::pending::extrude_reference_points_name_no_face`), so the names left still belong
/// to their picks. A step this build records holds fewer names and is kept as it is.
fn drop_legacy_reference_point_names(raw: &mut Map<String, Value>) {
    if !matches!(raw.get("type").and_then(Value::as_str), Some("extrude" | "surface_extrude")) {
        return;
    }
    let Some(extent) = raw.get("extent") else { return };
    let has = |key: &str| extent.get(key).is_some_and(|x| !x.is_null());
    let (to, from, to2) = (has("to"), has("from"), has("to2"));
    // The slots of the face names, in their order: To, then From.
    let mut gone = Vec::new();
    if to && has("to_ref") {
        gone.push(0);
    }
    if from && has("from_ref") {
        gone.push(usize::from(to));
    }
    let picks = usize::from(to) + usize::from(from) + usize::from(to2);
    let Some(Value::Array(names)) = raw.get_mut("face_names") else { return };
    if gone.is_empty() || names.len() != picks {
        return;
    }
    for i in gone.into_iter().rev() {
        names.remove(i);
    }
}

/// timeline.add keeps accepting legacy name-keyed pattern and mirror seeds and construction
/// plane names (#1134): a script recorded before these references were keyed by id resolves
/// them against the design as it stands, exactly the way opening a saved design migrates them
/// (`format::pending::feature_id_refs`) — a name that finds no feature keeps id 0, which
/// dangles at evaluation with the same warning or error it always gave.
fn resolve_legacy_names(raw: &mut Map<String, Value>, doc: &Document) {
    let kind = raw.get("type").and_then(Value::as_str).unwrap_or("").to_string();
    // A pattern's or mirror's seeds: each name becomes the feature's id.
    if matches!(kind.as_str(), "pattern" | "mirror")
        && let Some(Value::Array(seeds)) = raw.get_mut("features")
    {
        for seed in seeds.iter_mut() {
            if let Value::String(name) = seed {
                let name = name.clone();
                *seed = json!(doc.seed_feature(&name).map(|f| f.id).unwrap_or(0));
            }
        }
    }
    // Construction plane references, everywhere but a revolve's axis: an
    // `AxisRef::Construction` has the same shape but names a construction axis, which is
    // still keyed by name.
    let skip_axis = matches!(kind.as_str(), "revolve" | "surface_revolve");
    for (key, v) in raw.iter_mut() {
        if !(skip_axis && key == "axis") {
            resolve_plane_refs(v, doc);
        }
    }
}

/// Rewrite every `{"type": "construction", "name": …}` plane reference in `v` to carry the
/// feature's id, resolved by `Document::find_feature`; nothing is id 0.
fn resolve_plane_refs(v: &mut Value, doc: &Document) {
    match v {
        Value::Object(o) => {
            if o.get("type").and_then(Value::as_str) == Some("construction") {
                if let Some(name) = o.get("name").and_then(Value::as_str) {
                    let name = name.to_string();
                    let id = doc.find_feature(&name).map(|f| f.id).unwrap_or(0);
                    o.remove("name");
                    o.insert("feature".into(), json!(id));
                }
                return;
            }
            for (_, x) in o.iter_mut() {
                resolve_plane_refs(x, doc);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| resolve_plane_refs(x, doc)),
        _ => {}
    }
}

/// The format change that takes the names of extrude reference points out
/// (`format/v85/extrude-reference-points-name-no-face.rs`), which
/// [`drop_legacy_reference_point_names`] does for a step that doesn't run it.
const REFERENCE_POINTS_NAME_NO_FACE: &str = "extrude-reference-points-name-no-face";

/// The design format a `timeline.add` step's feature is written in (#34235): the header of the
/// one-feature design [`recorded_feature`] reads it through.
struct RecordedFormat {
    /// `format`, and `format_pending` when the step gave one, as a design file holds them.
    header: Map<String, Value>,
    /// Whether reading a design with this header runs format steps (`Family::needs_upgrade`).
    upgrades: bool,
    /// The format number the header says, this build's when the step says none or a newer one.
    version: u32,
    /// The changes of that format the step says it has (`format_pending`).
    applied: Option<Vec<String>>,
}

impl RecordedFormat {
    /// This build's format: what a step that says none is read as.
    fn current() -> Self {
        use solidcraft_doc::format::{FORMAT, format_string};
        RecordedFormat {
            header: Map::from_iter([("format".to_string(), json!(format_string(FORMAT)))]),
            upgrades: false,
            version: FORMAT,
            applied: None,
        }
    }

    /// Whether reading a design with this header runs the step of the format change `name`
    /// (`Family::runs_change`).
    fn runs(&self, name: &str) -> bool {
        solidcraft_doc::format::DESIGN.runs_change(self.version, self.applied.as_deref(), name)
    }
}

/// A `timeline.add` step as [`recorded_feature`] reads it.
struct Recorded {
    feature: Feature,
    /// The model parameters the step brings.
    params: Vec<Param>,
    /// What to say of the feature's sizes that were dropped.
    dropped: Option<String>,
}

/// The step's `format` and `format_pending`, read by the design reader's own
/// [`Family::take_version`](solidcraft_doc::format::Family): a refusal names what is wrong with
/// them as it would in a design file. A format this build has no steps for because a newer build
/// wrote it ([`Family::newer`](solidcraft_doc::format::Family)) is read as this build's own:
/// `upgrade` runs nothing for it either way, and reading it as a newer design would keep a
/// feature this build can't read as a placeholder that fails later, where the step is refused
/// now, as it always was.
fn recorded_format(cmd: &str, p: &Value) -> Result<RecordedFormat> {
    use solidcraft_doc::format::DESIGN;
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let Some(format) = given("format") else {
        if given("format_pending").is_some() {
            return Err(bad(cmd, "`format_pending` needs the `format` it belongs to"));
        }
        return Ok(RecordedFormat::current());
    };
    let mut header = Map::from_iter([("format".to_string(), format.clone())]);
    if let Some(pending) = given("format_pending") {
        header.insert("format_pending".into(), pending.clone());
    }
    let mut said = Value::Object(header.clone());
    let (version, applied) = DESIGN
        .take_version(&mut said)
        .map_err(|e| bad(cmd, format!("`format` and `format_pending` must name a design format as a design file does: {e}")))?;
    if DESIGN.newer(version, applied.as_deref()).is_some() {
        return Ok(RecordedFormat::current());
    }
    let upgrades = DESIGN.needs_upgrade(version, applied.as_deref());
    Ok(RecordedFormat { header, upgrades, version, applied })
}

/// The feature, through the checks a design file gets when it opens (numbers, sketch sizes, 3D
/// curves, face attachments…), so a script step can hold nothing a design could not. The design
/// says the step's `format`: a feature recorded at an older one gets the steps a design of that
/// format gets as it opens (`DESIGN.upgrade`), so it keeps the result it was recorded with. The
/// model parameters the step brings (`params`) are that design's then, and come back as the
/// steps left them, so a parameter a step renames is renamed where the feature uses it too.
/// `None` when the steps leave a name they could not resolve: see below.
///
/// A feature as a design file has it says what its sizes were saved with
/// ([`solidcraft_doc::SavedWith`]), which is settled here, as nobody sees the load warnings of the
/// one-feature design below.
fn recorded_feature(cmd: &str, raw: &Map<String, Value>, format: &RecordedFormat, params: &[Param]) -> Result<Option<Recorded>> {
    let mut raw = raw.clone();
    let saved_with: Option<solidcraft_doc::SavedWith> = match raw.remove("distances_saved_with") {
        None => None,
        Some(note) => serde_json::from_value(note).map_err(|e| bad(cmd, format!("invalid feature: `distances_saved_with`: {e}")))?,
    };
    // A hand-written step may leave out the id and the name: they are then given new ones.
    raw.entry("id").or_insert(json!(0));
    raw.entry("name").or_insert(json!(""));
    // Opening fills in missing input names with the next free `dN` of the one-feature design
    // below; the real design names them instead (`Document::insert_feature`).
    let inputs = match raw.get("param_names") {
        None => Vec::new(),
        Some(Value::Array(a)) if a.len() <= 1000 => {
            a.iter().map(|n| n.as_str().map(str::to_string)).collect::<Option<Vec<_>>>().ok_or_else(|| bad(cmd, "`param_names` must be names"))?
        }
        Some(_) => return Err(bad(cmd, "`param_names` must be a list of names")),
    };
    // Only an upgrade reads them: a step at this build's format keeps its parameters as it gave them.
    let brought = if format.upgrades { serde_json::to_value(params).map_err(|e| bad(cmd, e.to_string()))? } else { json!([]) };
    let mut design = format.header.clone();
    design.extend([("name".into(), json!("")), ("params".into(), brought), ("features".into(), json!([Value::Object(raw)]))]);
    let design = Value::Object(design);
    let mut d = Document::from_json(&design.to_string()).map_err(|e| bad(cmd, format!("invalid feature: {e}")))?;
    // A name an older format kept where this one keeps a feature id (`v85/construction-refs-by-id.rs`)
    // resolves against the design being read. This one-feature design has no other feature, so
    // the step gives the name an id no feature here has, which a feature of the replayed design may
    // have. The caller reads such a step as it always did instead.
    if !d.deleted_feature_names.is_empty() {
        return Ok(None);
    }
    let mut f = d.features.pop().ok_or_else(|| bad(cmd, "invalid feature"))?;
    // An input the step names keeps the name the steps gave it; one it leaves unnamed is named
    // by the real design.
    f.param_names = inputs
        .into_iter()
        .zip(f.param_names.into_iter().map(Some).chain(std::iter::repeat(None)))
        .map(|(given, read)| match read {
            Some(read) if !given.is_empty() => read,
            _ => given,
        })
        .collect();
    let params = if format.upgrades { std::mem::take(&mut d.params) } else { params.to_vec() };
    let dropped = saved_with.and_then(|saved_with| solidcraft_doc::settle_recorded(&mut f, saved_with));
    Ok(Some(Recorded { feature: f, params, dropped }))
}

fn has_edge_picks(kind: &FeatureKind) -> bool {
    match kind {
        FeatureKind::Fillet { edges, .. }
        | FeatureKind::Chamfer { edges, .. }
        | FeatureKind::Dogbone { edges, .. }
        | FeatureKind::SheetHem { edges, .. } => !edges.is_empty(),
        FeatureKind::SheetFlange { edges, .. } => !edges.is_empty(),
        FeatureKind::SheetPath { .. } => true,
        kind if kind.edge_path().is_some() => true,
        FeatureKind::Hole { references, .. } | FeatureKind::Cylinder { references, .. } | FeatureKind::Cone { references, .. } => {
            !references.is_empty()
        }
        FeatureKind::SheetConvert { bends, .. } | FeatureKind::SheetSurfaceConvert { bends, .. } | FeatureKind::SheetRecognize { bends, .. } => {
            !bends.is_empty()
        }
        _ => false,
    }
}

/// Capture persistent face and edge names from the current model state when a `timeline.add`
/// definition omits them (`timeline.inspect` strips `face_names`/`edge_names`/`edge_refs` as
/// non-editable metadata, and hand-written definitions supply only coordinates; #28744).
/// Any `face_names`, `edge_names`, or `edge_refs` explicitly present in the recorded step (and
/// `plain_face_names: true`) are kept verbatim so exported scripts replay unchanged.
fn capture_pick_names(s: &mut Session, step_raw: &Map<String, Value>, f: &mut Feature) {
    let need_edge_names = !step_raw.contains_key("edge_names") && f.edge_names.is_empty();
    let need_edge_refs = need_edge_names && !step_raw.contains_key("edge_refs") && f.edge_refs.is_empty();
    let is_law_fillet = matches!(
        &f.kind,
        FeatureKind::Fillet { style: solidcraft_doc::FilletStyle::Variable { .. } | solidcraft_doc::FilletStyle::Spline { .. }, .. }
    );
    let need_fillet_start_names = is_law_fillet && !step_raw.contains_key("fillet_start_names") && f.fillet_start_names.is_empty();
    let need_face_names = !step_raw.contains_key("face_names") && !f.plain_face_names && f.face_names.is_empty() && !f.kind.face_points().is_empty();
    let has_edge_picks = has_edge_picks(&f.kind);
    if !need_face_names && !need_fillet_start_names && !(has_edge_picks && (need_edge_names || need_edge_refs)) {
        return;
    }
    s.flush_deferred_edits();
    let st = s.model.state();
    if has_edge_picks {
        match &f.kind {
            FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } | FeatureKind::Dogbone { edges, body, .. } => {
                if need_edge_refs {
                    let refs = solidcraft_doc::edge_refs(&st, body, &solidcraft_doc::plain(edges));
                    if !refs.is_empty() {
                        f.edge_refs = refs;
                    }
                }
                if need_edge_names {
                    let names = solidcraft_doc::edge_names_for(&st, body, &solidcraft_doc::plain(edges));
                    if names.iter().any(|n| !n.is_empty()) {
                        f.edge_names = names;
                    }
                }
            }
            kind if need_edge_names && kind.edge_path().is_some() => {
                let names = solidcraft_doc::edge_path_names(&s.doc, &st, f.component, kind);
                if !names.is_empty() {
                    f.edge_names = names;
                }
            }
            FeatureKind::SheetFlange { edges, body, .. } if need_edge_names => {
                let points: Vec<_> = edges.iter().map(|e| e.point).collect();
                let names = solidcraft_doc::sheet::sheet_edge_names_for(&s.doc, &st, body, f.component, &solidcraft_doc::plain(&points));
                if names.iter().any(|n| !n.is_empty()) {
                    f.edge_names = names;
                }
            }
            FeatureKind::SheetHem { edges, body, .. } if need_edge_names => {
                let names = solidcraft_doc::sheet::sheet_edge_names_for(&s.doc, &st, body, f.component, &solidcraft_doc::plain(edges));
                if names.iter().any(|n| !n.is_empty()) {
                    f.edge_names = names;
                }
            }
            FeatureKind::SheetPath { edge, body, .. } if need_edge_names => {
                let names = solidcraft_doc::sheet::sheet_edge_names_for(&s.doc, &st, body, f.component, std::slice::from_ref(&edge.0));
                if names.iter().any(|n| !n.is_empty()) {
                    f.edge_names = names;
                }
            }
            FeatureKind::Hole { position, references, .. } if need_edge_names => {
                let edges: Vec<_> = references.iter().map(|r| r.edge.0).collect();
                let names = solidcraft_doc::hole_reference::reference_edge_names(&st, position.0, &edges);
                if names.iter().any(|n| !n.is_empty()) {
                    f.edge_names = names;
                }
            }
            FeatureKind::Cylinder { base, references, .. } | FeatureKind::Cone { base, references, .. } if need_edge_names => {
                let names = solidcraft_doc::hole_reference::cylinder_edge_names(&st, base, references);
                if names.iter().any(|n| !n.is_empty()) {
                    f.edge_names = names;
                }
            }
            FeatureKind::SheetConvert { body, bends, .. }
            | FeatureKind::SheetSurfaceConvert { body, bends, .. }
            | FeatureKind::SheetRecognize { body, bends, .. }
                if need_edge_names =>
            {
                let names = solidcraft_doc::sheet::bend_edge_names(&st, body, &solidcraft_doc::plain(bends));
                if names.iter().any(|n| !n.is_empty()) {
                    f.edge_names = names;
                }
            }
            _ => {}
        }
    }
    if need_face_names {
        let names = match &f.kind {
            FeatureKind::Hole { from_position: true, .. } | FeatureKind::Hole { position_in_component: true, .. } => None,
            FeatureKind::Hole { .. } => solidcraft_doc::face_point_names(&s.doc, &st, &f.kind, f.component).ok().map(|all| {
                if f.participants.is_empty() || f.participants.iter().any(|b| b == "*") {
                    return all;
                }
                let mut scoped = solidcraft_doc::ModelState::default();
                scoped.bodies = st.bodies.iter().filter(|b| f.participants.contains(&b.name)).cloned().collect();
                match solidcraft_doc::face_point_names(&s.doc, &scoped, &f.kind, f.component) {
                    Ok(own) => own.into_iter().zip(all).map(|(own, any)| if own.is_empty() { any } else { own }).collect(),
                    Err(_) => all,
                }
            }),
            FeatureKind::Emboss { face: Some(face), .. } => st.body(&face.body).and_then(|body| {
                let frame = face.body_frame(&s.doc, body).ok()?;
                let inverse = solidcraft_doc::mat_inverse(&frame)?;
                let author_frame = solidcraft_doc::EmbossFace::component_frame(&s.doc, f.component, &face.author_path).ok()?;
                let at = solidcraft_doc::apply_point(&solidcraft_doc::mat_mul(&inverse, &author_frame), face.at.0);
                let mut scoped = solidcraft_doc::ModelState::default();
                scoped.bodies.push(body.clone());
                Some(solidcraft_doc::naming::face_names_at(&scoped, &[at]))
            }),
            _ => solidcraft_doc::face_point_names(&s.doc, &st, &f.kind, f.component).ok(),
        };
        if let Some(names) = names
            && names.iter().any(|n| !n.is_empty())
        {
            f.piece_face_names = solidcraft_doc::offset_face_names_one_piece(&st, &f.kind, &names);
            f.sheet_walls = solidcraft_doc::sheet_walls(&s.doc, &st, &f.kind, &names, f.component);
            f.face_names = names;
        }
    }
    if need_fillet_start_names {
        let names = solidcraft_doc::fillet_start_names_for_feature(&s.doc, &st, f);
        if names.iter().any(|n| !n.is_empty()) {
            f.fillet_start_names = names;
        }
    }
}

/// Give a replayed script's `timeline.add` step (command `id`, parameters `params`) the design
/// format its feature is written in: the script's `about.format` and `about.format_pending`, unless
/// the step names its own `format` or `format_pending` (#34235). An `about.format` that names no design format is
/// left out, as every script's `about` was before, so a script that replayed then still does.
pub(crate) fn recorded_step_params(script: &Value, id: &str, params: &mut Value) {
    let Some(about) = script.get("about") else { return };
    let Some(format) = about.get("format").filter(|f| f.as_str().and_then(solidcraft_doc::format::version_of).is_some_and(|v| v > 0)) else {
        return;
    };
    if super::find_command(id).is_none_or(|c| c.id != "timeline.add") {
        return;
    }
    let Some(p) = params.as_object_mut() else { return };
    if ["format", "format_pending"].iter().any(|k| p.get(*k).is_some_and(|f| !f.is_null())) {
        return;
    }
    // As for `about.format`: a list that is no list of names is left out, as `about` was before,
    // and so is one beside a format that isn't made of changes, where it means nothing.
    let version = format.as_str().and_then(solidcraft_doc::format::version_of).unwrap_or(0);
    let pending = about
        .get("format_pending")
        .and_then(Value::as_array)
        .filter(|a| a.iter().all(Value::is_string) && solidcraft_doc::format::DESIGN.has_changes(version));
    let Some(pending) = pending else {
        p.insert("format".into(), format.clone());
        return;
    };
    // A list naming a change this build doesn't have is a newer build's, and such a step is read
    // as this build's own format (`recorded_format`): it is left without one, as before. Every
    // other name is a change this build has, given once, so what each step gets is as short as
    // this build's history, however long the script's list is.
    let mut names: Vec<String> = Vec::new();
    for name in pending.iter().filter_map(Value::as_str) {
        if names.iter().any(|n| n == name) {
            continue;
        }
        let name = [name.to_string()];
        if solidcraft_doc::format::DESIGN.newer(version, Some(&name)).is_some() {
            return;
        }
        names.extend(name);
    }
    p.insert("format".into(), format.clone());
    p.insert("format_pending".into(), json!(names));
}

/// The model parameters of a `timeline.add` step. The reader the command's contract uses too.
pub(crate) fn step_params(cmd: &str, v: Option<&Value>) -> Result<Vec<Param>> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let list = v.as_array().filter(|a| a.len() <= MAX_STEP_PARAMS).ok_or_else(|| bad(cmd, "`params` must be a list of parameters"))?;
    let text = |p: &Value, k: &str| match p.get(k) {
        None | Some(Value::Null) => Some(String::new()),
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Number(n)) if k == "expression" => n.as_f64().filter(|x| x.is_finite()).map(|x| x.to_string()),
        Some(_) => None,
    };
    let mut out = Vec::with_capacity(list.len());
    for p in list {
        let name = str_(p, "name").ok_or_else(|| bad(cmd, "each parameter needs a `name`"))?;
        let expr =
            text(p, "expression").filter(|e| !e.trim().is_empty()).ok_or_else(|| bad(cmd, format!("parameter `{name}` needs an `expression`")))?;
        let unit = text(p, "unit").ok_or_else(|| bad(cmd, format!("parameter `{name}`: `unit` must be text")))?;
        let comment = text(p, "comment").ok_or_else(|| bad(cmd, format!("parameter `{name}`: `comment` must be text")))?;
        out.push(Param { name: name.trim().to_string(), expr: expr.trim().to_string(), unit: unit.trim().to_string(), comment, model: true });
    }
    Ok(out)
}

fn export_script(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "timeline.export_script";
    let state = s.model.state();
    let (commands, omitted) = script_steps(&s.doc, &s.visibility.placement_orders, &|body| state.body(body).is_some(), s.path.as_deref())?;
    let steps = commands.len();
    let script = Script {
        about: ScriptAbout {
            design: s.doc.name.clone(),
            format: solidcraft_doc::format::format_string(solidcraft_doc::format::FORMAT),
            format_pending: solidcraft_doc::format::pending_names(),
            replay: "solidcraft-cli eval script.json (timeline.add steps need a build that reads this design format)".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        commands,
    };
    let path = str_(p, "path");
    let mut bytes = None;
    if let Some(path) = path {
        let text = serde_json::to_string_pretty(&script).map_err(|e| EngineError::Other(e.to_string()))?;
        solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        bytes = Some(text.len());
    } else if p.get("path").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`path` must be a file path"));
    }
    // `path` echoes the call, as it did before #18838 (#19248). `absolute_path` names the file in full:
    // a relative path resolves against this process's folder, which an agent talking to the
    // app over MCP can't see. It is left out where it can't be worked out: with no such folder
    // (browser storage), or when the folder's name isn't valid UTF-8. On Linux and macOS a ".."
    // stays in it: taking it out by the text alone names another file when the folder before it
    // is a link. Windows removes it, and resolves the path the same way when opening it.
    let absolute_path = path.and_then(|p| std::path::absolute(p).ok()).and_then(|a| a.to_str().map(str::to_string));
    let path = path.map(str::to_string);
    serde_json::to_value(ExportScriptResult { omitted, path, absolute_path, bytes, script, steps, param_warnings: Vec::new() })
        .map_err(|e| bad(cmd, e.to_string()))
}

/// A stored rule length that is a bare number is millimetres, but `sheet.manage_rules` and
/// `plastic.manage_rules` read a bare length in the design's unit. Writing the `mm` in keeps a
/// rule's size through a replay in an inch design, as the rule dialogs do (`length_input::stored`).
/// Unitless fields, angles and expressions stay as stored.
fn millimetre_lengths(p: &mut Value, fields: impl IntoIterator<Item = (&'static str, Kind)>) {
    let Some(o) = p.as_object_mut() else { return };
    for (name, kind) in fields {
        if kind == Kind::Length
            && let Some(Value::String(text)) = o.get_mut(name)
            && expr::is_bare_number(text)
        {
            *text = format!("{} mm", text.trim());
        }
    }
}

fn step(command: &str, params: Value) -> Value {
    serde_json::to_value(ScriptStep { command: command.to_string(), params }).unwrap_or_default()
}

fn not_supported(what: &str) -> EngineError {
    EngineError::Other(format!("not supported yet: a command script of a design with {what} (#886)"))
}

/// The steps that rebuild `doc` on an empty design, and what they leave out. `has_body` says
/// whether the design has a body of that name now, for the columns of the configuration table,
/// and `own` is the design's own file, for the paths of linked designs.
/// An open design keeps its Browser sort choices in the session until save.
pub(crate) fn script_steps(
    doc: &Document,
    live_orders: &solidcraft_doc::placement_order::Orders,
    has_body: &dyn Fn(&str) -> bool,
    own: Option<&str>,
) -> Result<(Vec<Value>, Vec<String>)> {
    if doc.components.iter().any(|c| c.parent != 0) {
        return Err(not_supported("nested components"));
    }
    if !doc.body_components.is_empty()
        || !doc.body_offsets.is_empty()
        || doc.features.iter().any(|f| matches!(f.kind, FeatureKind::BodyTransfer { .. }))
    {
        return Err(not_supported("bodies moved between components"));
    }
    let mut required_ns: BTreeSet<u64> = BTreeSet::new();
    let numbers = doc.params.iter().filter(|p| !p.model).map(|p| &p.name);
    for name in numbers.chain(doc.text_params.iter().map(|p| &p.name)) {
        let Some(mut gid) = doc.user_parameter_groups.membership(name) else { continue };
        while let Ok(g) = doc.user_parameter_groups.group(gid) {
            if !g.namespace || !required_ns.insert(g.id) {
                break;
            }
            let Some(parent) = g.parent else { break };
            gid = parent;
        }
    }
    timeline_steps(doc, live_orders, has_body, own, &required_ns, true)
}

// A new field must be reviewed here (#39404). "handled" includes fields used by
// the header, steps or refusal checks, even when only partly reproduced. "reported"
// has an omission check. "other" has no separate step or report.
macro_rules! script_fields {
    ($record:path,
        handled: [$($handled:ident),* $(,)?],
        reported: [$($reported:ident),* $(,)?],
        other: [$($other:ident),* $(,)?],
    ) => {
        const _: fn(&$record) = |record| {
            let $record { $($handled: _,)* $($reported: _,)* $($other: _,)* } = record;
        };
    };
}

script_fields! {
    Document,
    handled: [
        name, format, format_pending, units, certify_geometry, metadata, params, text_params, user_parameter_groups,
        features, marker, components, occurrences, assembly, sheet, plastic, parts, links, configs, favorites, param_comments,
        materials, user_materials, body_components, body_offsets,
    ],
    reported: [
        appearances, identification, canvases, point_clouds, print_faces, named_views, home_view, saved_sections, cable_routes,
        browser_groups, browser_order, placement_orders, timeline_groups, visibility, hidden_sketch_copies, drawings, notes, design_notes, annotations,
        welds, weld_execution_class, weld_standard, weld_symbol_look, named_selections, gears, collision_shapes, material_contacts,
        body_visual_styles,
        edgeless_bodies, triangle_edge_bodies, massless_bodies, body_masses, plane_extents, view_frame, plugin_data, render,
        bend_notes, plugin_screens, file_materials, measurements, placed_after,
    ],
    other: [
        // File, load, naming and allocation state.
        load_warnings, faces_renumbered, pieces_named_before, rounds_named_before, unstitch_names_unsettled, renamed_faces, pieces_never_asked, tangents_estimated, unsure_picks, threads_as_symbols, kept_faces, kept_pieces, joins_saved_as_one, body_name_log,
        param_name_log, remade_log, newer_file, container_generator, weld_touches, beads_rebuilt, kernel, kept_on_solidcore, runs_on, next_id, reserved_body_names, first_box_picks, deleted_feature_names,
        copied_bodies, body_origins, next_component_color_index, linked_bodies_left_out, plugin_data_omissions,
        // Additional weld and review records.
        weld_bodies, weld_sequence, weld_parts, weld_procedures, markup_images,
    ],
}
script_fields! {
    solidcraft_doc::joints::Assembly,
    handled: [joints, origins, links],
    reported: [contact_sets, contact_enabled, contact_all, intended_contacts, clash_review, studies, traces, exploded, item_numbers, mirrors],
    other: [
        // Grouped STEP imports and their clones contain nested components, which script export
        // refuses before collecting omissions.
        rigid_groups, poses,
    ],
}
script_fields! {
    solidcraft_doc::Component,
    handled: [id, name, parent, metadata, properties, name_split],
    reported: [identification_color, identification_color_index, physical_override],
    other: [history_hidden],
}
script_fields! {
    solidcraft_doc::Occurrence,
    handled: [id, component, parent, name, transform, grounded],
    reported: [bom_type],
    other: [base_transform, expressed_moves],
}
script_fields! {
    solidcraft_doc::joints::Joint,
    handled: [id, name, kind, a, b, values, limits, flip, offset, offset_xy, angle, suppressed, exprs, constraint, reverse],
    reported: [captured, dynamics],
    other: [base_values, base_exprs, starts_at, center_faces],
}

fn timeline_steps(
    doc: &Document,
    live_orders: &solidcraft_doc::placement_order::Orders,
    has_body: &dyn Fn(&str) -> bool,
    own: Option<&str>,
    required_ns: &BTreeSet<u64>,
    allow_aliases: bool,
) -> Result<(Vec<Value>, Vec<String>)> {
    // No step makes a saved route, so a Cable body would replay with no route to follow.
    if doc.features.iter().any(|f| matches!(f.kind, FeatureKind::CableBody { .. })) {
        return Err(not_supported("a Cable body (route.body)"));
    }
    let mut omitted = Vec::new();
    for (empty, what) in [
        (doc.appearances.is_empty(), "appearances (colours of bodies and faces)"),
        (doc.identification.is_empty(), "identification colours (appearance.identification_color)"),
        (doc.canvases.is_empty(), "canvases (reference images)"),
        (doc.point_clouds.is_empty(), "point clouds"),
        (doc.print_faces.is_empty(), "print-face assignments (body.print_face)"),
        (doc.named_views.is_empty(), "named views"),
        (doc.home_view.is_none(), "the Home view"),
        (doc.saved_sections.is_empty(), "saved section analyses"),
        (doc.cable_routes.is_empty(), "cable routes (route.create)"),
        (
            doc.browser_groups.is_empty() && doc.browser_order.is_empty() && doc.placement_orders.is_empty() && live_orders.is_empty(),
            "Browser folders and order",
        ),
        (doc.timeline_groups.is_empty(), "timeline folders"),
        (doc.placed_after.is_empty(), "which components stay in place when an earlier Capture Position entry is deleted"),
        (!doc.user_parameter_groups.groups().iter().any(|g| !required_ns.contains(&g.id)), "user parameter groups"),
        (doc.visibility.is_empty() && doc.hidden_sketch_copies.is_empty(), "hidden items and display opacity"),
        (doc.drawings.is_empty(), "drawings"),
        (doc.notes.is_empty(), "notes (note.add)"),
        (doc.design_notes.is_empty(), "design notes (design_notes.record)"),
        (doc.annotations.is_empty(), "model annotations"),
        (doc.welds.is_empty() && doc.weld_execution_class.is_none(), "welds"),
        (doc.weld_standard.is_none(), "weld standard (weld.standard)"),
        (doc.weld_symbol_look.is_none(), "weld symbol appearance (weld.symbol.look)"),
        (doc.massless_bodies.is_empty(), "bodies excluded from mass (body.mass)"),
        (doc.body_masses.is_empty(), "masses given to bodies (body.mass)"),
        (doc.components.iter().all(|c| c.physical_override.is_none()), "component mass overrides (component.physical_override)"),
        (doc.assembly.joints.iter().all(|j| j.dynamics.iter().all(Option::is_none)), "joint dynamics (joint.dynamics)"),
        (doc.occurrences.iter().all(|o| o.bom_type.is_none()), "BOM types of placed parts (occurrence.bom_type)"),
        (doc.assembly.item_numbers.is_empty(), "saved BOM item numbers (assembly.bom.item.set)"),
        (doc.assembly.intended_contacts.is_empty(), "intended contacts (assembly.intended_contact.add)"),
        (doc.assembly.clash_review.is_empty(), "clash decisions and the saved clash check (assembly.clash_review.set, .save_check)"),
        (doc.assembly.mirrors.is_empty(), "links from mirrored parts to their sources (component.mirror)"),
        (doc.named_selections.is_empty(), "named selections"),
        (doc.measurements.is_empty(), "kept measurements (measurement.add)"),
        (doc.gears.is_empty(), "spur gear settings (gear.edit)"),
        (doc.collision_shapes.is_empty(), "collision shapes"),
        (doc.material_contacts.is_empty(), "material contact properties (material.contact)"),
        (doc.body_visual_styles.is_empty(), "body visual styles (body.visual_style)"),
        (doc.edgeless_bodies.is_empty() && doc.triangle_edge_bodies.is_empty(), "edge display of bodies (body.edge_lines, body.triangle_edges)"),
        (doc.plane_extents.is_empty(), "construction plane sizes"),
        (doc.view_frame.is_none(), "the design's Front and Top"),
        (doc.plugin_data.is_empty(), "plugin data"),
        (doc.render.is_empty(), "render settings"),
        (doc.bend_notes.is_empty(), "bend notes (sheet.bend_notes.add)"),
        (doc.plugin_screens.is_empty(), "live-canvas plugin screens (plugin.screen)"),
        (doc.file_materials.is_empty(), "materials the imported files gave their bodies"),
    ] {
        if !empty {
            omitted.push(what.to_string());
        }
    }

    let mut out = Vec::new();
    if doc.units != "mm" {
        out.push(step("document.units", json!({"units": doc.units})));
    }
    if doc.certify_geometry {
        out.push(step("document.certify_geometry", json!({"on": true})));
    }
    // Design properties, in one step. Keys `document.metadata.set` would refuse (a well-known
    // key holding something other than text, a key another tool wrote outside the rules) are
    // listed as left out instead of failing the replay.
    let mut properties = solidcraft_doc::Metadata::default();
    let mut odd = Vec::new();
    for (key, value) in &doc.metadata.0 {
        if properties.set(solidcraft_doc::metadata::Owner::Design, key, value.clone()).is_err() {
            odd.push(key.as_str());
        }
    }
    if !properties.is_empty() {
        out.push(step("document.metadata.set", json!({"values": properties})));
    }
    if !odd.is_empty() {
        omitted.push(format!("design properties document.metadata.set can't set ({})", odd.join(", ")));
    }
    for rule in &doc.sheet.rules {
        let mut p = serde_json::to_value(rule).map_err(|e| EngineError::Other(e.to_string()))?;
        millimetre_lengths(&mut p, rule.fields().map(|(name, _, kind)| (name, kind)));
        if doc.sheet.active.as_deref() == Some(rule.name.as_str())
            && let Some(o) = p.as_object_mut()
        {
            o.insert("active".into(), json!(true));
        }
        out.push(step("sheet.manage_rules", p));
    }
    if let Some(active) = doc.sheet.active.as_deref().filter(|a| !doc.sheet.rules.iter().any(|r| r.name == *a)) {
        out.push(step("sheet.manage_rules", json!({"name": active, "active": true})));
    }
    for rule in &doc.plastic.rules {
        let mut p = serde_json::to_value(rule).map_err(|e| EngineError::Other(e.to_string()))?;
        millimetre_lengths(&mut p, rule.fields().map(|(name, _, kind)| (name, kind)));
        out.push(step("plastic.manage_rules", p));
    }
    if let Some(active) = &doc.plastic.active {
        out.push(step("plastic.manage_rules", json!({"name": active, "active": true})));
    }
    for m in &doc.user_materials {
        let mut p = json!({"name": m.name, "density_g_cm3": m.density});
        if let (Some(look), Some(o)) = (&m.appearance, p.as_object_mut()) {
            // A colour of its own carries the material's name; a look of the library goes by its
            // name, with the response it holds when that is not the library's. A look with a name
            // no library has (one a library file gave the material) goes as its colour and
            // response, under the material's name.
            let preset = (look.name != m.name).then(|| solidcraft_doc::appearance::library(&look.name)).flatten().filter(|l| l.color == look.color);
            match &preset {
                Some(_) => o.insert("appearance".into(), json!(look.name)),
                None => o.insert("color".into(), json!(look.color)),
            };
            if look.name != m.name && preset.is_none() {
                omitted.push(format!("look name `{}` of material `{}`", look.name, m.name));
            }
            o.insert("opacity".into(), json!(look.opacity));
            if preset.as_ref().map_or(look.pbr.is_some(), |l| l.pbr != look.pbr) {
                o.insert("pbr".into(), json!(look.pbr));
            }
        }
        if let (Some(card), Some(o)) = (&m.physical_card, p.as_object_mut()) {
            o.insert("physical_card".into(), serde_json::to_value(card).map_err(|e| EngineError::Other(e.to_string()))?);
        }
        out.push(step("material.create", p));
    }

    // ---- assembly: components, occurrences and features, in id order ----
    // One id counter numbers features, components, occurrences and joints, so
    // replaying every allocation-bearing step at its original id position
    // reproduces the design's ids exactly: features keep their own ids (and
    // the persistent names that embed them) and their component references
    // stay valid. Features whose timeline order differs from their id order
    // break the interleaving and are refused explicitly; joint ids travel
    // last and are referenced by name, so their position is free.
    // Each sketch brings the model parameters of its dimensions.
    let models: BTreeMap<&str, &Param> = doc.params.iter().filter(|p| p.model).map(|p| (p.name.as_str(), p)).collect();
    let mut owned: BTreeSet<&str> = BTreeSet::new();
    let mut brings: BTreeMap<u64, Vec<&Param>> = BTreeMap::new();
    for f in &doc.features {
        if let FeatureKind::Sketch { sketch, .. } = &f.kind {
            for name in sketch.dimension_params().into_iter().map(String::as_str) {
                if let Some(p) = models.get(name)
                    && owned.insert(name)
                {
                    brings.entry(f.id).or_default().push(p);
                }
            }
        }
    }
    if let Some(p) = models.keys().find(|n| !owned.contains(*n)) {
        return Err(not_supported(&format!("model parameter `{p}` outside a sketch dimension")));
    }

    // Standard parts rebuild themselves from their library entry at the
    // part's step: their generated features are skipped below and come back
    // with parts.insert, and their seat joints replay through the joint pass
    // like every other joint.
    let mut skipped: BTreeSet<u64> = BTreeSet::new();
    let mut part_built: BTreeMap<u64, usize> = BTreeMap::new();
    for (comp, part) in &doc.parts {
        let fresh = rebuilt_part(doc, *comp, part, &brings)?;
        for f in &fresh {
            skipped.insert(f.id);
        }
        part_built.insert(*comp, fresh.len());
    }

    // A linked design rebuilds its Import feature from the file at its step.
    for (comp, link) in &doc.links {
        let name = doc.components.iter().find(|c| c.id == *comp).map(|c| c.name.clone()).unwrap_or_default();
        match doc.features.iter().find(|f| f.id == link.feature) {
            Some(f) if f.component == *comp && matches!(f.kind, FeatureKind::Import { .. }) && !f.suppressed => {
                skipped.insert(link.feature);
            }
            Some(f) if f.suppressed => {
                return Err(not_supported(&format!("a linked design whose import feature is suppressed (`{name}`)")));
            }
            _ => {
                return Err(not_supported(&format!("a linked design whose import feature is missing or changed (`{name}`)")));
            }
        }
    }

    enum Event<'e> {
        Create(&'e solidcraft_doc::Component),
        Copy(&'e solidcraft_doc::Occurrence),
        Feature(&'e Feature),
    }
    let mut events: Vec<(u64, Event<'_>)> = Vec::new();
    // A stream that interleaves features with component, occurrence and
    // constructor steps is walked in id order, so a timeline reordered
    // relative to creation order breaks the interleaving and is refused. A
    // features-only stream keeps the timeline's own order.
    let interleaved = !doc.components.is_empty() || !doc.occurrences.is_empty();
    let mut last_feature_id = 0u64;
    for f in &doc.features {
        if interleaved && f.id < last_feature_id {
            return Err(not_supported("a timeline reordered relative to creation order"));
        }
        last_feature_id = f.id;
        if !skipped.contains(&f.id) {
            events.push((f.id, Event::Feature(f)));
        }
    }
    for c in &doc.components {
        events.push((c.id, Event::Create(c)));
    }
    for o in &doc.occurrences {
        if !doc.components.iter().any(|c| c.id == o.component && c.id.saturating_add(1) == o.id) {
            events.push((o.id, Event::Copy(o)));
        }
    }
    if interleaved {
        events.sort_by_key(|(id, _)| *id);
    }
    let mut sim_occ: Vec<(u64, String)> = Vec::new();

    let req_tree: Vec<&solidcraft_doc::UserParameterGroup> =
        doc.user_parameter_groups.tree()?.into_iter().filter(|(g, ..)| g.namespace && required_ns.contains(&g.id)).map(|(g, ..)| g).collect();
    let reserved_ids: BTreeSet<u64> =
        doc.features.iter().map(|f| f.id).chain(doc.components.iter().map(|c| c.id)).chain(doc.occurrences.iter().map(|o| o.id)).collect();
    let max_reserved = reserved_ids.iter().copied().max().unwrap_or(0);
    // Find the earliest event index whose feature (directly or through dependent user parameters)
    // requires each namespace, so every namespace and its parameters exist before any feature that
    // evaluates them while preserving recorded feature IDs.
    let mut dep_edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (user, dep) in doc.param_graph() {
        dep_edges.entry(user).or_default().push(dep);
    }
    for p in doc.text_params.iter().filter(|p| p.built) {
        dep_edges.entry(p.name.clone()).or_default().extend(text_params::references(&p.text));
    }
    let mut earliest_needed: BTreeMap<u64, usize> = BTreeMap::new();
    for (idx, (_, event)) in events.iter().enumerate() {
        let Event::Feature(f) = event else { continue };
        let mut queue: Vec<String> = vec![format!("Feature:{}", f.name)];
        for (_, expr, _) in f.kind.inputs() {
            queue.extend(expr::references(&expr));
        }
        for expr in f.kind.placement_exprs() {
            queue.extend(expr::references(expr));
        }
        if let Some(list) = brings.get(&f.id) {
            for p in list {
                queue.extend(expr::references(&p.expr));
            }
        }
        let mut visited: BTreeSet<String> = BTreeSet::new();
        while let Some(node) = queue.pop() {
            if !visited.insert(node.clone()) {
                continue;
            }
            if let Some(mut gid) = doc.user_parameter_groups.membership(&node) {
                while required_ns.contains(&gid) {
                    earliest_needed.entry(gid).and_modify(|e| *e = (*e).min(idx)).or_insert(idx);
                    match doc.user_parameter_groups.group(gid).ok().and_then(|g| g.parent) {
                        Some(parent) => gid = parent,
                        None => break,
                    }
                }
            }
            if let Some(next) = dep_edges.get(&node) {
                queue.extend(next.iter().cloned());
            }
        }
    }

    // A late namespace needed by an earlier sketch cannot consume a component's
    // implicit IDs (especially a part or link which must rebuild at its recorded ID).
    // Use ordinary parameter renames in this case only. The temporary flat keys let
    // the constructors run in their original slots, before the late group is emitted.
    if interleaved && allow_aliases {
        let mut late = BTreeSet::new();
        for g in &req_tree {
            if g.parent.is_some_and(|p| late.contains(&p))
                || earliest_needed.get(&g.id).and_then(|&idx| events.get(idx)).is_some_and(|(id, _)| *id < g.id)
            {
                late.insert(g.id);
            }
        }
        if !late.is_empty() {
            let mut staged = doc.clone();
            let mut restore = Vec::new();
            let numbers = doc.params.iter().filter(|p| !p.model).map(|p| &p.name);
            let names = numbers.chain(doc.text_params.iter().map(|p| &p.name));
            for name in names.filter(|n| doc.user_parameter_groups.membership(n).is_some_and(|id| late.contains(&id))) {
                let alias = staged.free_param_name(&format!("_p{}", restore.len()));
                staged.rename_param(name, &alias)?;
                restore.push(step("parameters.rename", json!({"name":alias,"new_name":name})));
            }
            let (mut steps, omissions) = timeline_steps(&staged, live_orders, has_body, own, required_ns, false)?;
            steps.extend(restore);
            return Ok((steps, omissions));
        }
    }

    // User parameters go in as soon as their required namespace and everything they refer to
    // exist, so each step sees the values the design has (parameters are global; the order only
    // has to let each one evaluate).
    let mut known: BTreeSet<String> = BTreeSet::new();
    let mut pending: Vec<&Param> = doc.params.iter().filter(|p| !p.model).collect();
    let mut texts: Vec<&TextParam> = doc.text_params.iter().collect();
    let ns_ready = |name: &str, namespace_ids: &BTreeMap<u64, u64>| {
        doc.user_parameter_groups.membership(name).filter(|gid| required_ns.contains(gid)).is_none_or(|gid| namespace_ids.contains_key(&gid))
    };
    let add = |name: &str, expression: &str, unit: &str, comment: &str| {
        let mut params = json!({"name": name, "expression": expression, "unit": unit});
        if let Some(o) = params.as_object_mut() {
            if !comment.is_empty() {
                o.insert("comment".into(), json!(comment));
            }
            if doc.favorites.contains(name) {
                o.insert("favorite".into(), json!(true));
            }
        }
        step("parameters.add", params)
    };
    let flush = |pending: &mut Vec<&Param>,
                 texts: &mut Vec<&TextParam>,
                 known: &mut BTreeSet<String>,
                 namespace_ids: &BTreeMap<u64, u64>,
                 out: &mut Vec<Value>| {
        while let Some(i) =
            pending.iter().position(|p| ns_ready(&p.name, namespace_ids) && expr::references(&p.expr).iter().all(|r| known.contains(r)))
        {
            let p = pending.remove(i);
            out.push(add(&p.name, &p.expr, &p.unit, &p.comment));
            known.insert(p.name.clone());
        }
        // Text parameters read numbers and each other, never the other way round.
        while let Some(i) = texts
            .iter()
            .position(|p| ns_ready(&p.name, namespace_ids) && (!p.built || text_params::references(&p.text).iter().all(|r| known.contains(r))))
        {
            let p = texts.remove(i);
            out.push(add(&p.name, &text_params::exported(&p.text, p.built), text_params::TEXT_UNIT, &p.comment));
            known.insert(p.name.clone());
        }
    };
    let mut sim_next = 1u64;
    let mut namespace_ids: BTreeMap<u64, u64> = BTreeMap::new();
    let mut used_ns_ids: BTreeSet<u64> = BTreeSet::new();
    let emit_namespace = |g: &solidcraft_doc::UserParameterGroup,
                          sim_next: &mut u64,
                          namespace_ids: &mut BTreeMap<u64, u64>,
                          used_ns_ids: &mut BTreeSet<u64>,
                          out: &mut Vec<Value>| {
        if namespace_ids.contains_key(&g.id) {
            return;
        }
        let parent = g.parent.and_then(|id| namespace_ids.get(&id).copied());
        let mut params = json!({"name": g.name, "namespace": true, "parent": parent});
        let replay_id = if interleaved && g.id >= *sim_next {
            // Preserve gaps and the next implicit constructor's counter position.
            if g.id != *sim_next {
                params["id"] = json!(g.id);
            }
            *sim_next = g.id.saturating_add(1);
            g.id
        } else if !reserved_ids.contains(sim_next) && !used_ns_ids.contains(sim_next) {
            let id = *sim_next;
            *sim_next = sim_next.saturating_add(1);
            id
        } else {
            let id = if !reserved_ids.contains(&g.id)
                && !used_ns_ids.contains(&g.id)
                && g.id >= *sim_next
                && g.id > 0
                && g.id <= solidcraft_doc::MAX_FEATURE_ID
            {
                g.id
            } else {
                let mut cand = (*sim_next).max(max_reserved.saturating_add(1));
                while reserved_ids.contains(&cand) || used_ns_ids.contains(&cand) {
                    cand = cand.saturating_add(1);
                }
                cand
            };
            if let Some(o) = params.as_object_mut() {
                o.insert("id".into(), json!(id));
            }
            *sim_next = (*sim_next).max(id.saturating_add(1));
            id
        };
        out.push(step("parameters.group.create", params));
        namespace_ids.insert(g.id, replay_id);
        used_ns_ids.insert(replay_id);
    };
    // The ids a replay gives the components and occurrences (deleted steps
    // leave gaps its allocator does not cross), and the identification colour
    // number its component creations hand out.
    let mut comp_map: BTreeMap<u64, u64> = BTreeMap::new();
    let mut occ_map: BTreeMap<u64, u64> = BTreeMap::new();
    let mut color_index = 0u64;
    for (idx, (event_id, event)) in events.iter().enumerate() {
        for g in &req_tree {
            if !namespace_ids.contains_key(&g.id)
                && (earliest_needed.get(&g.id).copied() == Some(idx) || g.id < *event_id)
                && g.parent.is_none_or(|p| namespace_ids.contains_key(&p))
            {
                emit_namespace(g, &mut sim_next, &mut namespace_ids, &mut used_ns_ids, &mut out);
            }
        }
        match event {
            Event::Feature(f) => {
                sim_next = sim_next.max(f.id.saturating_add(1));
                flush(&mut pending, &mut texts, &mut known, &namespace_ids, &mut out);
                // The feature keeps its id; its references follow the items to
                // the ids the replay gives them.
                let mut feature = serde_json::to_value(f).map_err(|e| EngineError::Other(e.to_string()))?;
                // Preserve explicitly empty saved pick lists so replaying a script exported from
                // an older design does not synthesize names that were absent in the original (#28744).
                if let Some(o) = feature.as_object_mut() {
                    if has_edge_picks(&f.kind) {
                        if f.edge_names.is_empty() {
                            o.insert("edge_names".into(), Value::Array(Vec::new()));
                        }
                        if f.edge_refs.is_empty() {
                            o.insert("edge_refs".into(), Value::Array(Vec::new()));
                        }
                    }
                    if matches!(
                        &f.kind,
                        FeatureKind::Fillet { style: solidcraft_doc::FilletStyle::Variable { .. } | solidcraft_doc::FilletStyle::Spline { .. }, .. }
                    ) && f.fillet_start_names.is_empty()
                    {
                        o.insert("fillet_start_names".into(), Value::Array(Vec::new()));
                    }
                    if !f.kind.face_points().is_empty() && !f.plain_face_names && f.face_names.is_empty() {
                        o.insert("face_names".into(), Value::Array(Vec::new()));
                    }
                }
                remap_replay_refs(&mut feature, &comp_map, &occ_map)?;
                let mut params = json!({"feature": feature});
                if let (Some(list), Some(o)) = (brings.get(&f.id), params.as_object_mut()) {
                    let list: Vec<Value> = list
                        .iter()
                        .map(|p| {
                            let mut v = json!({"name": p.name, "expression": p.expr, "unit": p.unit});
                            if let (false, Some(o)) = (p.comment.is_empty(), v.as_object_mut()) {
                                o.insert("comment".into(), json!(p.comment));
                            }
                            v
                        })
                        .collect();
                    o.insert("params".into(), Value::Array(list));
                    known.extend(brings.get(&f.id).into_iter().flatten().map(|p| p.name.clone()));
                }
                known.extend(f.param_names.iter().filter(|n| !n.is_empty()).cloned());
                out.push(step("timeline.add", params));
            }
            Event::Create(c) => {
                let name = replay_occurrence_name(doc, &sim_occ, c.id);
                sim_occ.push((c.id, name.clone()));
                // The first placement comes with the component, under the name
                // the naming rule gives it: a design that names it otherwise
                // (or has none) cannot come back the same.
                let first = doc.occurrences.iter().find(|o| o.id == c.id.saturating_add(1));
                match first {
                    Some(o) if o.component == c.id && o.name == name => {}
                    Some(o) if o.name != name => {
                        return Err(not_supported(&format!(
                            "an occurrence the replay would name differently (`{}` would become `{}`)",
                            o.name, name
                        )));
                    }
                    _ => return Err(not_supported(&format!("a component whose first placement is missing or another's (`{}`)", c.name))),
                }
                let predicted_color = solidcraft_doc::component_color::automatic_color(color_index);
                color_index = color_index.saturating_add(1);
                if doc.component_identification_color(c.id) != predicted_color {
                    omitted.push(format!("identification colour of `{}`", c.name));
                }
                if let Some(part) = doc.parts.get(&c.id) {
                    // A part rebuilds its features at the ids its own steps
                    // allocate, so the counter must sit at the component's id:
                    // steps that left gaps before the part would renumber what
                    // it rebuilds, and a hand-made numbering cannot be asked
                    // for. The builder's features are skipped above.
                    let built = part_built.get(&c.id).copied().unwrap_or(0);
                    if sim_next != c.id {
                        return Err(not_supported(&format!("a standard part whose rebuilt features would not keep their ids (`{}`)", c.name)));
                    }
                    let mut o = Map::new();
                    o.insert("family".into(), json!(part.family));
                    o.insert("size".into(), json!(part.size));
                    if let Some(length) = part.length {
                        o.insert("length".into(), json!(length));
                    }
                    o.insert("name".into(), json!(c.name));
                    if let Some(body) = part_body_name(doc, c.id) {
                        o.insert("body_name".into(), json!(body));
                    }
                    out.push(step("parts.insert", Value::Object(o)));
                    comp_map.insert(c.id, c.id);
                    occ_map.insert(c.id.saturating_add(1), c.id.saturating_add(1));
                    sim_next = c.id.saturating_add(2 + built as u64);
                    // The builder names its inputs again at replay: a user
                    // parameter that refers to one flushes after the part.
                    for f in doc.features.iter().filter(|f| f.id > c.id.saturating_add(1) && f.id <= c.id.saturating_add(1 + built as u64)) {
                        known.extend(f.param_names.iter().filter(|n| !n.is_empty()).cloned());
                    }
                } else if let Some(link) = doc.links.get(&c.id) {
                    // A linked design comes in through its own constructor,
                    // which reads the file again and rebuilds the Import
                    // feature at the id its steps allocate. The file is named
                    // as the replay resolves it: against its own folder, not
                    // wherever the replay happens to run.
                    if sim_next != c.id || link.feature != c.id.saturating_add(2) {
                        return Err(not_supported(&format!("a linked design whose rebuilt feature would not keep its id (`{}`)", c.name)));
                    }
                    let file = super::design_link::absolute(&super::design_link::resolve(own, &link.path));
                    let mut o = Map::new();
                    o.insert("path".into(), json!(file.to_string_lossy()));
                    o.insert("name".into(), json!(c.name));
                    if let Some(row) = link.configuration {
                        o.insert("configuration".into(), json!(row));
                        // So the replay refuses a file whose row of that id was replaced.
                        o.insert("configuration_identity".into(), json!(link.configuration_identity));
                    }
                    // One command sets at most 64 parameters; merged edits can leave a link more.
                    let values: Vec<(&String, &String)> = link.parameters.iter().collect();
                    let mut chunks = values.chunks(64).map(|chunk| chunk.iter().copied().collect::<std::collections::BTreeMap<_, _>>());
                    if let Some(first) = chunks.next() {
                        o.insert("parameters".into(), json!(first));
                    }
                    out.push(step("component.insert_design", Value::Object(o)));
                    for more in chunks {
                        out.push(step("component.set_link_parameters", json!({"component": c.id, "parameters": more, "merge": true})));
                    }
                    comp_map.insert(c.id, c.id);
                    occ_map.insert(c.id.saturating_add(1), c.id.saturating_add(1));
                    sim_next = c.id.saturating_add(3);
                    omitted.push(format!("linked design `{}`: the file `{}` must be present at replay", c.name, file.to_string_lossy()));
                    if let Some(f) = doc.features.iter().find(|f| f.id == link.feature) {
                        known.extend(f.param_names.iter().filter(|n| !n.is_empty()).cloned());
                    }
                } else {
                    let mut params = json!({"name": c.name, "grounded": false, "activate": false});
                    if let Some(o) = params.as_object_mut()
                        && c.parent != 0
                    {
                        let parent = doc.components.iter().find(|p| p.id == c.parent).map(|p| p.name.clone()).unwrap_or_default();
                        o.insert("parent".into(), json!(parent));
                    }
                    out.push(step("component.create", params));
                    comp_map.insert(c.id, sim_next);
                    occ_map.insert(c.id.saturating_add(1), sim_next.saturating_add(1));
                    sim_next = sim_next.saturating_add(2);
                }
                place_occurrence(doc, c.id.saturating_add(1), &name, &mut out);
                let (metadata, odd) = component_metadata_step(c)?;
                if let Some(mut step) = metadata {
                    // A name two components share names neither: the replay's id does (#30666).
                    if doc.components.iter().filter(|other| other.name == c.name).count() > 1
                        && let Some(id) = comp_map.get(&c.id)
                        && let Some(target) = step.pointer_mut("/params/component")
                    {
                        *target = json!(id);
                    }
                    out.push(step);
                }
                if !odd.is_empty() {
                    omitted.push(format!("part properties of `{}` component.metadata.set can't set ({})", c.name, odd.join(", ")));
                }
            }
            Event::Copy(o) => {
                let name = replay_occurrence_name(doc, &sim_occ, o.component);
                sim_occ.push((o.component, name.clone()));
                if o.name != name {
                    return Err(not_supported(&format!("an occurrence the replay would name differently (`{}` would become `{}`)", o.name, name)));
                }
                occ_map.insert(o.id, sim_next);
                sim_next = sim_next.saturating_add(1);
                let source = doc
                    .occurrences
                    .iter()
                    .find(|s| s.component == o.component && s.id.saturating_add(0) < o.id)
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                out.push(step("occurrence.copy", json!({"occurrence": source})));
                place_occurrence(doc, o.id, &name, &mut out);
            }
        }
    }
    for g in &req_tree {
        emit_namespace(g, &mut sim_next, &mut namespace_ids, &mut used_ns_ids, &mut out);
    }
    flush(&mut pending, &mut texts, &mut known, &namespace_ids, &mut out);
    if let Some(p) = pending.first() {
        return Err(EngineError::Other(format!(
            "parameter `{}` refers to a parameter this design does not define (or to itself): fix it before exporting a script",
            p.name
        )));
    }

    if !texts.is_empty() {
        let names: Vec<&str> = texts.iter().map(|p| p.name.as_str()).collect();
        omitted.push(format!("text parameters built from a parameter the script does not create ({})", names.join(", ")));
    }

    // ---- assembly: named origins, joints, motion links ----
    // Joints come after placements (a move after a joint can be re-solved) and
    // after parameters (joint expressions evaluate at creation). Values are
    // stored in radians and millimetres; commands read degrees and millimetres.
    for origin in &doc.assembly.origins {
        if let Some(arg) = joint_origin_arg(&origin.origin, doc)? {
            let mut params = json!({"name": origin.name});
            if let (Some(o), Some(k)) = (params.as_object_mut(), arg.as_object()) {
                for (key, v) in k {
                    o.insert(key.clone(), v.clone());
                }
            }
            out.push(step("joint.origin", params));
        } else {
            omitted.push(format!("named joint origin `{}` (its snap is outside this export)", origin.name));
        }
    }
    for j in &doc.assembly.joints {
        if j.constraint.is_some() {
            return Err(not_supported(&format!("a joint made as an assembly constraint (`{}`)", j.name)));
        }
        let kind = match j.kind {
            solidcraft_doc::joints::JointKind::Rigid => "rigid",
            solidcraft_doc::joints::JointKind::Revolute => "revolute",
            solidcraft_doc::joints::JointKind::Slider => "slider",
            solidcraft_doc::joints::JointKind::Cylindrical => "cylindrical",
            solidcraft_doc::joints::JointKind::PinSlot => "pin_slot",
            solidcraft_doc::joints::JointKind::Planar => "planar",
            solidcraft_doc::joints::JointKind::Ball => "ball",
            solidcraft_doc::joints::JointKind::Parallel => "parallel",
            solidcraft_doc::joints::JointKind::Perpendicular => "perpendicular",
            solidcraft_doc::joints::JointKind::Angle => "angle",
            solidcraft_doc::joints::JointKind::PointOnPlane => "point_on_plane",
            solidcraft_doc::joints::JointKind::PointOnLine => "point_on_line",
            solidcraft_doc::joints::JointKind::LineOnPlane => "line_on_plane",
        };
        let a = joint_origin_arg(&j.a, doc)?;
        let b = joint_origin_arg(&j.b, doc)?;
        let (a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            _ => return Err(not_supported(&format!("joint `{}` uses a snap this export cannot express", j.name))),
        };
        let mut o = Map::new();
        o.insert("type".into(), json!(kind));
        o.insert("a".into(), a);
        o.insert("b".into(), b);
        if !j.name.is_empty() {
            o.insert("name".into(), json!(j.name));
        }
        if j.flip {
            o.insert("flip".into(), json!(true));
        }
        if j.turns_back() {
            o.insert("reverse".into(), json!(true));
        }
        // The offset and the rest angle travel as they are stored, zero
        // included: a value left out would be re-inferred at creation from
        // wherever the parts sit (`least_turn_angle`), not restored.
        match (&j.exprs.offset_x, j.offset_xy[0]) {
            (Some(e), _) => {
                o.insert("offset_x".into(), json!(e));
            }
            (None, v) if v.abs() > 1e-12 => {
                o.insert("offset_x".into(), json!(v));
            }
            _ => {}
        }
        match (&j.exprs.offset_y, j.offset_xy[1]) {
            (Some(e), _) => {
                o.insert("offset_y".into(), json!(e));
            }
            (None, v) if v.abs() > 1e-12 => {
                o.insert("offset_y".into(), json!(v));
            }
            _ => {}
        }
        match (&j.exprs.offset, j.offset) {
            (Some(e), _) => {
                o.insert("offset".into(), json!(e));
            }
            (None, v) => {
                o.insert("offset".into(), json!(v));
            }
        }
        match (&j.exprs.angle, j.angle) {
            (Some(e), _) => {
                o.insert("angle".into(), json!(e));
            }
            (None, v) => {
                o.insert("angle".into(), json!(v.to_degrees()));
            }
        }
        // Values travel explicitly (degrees for angles, millimetres for
        // distances; expression strings verbatim). A joint's values are
        // anchored at its snap mate, not at its creation pose, so creating it
        // where the parts are with the stored values re-solves to the stored
        // pose and keeps them; leaving them out would start it at zero.
        let values: Vec<Value> = j
            .values
            .iter()
            .enumerate()
            .map(|(i, v)| match j.exprs.values.get(i).and_then(|e| e.as_ref()) {
                Some(e) => json!(e),
                None if j.kind.is_angle(i) => json!(v.to_degrees()),
                None => json!(v),
            })
            .collect();
        if !values.is_empty() {
            o.insert("values".into(), Value::Array(values));
        }
        out.push(step("joint.create", Value::Object(o)));
        if j.limits.iter().any(|l| l.is_some()) {
            for (i, l) in j.limits.iter().enumerate() {
                if let Some((min, max)) = l {
                    let (min, max) = if j.kind.is_angle(i) { (min.to_degrees(), max.to_degrees()) } else { (*min, *max) };
                    out.push(step("joint.limits", json!({"joint": j.name, "index": i, "min": min, "max": max})));
                }
            }
        }
        if j.suppressed {
            out.push(step("joint.edit", json!({"joint": j.name, "suppressed": true})));
        }
        if j.captured.is_some() {
            omitted.push(format!("captured position of joint `{}`", j.name));
        }
    }
    for link in &doc.assembly.links {
        let ja = doc.assembly.joints.iter().find(|j| j.id == link.a);
        let jb = doc.assembly.joints.iter().find(|j| j.id == link.b);
        let (Some(ja), Some(jb)) = (ja, jb) else {
            return Err(not_supported("a motion link on a joint this design does not keep"));
        };
        let (a, b) = (ja.name.clone(), jb.name.clone());
        match &link.coupling {
            None => {
                let mut o = Map::new();
                o.insert("a".into(), json!(a));
                o.insert("b".into(), json!(b));
                // The given ratio is in b's units per a's (mm per degree,
                // degrees per mm); the stored one is per radian. The offset is
                // in b's units, degrees where b's linked value turns.
                let unit = |angle: bool| if angle { 1f64.to_radians() } else { 1.0 };
                let angle_a = ja.kind.is_angle(link.ia);
                let angle_b = jb.kind.is_angle(link.ib);
                let scale = unit(angle_b) / unit(angle_a);
                o.insert("ratio".into(), json!(link.ratio / scale));
                // An offset typed as an expression travels as it was typed, whatever it comes to
                // now, so the replayed link follows its parameters too.
                if let Some(e) = &link.offset_expr {
                    o.insert("offset".into(), json!(e));
                } else if link.offset != 0.0 {
                    if angle_b {
                        o.insert("offset".into(), json!(link.offset.to_degrees()));
                    } else {
                        o.insert("offset".into(), json!(link.offset));
                    }
                }
                if link.ia != 0 {
                    o.insert("ia".into(), json!(link.ia));
                }
                if link.ib != 0 {
                    o.insert("ib".into(), json!(link.ib));
                }
                out.push(step("joint.motion_link", Value::Object(o)));
            }
            Some(coupling) => return Err(not_supported(&format!("a {} coupling on joints `{a}` and `{b}`", coupling_kind(coupling),))),
        }
    }
    if doc.assembly.contact_enabled || doc.assembly.contact_all || !doc.assembly.contact_sets.is_empty() {
        omitted.push("contact sets".to_string());
    }
    if !doc.assembly.studies.is_empty() {
        omitted.push("motion studies".to_string());
    }
    if !doc.assembly.traces.is_empty() {
        omitted.push("motion traces".to_string());
    }
    if !doc.assembly.exploded.is_empty() {
        omitted.push("exploded views".to_string());
    }

    // Comments and favourites of feature inputs and dimensions.
    for (name, comment) in &doc.param_comments {
        out.push(step("parameters.comment", json!({"name": name, "comment": comment})));
    }
    let users: BTreeSet<&str> =
        doc.params.iter().filter(|p| !p.model).map(|p| p.name.as_str()).chain(doc.text_params.iter().map(|p| p.name.as_str())).collect();
    for name in doc.favorites.iter().filter(|n| !users.contains(n.as_str())) {
        out.push(step("parameters.favorite", json!({"name": name, "favorite": true})));
    }

    // Materials and plastic rules of bodies, once the bodies exist. The
    // default material is no assignment (material.assign removes one) and
    // comes back with whatever inherited it, so it travels as nothing; but on
    // a frame's or connector's body it is one: without it the body has the step's.
    let mut by_material: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (body, material) in &doc.materials {
        if *material == solidcraft_doc::DEFAULT_MATERIAL && !doc.keeps_default(body) {
            continue;
        }
        by_material.entry(material.as_str()).or_default().push(body.as_str());
    }
    for (material, bodies) in by_material {
        out.push(step("material.assign", json!({"bodies": bodies, "material": material})));
    }
    let mut by_rule: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (body, rule) in &doc.plastic.assigned {
        by_rule.entry(rule.as_str()).or_default().push(body.as_str());
    }
    for (rule, bodies) in by_rule {
        out.push(step("plastic.assign_rule", json!({"bodies": bodies, "rule": rule})));
    }

    // The configuration table, once the features, parameters and bodies its columns name exist.
    if !doc.configs.is_empty() {
        // A text parameter the script left out (it reads a parameter the script does not create)
        // is no column for a replay to configure.
        let left_out: Vec<&str> = texts.iter().map(|p| p.name.as_str()).collect();
        match config_steps(doc, has_body, &left_out, &mut omitted) {
            Ok(steps) => out.extend(steps),
            Err(why) => omitted.push(format!("configurations ({why})")),
        }
    }

    if let Some(m) = doc.marker.filter(|m| *m < doc.features.len()) {
        out.push(step("timeline.rollback", json!({"position": m})));
    }
    Ok((out, omitted))
}

/// The steps that rebuild the configuration table: its columns, its rows, its rules, then the
/// active row. Row ids are not kept (a row is found by its name). `Err` says why the table
/// can't be written, and then none of it is: a replay that stops at one of its steps is worse
/// than a table listed as left out.
fn config_steps(
    doc: &Document,
    has_body: &dyn Fn(&str) -> bool,
    left_out_texts: &[&str],
    omitted: &mut Vec<String>,
) -> std::result::Result<Vec<Value>, String> {
    let table = &doc.configs;
    let mut out = Vec::new();
    // The parameters the script creates: the design's own, the inputs the features name, and the
    // text parameters.
    let known = doc.all_param_exprs();
    for column in &table.columns {
        let params = match column {
            Column::Param(name) => {
                let text = doc.text_param(name).is_some() && !left_out_texts.contains(&name.as_str());
                if !known.iter().any(|(known, _, _)| known == name) && !text {
                    return Err(format!("a column for parameter `{name}`, which the script does not create"));
                }
                json!({"param": name})
            }
            Column::Suppress(id) => {
                // `config.column` finds the feature by name, and the rows' cells are keyed by it, so
                // the name has to pick out this one (the key is the name then).
                let name = doc.feature(*id).map(|f| f.name.as_str()).filter(|n| doc.config_key(column) == format!("suppress:{n}"));
                json!({"feature": name.ok_or("a suppression column whose feature a name does not pick out")?})
            }
            Column::SuppressJoint(id) => {
                let name = doc.joint(*id).map(|j| j.name.as_str()).filter(|n| {
                    !n.is_empty() && n.parse::<u64>().is_err() && {
                        let mut matches = doc.assembly.joints.iter().filter(|j| j.id.to_string() == *n || j.name == *n);
                        matches.next().is_some_and(|j| j.id == *id) && matches.next().is_none()
                    }
                });
                json!({"joint": name.ok_or("a joint suppression column whose joint a name does not pick out")?})
            }
            // `config.column` finds the body in the design as the replay has built it by then. A
            // body that is not there now (its feature is suppressed) is not there then either.
            Column::Material(body) | Column::Appearance(body) if !has_body(body) => {
                let kind = if matches!(column, Column::Material(_)) { "material" } else { "appearance" };
                return Err(format!("a {kind} column for body `{body}`, which is not in the design as it is now"));
            }
            Column::Material(body) => json!({"material": body}),
            Column::Appearance(body) => json!({"appearance": body}),
            Column::ComponentAppearance(_) | Column::FaceAppearance(_) => return Err("component or face appearance columns".into()),
            Column::SuppressOccurrence(_) => return Err("occurrence suppression columns".into()),
            Column::SuppressFolder(_) => return Err("timeline folder suppression columns".into()),
            Column::SuppressWeld(_) => return Err("weld suppression columns".into()),
        };
        out.push(step("config.column", params));
    }
    let mut names = BTreeSet::new();
    for row in &table.rows {
        let name = row.name.as_str();
        if name.is_empty() || name.trim() != name || name.len() > 128 || !names.insert(name) || row.cells.len() != table.columns.len() {
            return Err(format!("row `{name}` that config.row can't add by name"));
        }
        let values: Map<String, Value> = table.columns.iter().zip(&row.cells).map(|(c, v)| (doc.config_key(c), json!(v))).collect();
        out.push(step("config.row", json!({"name": name, "values": values})));
    }
    if !table.rules.is_empty() {
        // `config.rule` makes every row pass the rules, so a stored row they refuse (a parameter
        // changed after the row was made) would stop the replay there.
        for row in &table.rows {
            if doc.clone().apply_configuration(row.id).is_err() {
                return Err(format!("row `{}`, which the rules refuse", row.name));
            }
        }
        let rules = serde_json::to_value(&table.rules).map_err(|e| e.to_string())?;
        out.push(step("config.rule", json!({"rules": rules})));
    }
    // Activating a row sets the design to it, so only a design that still matches its row can
    // have it activated without changing.
    if let Some(active) = &table.active {
        if doc.configuration_matches() {
            out.push(step("config.activate", json!({"row": active})));
        } else {
            omitted.push("the active configuration (the design no longer matches its row)".to_string());
        }
    }
    Ok(out)
}

/// The occurrence name the replay will generate: the component name, a colon,
/// and the first number that is neither taken by a surviving occurrence of
/// the component nor by any occurrence's name at all.
fn replay_occurrence_name(doc: &Document, sim: &[(u64, String)], comp: u64) -> String {
    let cname = doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).unwrap_or_default();
    let next = sim.iter().filter(|(c, _)| *c == comp).count() + 1;
    let taken = |k: usize| {
        let name = format!("{cname}:{k}");
        sim.iter().any(|(_, n)| *n == name)
    };
    let k = std::iter::once(next).chain(1..).find(|k| !taken(*k)).unwrap_or(next);
    format!("{cname}:{k}")
}

/// Rewrite the component and occurrence references one exported feature carries
/// to the ids a replay gives them (`components`, `occurrences`: the design's id
/// to the replay's). A feature keeps its own id. Every reference the maps do not
/// know is an error: it would dangle at replay. A path deeper than one level is
/// a nested occurrence path, which this export cannot predict and refuses.
pub(crate) fn remap_replay_refs(value: &mut Value, components: &BTreeMap<u64, u64>, occurrences: &BTreeMap<u64, u64>) -> Result<()> {
    fn mapped(map: &BTreeMap<u64, u64>, id: u64) -> Result<u64> {
        if id == 0 {
            return Ok(0);
        }
        map.get(&id).copied().ok_or_else(|| not_supported("a reference to an item this design does not have"))
    }
    fn path(value: &mut Value, occurrences: &BTreeMap<u64, u64>) -> Result<()> {
        let Some(list) = value.as_array_mut() else {
            return Ok(());
        };
        // An occurrence path is a list of ids; a pattern's or sweep's path of
        // curve names is not one.
        if !list.iter().all(|v| v.is_u64()) {
            return Ok(());
        }
        if list.len() > 1 {
            let shown = serde_json::to_string(list).unwrap_or_default();
            return Err(not_supported(&format!("a nested occurrence path ({shown})")));
        }
        for slot in list.iter_mut() {
            let id = slot.as_u64().ok_or_else(|| not_supported("a reference to an item this design does not have"))?;
            *slot = json!(mapped(occurrences, id)?);
        }
        Ok(())
    }
    fn datum(s: &mut String, occurrences: &BTreeMap<u64, u64>) -> Result<()> {
        let Some(mut d) = solidcraft_doc::construct::DatumRef::parse_key(s) else {
            return Ok(());
        };
        if d.path.len() > 1 {
            return Err(not_supported(&format!("a nested occurrence path (`{s}`)")));
        }
        for id in &mut d.path {
            *id = mapped(occurrences, *id)?;
        }
        *s = d.key();
        Ok(())
    }
    match value {
        Value::Object(o) => {
            for (key, v) in o.iter_mut() {
                match key.as_str() {
                    "component" => {
                        if let Value::Number(n) = v {
                            let id = n.as_u64().ok_or_else(|| not_supported("a reference to an item this design does not have"))?;
                            *v = json!(mapped(components, id)?);
                        }
                    }
                    "path" | "author_path" if v.is_array() => path(v, occurrences)?,
                    _ => remap_replay_refs(v, components, occurrences)?,
                }
            }
        }
        Value::Array(a) => {
            for v in a.iter_mut() {
                remap_replay_refs(v, components, occurrences)?;
            }
        }
        Value::String(s) => datum(s, occurrences)?,
        _ => {}
    }
    Ok(())
}

/// A joint snap as the joint commands take it: world coordinates (flat
/// assemblies make the occurrence transform the world placement), converted
/// from the component-local snap. `None` when the snap is outside this export.
fn joint_origin_arg(origin: &solidcraft_doc::joints::JointOrigin, doc: &Document) -> Result<Option<Value>> {
    use solidcraft_doc::joints::Snap;
    if !origin.inside.is_empty() {
        return Err(not_supported("a nested occurrence path (an origin on another copy of a sub-assembly)"));
    }
    let occ = doc.occurrences.iter().find(|o| o.id == origin.occurrence).map(|o| o.name.clone()).unwrap_or_default();
    if occ.is_empty() {
        return Ok(None);
    }
    let m = doc.occurrences.iter().find(|o| o.id == origin.occurrence).map(|o| o.transform).unwrap_or([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    let world = |p: cad_values::Vec3| -> [f64; 3] {
        let p = solidcraft_doc::apply_point(&m, p);
        [p.x, p.y, p.z]
    };
    let dir = |d: cad_values::Vec3| -> [f64; 3] {
        let d = solidcraft_doc::apply_vector(&m, d);
        [d.x, d.y, d.z]
    };
    let mut arg = Map::new();
    arg.insert("occurrence".into(), json!(occ));
    // A face or circle's x reference as the joint commands take it: a
    // direction or a face pick in world coordinates. A named face with no pick
    // travels as its name; one with a pick travels as the pick alone, which
    // names the face again at replay and keeps the pick.
    let xref = |x: &solidcraft_doc::joints::XRef| -> Value {
        use solidcraft_doc::joints::XRef;
        match x {
            XRef::Dir(d) => json!(dir(*d)),
            XRef::Face { face, pick: None } => json!(face),
            XRef::Face { pick: Some(p), .. } => json!({"face": world(*p)}),
            XRef::Reference { reference, reverse } => json!({"reference":reference,"reverse":reverse}),
            XRef::Planar { planar_face, reverse } => json!({"planar_face":planar_face,"reverse":reverse}),
        }
    };
    match &origin.snap {
        Snap::Frame { origin: o, z, x } => {
            let mut frame = Map::new();
            frame.insert("origin".into(), json!(world(*o)));
            frame.insert("z".into(), json!(dir(*z)));
            if let Some(x) = x {
                frame.insert("x".into(), json!(dir(*x)));
            }
            arg.insert("frame".into(), Value::Object(frame));
        }
        Snap::Point { point, z, x, slot_faces } => {
            arg.insert("point".into(), json!(world(*point)));
            if let Some(names) = slot_faces {
                arg.insert("slot_faces".into(), json!(names));
            }
            if let Some(z) = z {
                arg.insert("z".into(), json!(dir(*z)));
            }
            if let Some(x) = x {
                arg.insert("x".into(), json!(dir(*x)));
            }
        }
        Snap::CircleCenter { pick, face, end, past_chamfer, x } => {
            let circle = if *past_chamfer { face.as_ref().map(|name| json!(name)) } else { None };
            arg.insert("circle".into(), circle.unwrap_or_else(|| json!(world(*pick))));
            if *past_chamfer {
                arg.insert("past_chamfer".into(), json!(true));
            }
            if let Some(end) = end {
                arg.insert("end".into(), json!(end));
            }
            if let Some(x) = x {
                arg.insert("x".into(), xref(x));
            }
        }
        Snap::FaceCenter { pick, x, .. } => {
            arg.insert("face".into(), json!(world(*pick)));
            if let Some(x) = x {
                arg.insert("x".into(), xref(x));
            }
        }
        Snap::SketchPoint { sketch, point, x } => {
            arg.insert("sketch".into(), json!(sketch));
            arg.insert("point".into(), json!(point));
            if let Some(x) = x {
                arg.insert("x".into(), xref(x));
            }
        }
        Snap::BetweenFaces { a, b, snap } => {
            arg.insert("faces".into(), json!([world(a.pick), world(b.pick)]));
            if let Some(inner) = snap {
                let inner_origin = solidcraft_doc::joints::JointOrigin::new(origin.occurrence, inner.as_ref().clone());
                let Some(mut inner_arg) = joint_origin_arg(&inner_origin, doc)? else {
                    return Ok(None);
                };
                if let Some(m) = inner_arg.as_object_mut() {
                    m.remove("occurrence");
                }
                arg.insert("snap".into(), inner_arg);
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(Value::Object(arg)))
}

/// The coupling kind name, for the refusal message.
fn coupling_kind(coupling: &solidcraft_doc::joints::Coupling) -> &'static str {
    use solidcraft_doc::joints::Coupling;
    match coupling {
        Coupling::Gear { .. } => "gear",
        Coupling::RackPinion { .. } => "rack-and-pinion",
        Coupling::Screw { .. } => "screw",
        Coupling::Cam(_) => "cam",
    }
}

/// A placed occurrence: the move to its stored transform, then its grounding.
/// The move wants the occurrence free: a design's first part is grounded when
/// it is made, so it is ungrounded first and grounded again after.
fn place_occurrence(doc: &Document, id: u64, name: &str, out: &mut Vec<Value>) {
    let Some(o) = doc.occurrences.iter().find(|o| o.id == id) else {
        return;
    };
    if o.grounded {
        out.push(step("occurrence.ground", json!({"occurrence": name, "grounded": false})));
    }
    let m = o.transform;
    // Row-major: the stored columns read out across the rows.
    let to_matrix: Vec<f64> = (0..3).flat_map(|row| m.iter().map(move |col| col[row])).collect();
    out.push(step("occurrence.move", json!({"occurrence": name, "space": "local", "to_matrix": to_matrix})));
    if o.grounded {
        out.push(step("occurrence.ground", json!({"occurrence": name, "grounded": true})));
    }
}

/// The name a standard part's body was given (`parts.insert`'s `body_name`); `None` for one the
/// design's counter named, which the replay counts again. The name asked for comes first: it can
/// look like a counted one, or have been taken, and then the body's own differs.
fn part_body_name(doc: &Document, comp: u64) -> Option<&str> {
    fn given(names: &[String]) -> Option<&str> {
        names.iter().map(String::as_str).find(|name| !name.trim().is_empty())
    }
    let mut features = doc.features.iter().filter(|f| f.component == comp);
    let (asked, name) = features.find_map(|f| given(&f.body_names).map(|name| (given(&f.requested_body_names), name)))?;
    asked.or_else(|| Some(name).filter(|name| !solidcraft_doc::is_counted_body_name(name)))
}

/// A standard part rebuilt at the part's own ids by `parts.insert`, in a
/// scratch session whose next id is the component's and whose names are the
/// ones the replay will have taken by then (the surviving features below the
/// part's ids, with the input parameter names they carry). The rebuilt
/// features must equal the design's own exactly: anything else is builder
/// output someone hand-edited, deleted or suppressed, which the replay would
/// silently replace with the library's, so the export refuses it instead. The
/// features the builder made are returned: the timeline loop skips them and
/// the part's step rebuilds them.
fn rebuilt_part(doc: &Document, comp: u64, part: &solidcraft_doc::StandardPart, brings: &BTreeMap<u64, Vec<&Param>>) -> Result<Vec<Feature>> {
    let name = doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).unwrap_or_default();
    let what = |why: &str| not_supported(&format!("a standard part whose builder output was {why} (`{name}`)"));
    let mut scratch = Session::default();
    {
        let d = scratch.doc_mut();
        d.next_id = comp;
        for f in doc.features.iter().filter(|f| f.id < comp) {
            d.features.push(Feature { suppressed: true, ..f.clone() });
        }
        // The parameters in use below the part: its own come with its builder.
        let earlier: BTreeSet<&str> = brings.range(..comp).flat_map(|(_, ps)| ps.iter().map(|p| p.name.as_str())).collect();
        d.params = doc.params.iter().filter(|p| !p.model || earlier.contains(p.name.as_str())).cloned().collect();
    }
    let mut o = Map::new();
    o.insert("family".into(), json!(part.family));
    o.insert("size".into(), json!(part.size));
    if let Some(length) = part.length {
        o.insert("length".into(), json!(length));
    }
    o.insert("name".into(), json!(name));
    if let Some(body) = part_body_name(doc, comp) {
        o.insert("body_name".into(), json!(body));
    }
    scratch.execute("parts.insert", &Value::Object(o)).map_err(|_| what("not rebuildable from its library entry"))?;
    // The export runs nested inside its own command, where a command pins no
    // body names; the replay's parts.insert is outermost and pins them, as the
    // design's own insert did.
    scratch.pin_body_names();
    let mut fresh: Vec<Feature> = scratch.doc.features.iter().filter(|f| f.id > comp.saturating_add(1)).cloned().collect();
    for f in &mut fresh {
        let own = doc.features.iter().find(|g| g.id == f.id);
        // A name asked for is numbered beside a body that has it (`Nut (2)`). The scratch session
        // has no other bodies; the replay has them, and numbers it again.
        if let Some(own) = own.filter(|own| !own.requested_body_names.is_empty() && own.requested_body_names == f.requested_body_names) {
            f.body_names.clone_from(&own.body_names);
        }
        match own {
            Some(g) if *g == *f => {}
            Some(g) if g.suppressed => return Err(what("suppressed")),
            Some(_) => return Err(what("hand-edited")),
            None => return Err(what("deleted")),
        }
    }
    Ok(fresh)
}

/// A component's part properties, free-text properties and name split rule as one
/// `component.metadata.set` step (the constructors seed defaults the design
/// may have edited), with the keys the command would refuse listed out. The
/// well-known keys the constructors seed and the design dropped are cleared.
fn component_metadata_step(c: &solidcraft_doc::Component) -> Result<(Option<Value>, Vec<String>)> {
    use solidcraft_doc::metadata::{BOM_KEYS, BOM_TYPE, Owner};
    let mut values = Map::new();
    let mut odd = Vec::new();
    for (key, value) in &c.metadata.0 {
        let mut probe = solidcraft_doc::Metadata::default();
        if probe.set(Owner::Component, key, value.clone()).is_err() {
            odd.push(key.clone());
        } else {
            values.insert(key.clone(), value.clone());
        }
    }
    for key in BOM_KEYS.iter().chain([&BOM_TYPE]) {
        if !c.metadata.0.contains_key(*key) {
            values.insert((*key).to_string(), Value::Null);
        }
    }
    if values.is_empty() && c.properties.is_empty() && c.name_split.is_none() {
        return Ok((None, odd));
    }
    let mut params = Map::new();
    params.insert("component".into(), json!(c.name));
    params.insert("values".into(), Value::Object(values));
    if !c.properties.is_empty() {
        params.insert("properties".into(), json!(c.properties));
    }
    if let Some(rule) = &c.name_split {
        params.insert("name_split".into(), json!(rule));
    }
    Ok((Some(step("component.metadata.set", Value::Object(params))), odd))
}

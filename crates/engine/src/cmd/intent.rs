//! Manufacturing intent (#21070, RFC 0023): things the design says about how it is made, kept
//! apart from the features, so no body ever changes. The design has setups (a process, what it
//! covers and the process's profile each; none by default), one of them active, and items of
//! registered kinds (print bridges first, see [`crate::intent`]). The view draws the active
//! setup's intent as an overlay. Exporting *from a setup* applies its intent to the export's own
//! copy of the bodies; File > Export (`file.export`, `file.save_mesh`, `file.send_to_slicer`) does
//! the same for the active setup when asked with `manufacturing_intent: true`, which the app
//! passes when the view shows the intent, and writes the plain design otherwise.
//!
//! - `intent.setup.add`, `intent.setup.set`, `intent.setup.remove`, `intent.setup.activate`: the setups.
//! - `intent.setup.export`: the design prepared for a setup, in STL, 3MF or STEP.
//! - `intent.list`: the items found now and the saved ones whose thing is gone (read-only).
//! - `intent.detect`: the items found now (read-only).
//! - `intent.move_from_hole`: an older counterbore's bridge flag becomes a print bridge item.
//! - `intent.set`: one item to auto, on or off, shown or hidden, with a value for a process.

use serde_json::Value;
use solidcraft_doc::{FabricationMode, FdmSettings, IntentSetup, IntentState, IntentValue, ModelState, SetupChange, SetupTarget, ValueChange};

use super::CommandSpec;
use crate::intent::{self, Entry};
use crate::params::{bad, string_list};
use crate::schema::intent::{
    IntentResult, ItemOut, LeftOut, MoveFromHoleResult, SetResult, SetupExportResult, SetupOut, SetupResult, SetupsParams, ShowParams, ShowResult,
};
use crate::{EngineError, Result, Session};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("intent.setup.add", "Add Manufacturing Setup", crate::checked!("intent.setup.add", setup_add))
        .icon("print_face")
        .contract(&SETUP_ADD_CONTRACT)
        .output(crate::schema::output_schema_for::<SetupResult>)
        .params("name; process: none | fdm | cnc; body?: name (the setup is for that body; default the whole design); direction?: [x, y, z] (FDM: the layers stack along it, up when printing; any non-zero length; default +Z); layer_height?: mm, 0.01 to 5 (FDM, default 0.2); line_width?: mm, 0.05 to 5 (FDM, default 0.45); min_wall?: mm, 0 to 100 (FDM, default 0.8; 0 is off); activate?: bool (default: only when no setup is active) → {setup, setups}: a way the design is made. A design can have several (a part printed and machined, two printers). The first becomes the active setup, which the view shows. File > Export writes the active setup's intent when the view shows it (file.export's manufacturing_intent); intent.setup.export always applies its own setup. Saved in the design; the model never changes. Undoable"),
    CommandSpec::new("intent.setup.set", "Change Manufacturing Setup", crate::checked!("intent.setup.set", setup_set))
        .icon("print_face")
        .contract(&SETUP_SET_CONTRACT)
        .output(crate::schema::output_schema_for::<SetupResult>)
        .params("setup?: id or name (default the active one); name?; process?: none | fdm | cnc; body?: name, or \"\" for the whole design; direction?, layer_height?, line_width?, min_wall? (as intent.setup.add) → {setup, setups}: what is left out stays. Undoable"),
    CommandSpec::new("intent.setup.remove", "Remove Manufacturing Setup", crate::checked!("intent.setup.remove", setup_remove))
        .icon("print_face")
        .contract(&SETUP_REMOVE_CONTRACT)
        .output(crate::schema::output_schema_for::<SetupResult>)
        .params("setup: id or name → {setup, setups}: the items stay, they belong to the design; when it was the active setup none is. Undoable"),
    CommandSpec::new("intent.setup.activate", "Activate Manufacturing Setup", crate::checked!("intent.setup.activate", setup_activate))
        .icon("print_face")
        .contract(&SETUP_ACTIVATE_CONTRACT)
        .output(crate::schema::output_schema_for::<SetupResult>)
        .params("setup?: id or name (default none: no setup is active and no intent shows) → {setup?, setups}: the active setup is the one the \"Show manufacturing intent\" view toggle draws and intent.list, intent.detect and intent.set read by default. Undoable"),
    CommandSpec::new("intent.setup.export", "Export from Setup", crate::checked!("intent.setup.export", setup_export))
        .icon("print_face")
        .noundo()
        .contract(&SETUP_EXPORT_CONTRACT)
        .output(crate::schema::output_schema_for::<SetupExportResult>)
        .params("setup?: id or name (default the active one); path; format?: stl | stla | 3mf | step (default from the extension: .stl, .3mf, .step, .stp); bodies?: [names] (default the bodies the setup covers); export_anyway?: bool → {path, bytes, setup, applied, skipped: [{kind, body, target, reason}], lost: [...], warnings}: the nominal bodies with the setup's intent applied on the file's own copy, in any of these formats, STEP included (FDM: print bridges). The design and model never change. Items the kernel would not keep valid are left out alone (skipped, with the reason) and the rest applies; the profile's minimum wall is not checked yet because the kernel has no thickness check, and bridges only add material. A lost item (status lost: its face is gone) stops the export with an error naming each, unless export_anyway: true, which leaves them out and lists them in `lost`. An item whose status is no_longer_fits (a bridge whose layer does not fit its hole, a wall too thin) is skipped alone and listed in `skipped` with its reason. file.export, file.save_mesh and file.send_to_slicer apply the active setup's intent the same way (one code path) when asked with manufacturing_intent: true, and write the plain design otherwise"),
    CommandSpec::new("intent.list", "List Manufacturing Intent", crate::checked!("intent.list", list))
        .icon("print_face")
        .noundo()
        .read_only()
        .contract(&LIST_CONTRACT)
        .output(crate::schema::output_schema_for::<IntentResult>)
        .params("kind?: print_bridge; setup?: id or name (read the intent as this setup; default the active one) → {setup?, process, setups, items: [{kind, body, variant?, target, state: auto|on|off, visible, detected, active, status, reason?, fits_mm?, at?, radius_mm?}], active}: everything the kinds find in the mode, with the user's choice for each (state), and the saved items whose thing is no longer found. status is one vocabulary for every item, computed from the final model and never saved: ok; lost (a named pick no longer resolves: the face is gone, reason says why; re-pick to fix); no_longer_fits (it applies but its result would be invalid or too thin, reason says why, fits_mm the size in mm that does fit when known, such as a bridge's layer room). Read-only"),
    CommandSpec::new("intent.detect", "Find Manufacturing Intent", crate::checked!("intent.detect", detect))
        .icon("print_face")
        .noundo()
        .read_only()
        .contract(&DETECT_CONTRACT)
        .output(crate::schema::output_schema_for::<IntentResult>)
        .params("bodies?: name | [names] (default every solid body); kind?: print_bridge; setup?: id or name (default the active one) → as intent.list, only what the rules find now, on the exact geometry. Print bridge: a planar step facing down with a smaller hole continuing upward from it (a counterbore printed upside down, a hole opening onto a ledge above), and the round roof of a horizontal hole, along the print direction; each held by the persistent name of its hole wall (the first of target). Read-only"),
    CommandSpec::new("intent.move_from_hole", "Move to Manufacturing Intent", crate::checked!("intent.move_from_hole", move_from_hole))
        .icon("print_face")
        .contract(&MOVE_FROM_HOLE_CONTRACT)
        .output(crate::schema::output_schema_for::<MoveFromHoleResult>)
        .params("feature: id or name of a counterbore hole that has a printing bridge (only an older design's hole does; a new hole cannot set one) → {feature, layer_mm, setup, items, shows_intent}: clears the hole's bridge flag, which stops cutting its two criss-cross layers into the model (the model's volume grows by them), and turns on a print bridge, in the criss_cross style, for each hole of the feature, in an FDM setup: the active one when it is FDM, else the first FDM setup, else a new one named Print with the flag's layer height. That setup becomes the active one, and the window's view turns Show manufacturing intent on (as intent.show with visible: true; `shows_intent` says so) so the moved layers are drawn. An export from the setup adds the layers back on its own copy. One undo step; opens no dialog"),
    CommandSpec::new("intent.set", "Manufacturing Intent", crate::checked!("intent.set", set))
        .icon("print_face")
        .at("MODEL", "MANUFACTURING")
        .contract(&SET_CONTRACT)
        .output(crate::schema::output_schema_for::<SetResult>)
        .params("body; kind?: print_bridge (default the first kind that finds something there); face?: the item's first face by persistent name | point?: [x, y, z] on one of its faces or the edge between them, in mm; state?: auto | on | off | toggle (default toggle: auto, off, on, auto); visible?: bool (the item's eye in the view, apart from state); value?: {mode, number? | text? | flag?} (for kinds that take one; none of the three forgets it); setup?: read the intent as this setup (id or name; default the active one, required: an item is read in a process) → {item} (print bridges carry `style`: floor | criss_cross): auto follows the search, on applies wherever the search finds the thing, off never applies. On where no rule finds anything is allowed at a picked circular edge (point on it): the floor uses that circle, with a warning in param_warnings (the item is then `detected: false`, variant `picked`); anywhere else it is refused, nothing is guessed. A print bridge's value, in the fdm mode, is its style as text: `floor` (one whole layer across the hole, drilled out) or `criss_cross` (no drilling: two layers in the counterbore under the step, the first its outline less a slot as wide as the hole, the second the outline less a square the hole's diameter across); the default is criss_cross for a hole at least two 0.45 mm line widths across, else floor. A floor fills whole layers: it starts at the step plane and its top snaps up to the next multiple of the layer height from the body's lowest point along the print direction. Saved in the design as manufacturing intent, held by the exact face name so it follows edits that keep the face. The body's shape never changes. Undoable"),
    CommandSpec::new("intent.show", "Show Manufacturing Intent", crate::checked!("intent.show", show))
        .icon("select")
        .at("MODEL", "MANUFACTURING")
        .noundo()
        .doc_only()
        .contract(&SHOW_CONTRACT)
        .output(crate::schema::output_schema_for::<ShowResult>)
        .params("visible?: bool (omitted: toggle) → visible?; show or hide the active setup's manufacturing intent over the model, the same view setting as the View menu's Show manufacturing intent (a view setting: not saved, not an undo step)"),
    CommandSpec::new("intent.setups", "Manufacturing Setups", crate::checked!("intent.setups", setups))
        .icon("settings")
        .at("MODEL", "MANUFACTURING")
        .noundo()
        .read_only()
        .contract(&SETUPS_CONTRACT)
        .output(crate::schema::output_schema_for::<SetupResult>)
        .params("no parameters → {setup?, setups}: the design's setups and the active one, read-only; in the app the command opens Document Settings, Manufacturing, where they are edited (a call over the control channel opens nothing; edit with intent.setup.add, intent.setup.set, intent.setup.remove and intent.setup.activate)"),
];

const SHOW_CONTRACT: crate::schema::TypedContract<ShowParams> = crate::schema::TypedContract::new();
const SETUPS_CONTRACT: crate::schema::TypedContract<SetupsParams> = crate::schema::TypedContract::new();
const SETUP_ADD_CONTRACT: crate::schema::TypedContract<crate::schema::intent::SetupAddParams> = crate::schema::TypedContract::new();
const SETUP_SET_CONTRACT: crate::schema::TypedContract<crate::schema::intent::SetupSetParams> = crate::schema::TypedContract::new();
const SETUP_REMOVE_CONTRACT: crate::schema::TypedContract<crate::schema::intent::SetupRemoveParams> = crate::schema::TypedContract::new();
const SETUP_ACTIVATE_CONTRACT: crate::schema::TypedContract<crate::schema::intent::SetupActivateParams> = crate::schema::TypedContract::new();
const SETUP_EXPORT_CONTRACT: crate::schema::TypedContract<crate::schema::intent::SetupExportParams> = crate::schema::TypedContract::new();
const LIST_CONTRACT: crate::schema::TypedContract<crate::schema::intent::ListParams> = crate::schema::TypedContract::new();
const DETECT_CONTRACT: crate::schema::TypedContract<crate::schema::intent::DetectParams> = crate::schema::TypedContract::new();
const MOVE_FROM_HOLE_CONTRACT: crate::schema::TypedContract<crate::schema::intent::MoveFromHoleParams> = crate::schema::TypedContract::new();
const SET_CONTRACT: crate::schema::TypedContract<crate::schema::intent::SetParams> = crate::schema::TypedContract::new();

fn reply<T: serde::Serialize>(r: T) -> Result<Value> {
    serde_json::to_value(r).map_err(|e| EngineError::Other(e.to_string()))
}

fn mode_arg(cmd: &str, p: &Value, key: &str) -> Result<Option<FabricationMode>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => FabricationMode::parse(name).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be none, fdm or cnc"))),
        Some(_) => Err(bad(cmd, format!("`{key}` must be none, fdm or cnc"))),
    }
}

fn kind_arg(cmd: &str, p: &Value) -> Result<Option<String>> {
    match p.get("kind") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if intent::kind(id).is_some() => Ok(Some(id.clone())),
        Some(Value::String(id)) => {
            let known: Vec<&str> = intent::kinds().iter().map(|k| k.id()).collect();
            Err(bad(cmd, format!("no kind `{id}` of manufacturing intent (known: {})", known.join(", "))))
        }
        Some(_) => Err(bad(cmd, "`kind` must be text")),
    }
}

fn setup_out(doc: &solidcraft_doc::Document, x: &IntentSetup) -> SetupOut {
    SetupOut {
        id: x.id.clone(),
        name: x.name.clone(),
        process: x.process.name().to_string(),
        body: match &x.target {
            SetupTarget::Design => None,
            SetupTarget::Body { body } => Some(body.clone()),
        },
        direction: x.profile.direction,
        layer_height: x.profile.layer_height,
        line_width: x.profile.line_width,
        min_wall: x.profile.min_wall,
        active: doc.manufacturing_intent.active_setup.as_deref() == Some(x.id.as_str()),
    }
}

fn setups_out(doc: &solidcraft_doc::Document) -> Vec<SetupOut> {
    doc.manufacturing_intent.setups.iter().map(|x| setup_out(doc, x)).collect()
}

/// The setup a call names (`setup`: id or name), else the active one; `None` when neither.
fn setup_arg(cmd: &str, s: &Session, p: &Value) -> Result<Option<IntentSetup>> {
    match p.get("setup") {
        None | Some(Value::Null) => Ok(s.doc.active_setup().cloned()),
        Some(Value::String(x)) => s.doc.manufacturing_intent.setup(x).cloned().map(Some).ok_or_else(|| {
            let known: Vec<&str> = s.doc.manufacturing_intent.setups.iter().map(|x| x.name.as_str()).collect();
            bad(cmd, format!("no setup `{x}` (the design has: {})", if known.is_empty() { "none".to_string() } else { known.join(", ") }))
        }),
        Some(_) => Err(bad(cmd, "`setup` must be a setup's id or name")),
    }
}

fn item(e: &Entry) -> ItemOut {
    ItemOut {
        kind: e.kind.clone(),
        body: e.instance.clone(),
        variant: e.variant().map(str::to_string),
        target: e.target.clone(),
        state: e.state.name().to_string(),
        visible: e.visible,
        detected: e.detected,
        active: e.active,
        status: e.status.name().to_string(),
        reason: e.status.reason().map(str::to_string),
        fits_mm: e.status.fits(),
        at: e.suggestion.as_ref().and_then(|x| x.at),
        radius_mm: e.suggestion.as_ref().and_then(|x| x.radius_mm),
        style: e.style.clone(),
    }
}

fn result(s: &Session, setup: Option<&IntentSetup>, found: &[Entry]) -> IntentResult {
    IntentResult {
        setup: setup.map(|x| x.id.clone()),
        process: setup.map_or(FabricationMode::None, |x| x.process).name().to_string(),
        setups: setups_out(&s.doc),
        items: found.iter().map(item).collect(),
        active: found.iter().filter(|f| f.active).count(),
        param_warnings: Vec::new(),
    }
}

fn report(s: &Session, cmd: &str, state: &ModelState, setup: Option<&IntentSetup>, kind: Option<&str>) -> Result<Vec<Entry>> {
    match setup {
        Some(x) => intent::report(&s.doc, state, x, kind).map_err(|e| bad(cmd, e)),
        None => Ok(Vec::new()),
    }
}

fn profile_args(cmd: &str, p: &Value, was: &FdmSettings) -> Result<FdmSettings> {
    let number = |key: &str, now: f64| -> Result<f64> {
        match p.get(key) {
            None | Some(Value::Null) => Ok(now),
            Some(v) => v.as_f64().and_then(crate::params::finite).ok_or_else(|| bad(cmd, format!("`{key}` must be a number of mm"))),
        }
    };
    let direction = match p.get("direction") {
        None | Some(Value::Null) => was.direction,
        Some(v) => {
            let d = crate::params::vec3(v).ok_or_else(|| bad(cmd, "`direction` must be [x, y, z] of numbers"))?;
            [d.x, d.y, d.z]
        }
    };
    let profile = FdmSettings {
        direction,
        layer_height: number("layer_height", was.layer_height)?,
        line_width: number("line_width", was.line_width)?,
        min_wall: number("min_wall", was.min_wall)?,
    };
    profile.validate().map_err(|e| bad(cmd, e.to_string()))?;
    Ok(profile)
}

fn body_target(cmd: &str, s: &Session, name: &str) -> Result<SetupTarget> {
    if name.is_empty() {
        return Ok(SetupTarget::Design);
    }
    let world = s.world_state()?;
    let body = world.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
    Ok(SetupTarget::Body { body: body.definition_name().to_string() })
}

fn setup_reply(s: &Session, id: Option<&str>) -> Result<Value> {
    let setup = id.and_then(|id| s.doc.manufacturing_intent.setup(id)).map(|x| setup_out(&s.doc, x));
    reply(SetupResult { setup, setups: setups_out(&s.doc), param_warnings: Vec::new() })
}

/// `intent.show`: the view setting is the window's, so the engine checks the request and echoes it.
fn show(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.show";
    let p = match p {
        Value::Null => serde_json::json!({}),
        Value::Object(_) => p.clone(),
        _ => return Err(bad(cmd, "parameters must be an object")),
    };
    let request: ShowParams = serde_json::from_value(p).map_err(|e| bad(cmd, e.to_string()))?;
    reply(ShowResult { visible: request.visible, param_warnings: Vec::new() })
}

/// `intent.setups`: read the setups; the window opens its own editor for the app's button.
fn setups(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.setups";
    match p {
        Value::Null => {}
        Value::Object(map) if map.is_empty() => {}
        _ => return Err(bad(cmd, "takes no parameters")),
    }
    let id = s.doc.manufacturing_intent.active_setup.clone();
    setup_reply(s, id.as_deref())
}

fn setup_add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.setup.add";
    let name = crate::params::str_(p, "name").ok_or_else(|| bad(cmd, "give `name`"))?.to_string();
    let process = mode_arg(cmd, p, "process")?.ok_or_else(|| bad(cmd, "give `process`: none, fdm or cnc"))?;
    let target = match crate::params::str_(p, "body") {
        Some(b) => body_target(cmd, s, b)?,
        None => SetupTarget::Design,
    };
    let profile = profile_args(cmd, p, &FdmSettings::default())?;
    let activate = match p.get("activate") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(bad(cmd, "`activate` must be true or false")),
    };
    let had_active = s.doc.manufacturing_intent.active().is_some();
    let id = s.doc_mut().add_setup(&name, process, target, profile).map_err(|e| bad(cmd, e.to_string()))?;
    match activate {
        Some(true) => s.doc_mut().set_active_setup(Some(&id)).map_err(|e| bad(cmd, e.to_string()))?,
        // The first setup is active by itself; asked not to, it is left inactive.
        Some(false) if !had_active => s.doc_mut().set_active_setup(None).map_err(|e| bad(cmd, e.to_string()))?,
        _ => {}
    }
    setup_reply(s, Some(&id))
}

fn setup_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.setup.set";
    let Some(was) = setup_arg(cmd, s, p)? else { return Err(bad(cmd, "the design has no active setup: give `setup`")) };
    let process = mode_arg(cmd, p, "process")?;
    let target = match crate::params::str_(p, "body") {
        Some(b) => Some(body_target(cmd, s, b)?),
        None => None,
    };
    let profile = profile_args(cmd, p, &was.profile)?;
    let name = crate::params::str_(p, "name").map(str::to_string);
    let change = SetupChange { name, process, target, profile: Some(profile) };
    s.doc_mut().update_setup(&was.id, change).map_err(|e| bad(cmd, e.to_string()))?;
    setup_reply(s, Some(&was.id))
}

fn setup_remove(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.setup.remove";
    let x = crate::params::str_(p, "setup").ok_or_else(|| bad(cmd, "give `setup`"))?;
    let gone = s.doc_mut().remove_setup(x).map_err(|e| bad(cmd, e.to_string()))?;
    let mut out = setups_out(&s.doc);
    out.retain(|o| o.id != gone.id);
    reply(SetupResult { setup: Some(setup_out(&s.doc, &gone)), setups: out, param_warnings: Vec::new() })
}

fn setup_activate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.setup.activate";
    let which = match p.get("setup") {
        None | Some(Value::Null) => None,
        Some(Value::String(x)) => Some(x.as_str()),
        Some(_) => return Err(bad(cmd, "`setup` must be a setup's id or name")),
    };
    s.doc_mut().set_active_setup(which).map_err(|e| bad(cmd, e.to_string()))?;
    let id = s.doc.manufacturing_intent.active_setup.clone();
    setup_reply(s, id.as_deref())
}

fn left_out(kind: &str, body: &str, target: &[String], reason: &str) -> LeftOut {
    LeftOut { kind: kind.to_string(), body: body.to_string(), target: target.to_vec(), reason: reason.to_string() }
}

/// What applying a setup's intent to an export's own copy found and did.
pub(crate) struct Applied {
    pub entries: Vec<Entry>,
    /// The bodies the setup covers (and that were asked for), as the model shows them.
    pub covered: Vec<String>,
    pub added: intent::Added,
    /// The lost items (their face is gone); with `anyway` they are left out and listed here.
    pub lost: Vec<LeftOut>,
}

/// The one place a setup's intent is applied to an export's copy, shared by `intent.setup.export`
/// and the exporters' `manufacturing_intent` option: the bodies the setup covers among `named`
/// (all when empty), the lost items (they stop the export unless `anyway`), and each item
/// added to `state` or refused alone. `require_covered`: an error when the setup covers none of
/// the bodies asked for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_setup(
    s: &Session,
    cmd: &str,
    setup: &IntentSetup,
    world: &ModelState,
    state: &mut ModelState,
    format: solidcraft_io::Format,
    named: &[String],
    anyway: bool,
    require_covered: bool,
) -> Result<Applied> {
    for name in named {
        if world.body(name).is_none() {
            return Err(bad(cmd, format!("no body `{name}`")));
        }
    }
    let covered: Vec<String> = world
        .bodies
        .iter()
        .filter(|b| setup.target.includes(b.definition_name()) && (named.is_empty() || named.contains(&b.name)))
        .map(|b| b.name.clone())
        .collect();
    if covered.is_empty() && require_covered {
        return Err(bad(cmd, "the setup covers none of the bodies asked for"));
    }
    let entries = intent::report(&s.doc, world, setup, None).map_err(|e| bad(cmd, e))?;
    let lost: Vec<LeftOut> =
        intent::lost(&entries).into_iter().map(|e| left_out(&e.kind, &e.body, &e.target, e.status.reason().unwrap_or(intent::LOST_REASON))).collect();
    if !lost.is_empty() && !anyway {
        let names: Vec<String> =
            lost.iter().map(|d| format!("`{}` at `{}` on `{}`", d.kind, d.target.first().map_or("", String::as_str), d.body)).collect();
        return Err(bad(
            cmd,
            format!(
                "nothing was written: {} lost item(s) no longer find their face: {}; pass export_anyway: true to write the file without them",
                names.len(),
                names.join(", ")
            ),
        ));
    }
    // An empty list means every body to `apply_on_copy`; here it means none were covered.
    let added = if covered.is_empty() {
        intent::Added::default()
    } else {
        intent::apply_on_copy(&s.doc, state, &covered, format, setup).map_err(|e| bad(cmd, e))?
    };
    Ok(Applied { entries, covered, added, lost })
}

/// What an exporter's `manufacturing_intent` did to its copy.
#[derive(Default)]
pub(crate) struct ExportIntent {
    /// What was left out, refused or noted, for the reply's warnings.
    pub warnings: Vec<String>,
    /// Each added body with its host, so laying bodies on their print faces moves them together.
    pub hosts: Vec<(String, String)>,
}

/// `manufacturing_intent` and `export_anyway` as the exporters read them. `true` is for the
/// formats that carry geometry a printer or a machine reads: STL, 3MF and STEP.
pub(crate) fn export_flags(cmd: &str, p: &Value, format: solidcraft_io::Format) -> Result<(bool, bool)> {
    use solidcraft_io::Format;
    let flag = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    };
    let (on, anyway) = (flag("manufacturing_intent")?, flag("export_anyway")?);
    if on && !matches!(format, Format::StlBinary | Format::StlAscii | Format::ThreeMf | Format::ThreeMfTagged | Format::Step) {
        return Err(bad(cmd, "`manufacturing_intent` is for STL, 3MF and STEP: other formats take no intent"));
    }
    Ok((on, anyway))
}

/// Apply the active setup's intent to an exporter's copy when `on`. With no active setup (or one
/// with no process) the export is plain. `bodies` is the list the file will hold: empty means every
/// body, so it is filled in before the added bodies join it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn for_export(
    s: &Session,
    cmd: &str,
    on: bool,
    anyway: bool,
    world: &ModelState,
    state: &mut ModelState,
    format: solidcraft_io::Format,
    bodies: &mut Vec<String>,
) -> Result<ExportIntent> {
    let Some(setup) = s.doc.active_setup().filter(|x| on && !x.process.is_none()).cloned() else { return Ok(ExportIntent::default()) };
    let Applied { added, .. } = apply_setup(s, cmd, &setup, world, state, format, &*bodies, anyway, false)?;
    if !added.names.is_empty() && bodies.is_empty() {
        *bodies = world.bodies.iter().map(|b| b.name.clone()).collect();
    }
    bodies.extend(added.names.iter().cloned());
    Ok(ExportIntent { warnings: added.warnings, hosts: added.hosts })
}

fn setup_export(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_io::Format;
    let cmd = "intent.setup.export";
    let path = crate::params::str_(p, "path").ok_or_else(|| bad(cmd, "give `path`"))?.to_string();
    let Some(setup) = setup_arg(cmd, s, p)? else { return Err(bad(cmd, "the design has no active setup: give `setup`")) };
    let format = match p.get("format") {
        None | Some(Value::Null) => {
            let ext = std::path::Path::new(&path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            match ext.as_str() {
                "stl" => Format::StlBinary,
                "3mf" => Format::ThreeMf,
                "step" | "stp" => Format::Step,
                _ => return Err(bad(cmd, "give `format` (stl, stla, 3mf or step) or a path ending in .stl, .3mf, .step or .stp")),
            }
        }
        Some(Value::String(f)) => match f.as_str() {
            "stl" => Format::StlBinary,
            "stla" => Format::StlAscii,
            "3mf" => Format::ThreeMf,
            "step" => Format::Step,
            _ => return Err(bad(cmd, "`format` must be stl, stla, 3mf or step")),
        },
        Some(_) => return Err(bad(cmd, "`format` must be stl, stla, 3mf or step")),
    };
    let anyway = match p.get("export_anyway") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`export_anyway` must be true or false")),
    };
    let named = string_list(cmd, p, "bodies")?;
    solidcraft_io::vfs::check(&path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let world = s.world_state()?;
    let mut state = s.doc.painted(&world);
    let Applied { entries, covered, added, lost } = apply_setup(s, cmd, &setup, &world, &mut state, format, &named, anyway, true)?;
    let mut listed = covered.clone();
    listed.extend(added.names.iter().cloned());
    let name = std::path::Path::new(&path)
        .file_stem()
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("{} ({})", s.doc.name, setup.name));
    let (bytes, notes) =
        solidcraft_io::export_with_parts_noted(&state, &listed, &[], format, &name, &s.doc.metadata, solidcraft_io::MeshQuality::Standard, None)?;
    solidcraft_io::vfs::write(&path, &bytes).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    let mut warnings = added.warnings.clone();
    warnings.extend(bridge_mesh_notes(notes, &added.names));
    if format == Format::Step && !s.doc.occurrences.is_empty() {
        warnings.push("the design has components: the file holds the bodies as placed, not the assembly".to_string());
    }
    let applied =
        entries.iter().filter(|e| e.active && e.suggestion.is_some() && covered.contains(&e.instance)).count().saturating_sub(added.skipped.len());
    reply(SetupExportResult {
        path,
        bytes: bytes.len(),
        setup: setup.id,
        applied,
        skipped: added.skipped.iter().map(|k| left_out(&k.kind, &k.body, &k.target, &k.reason)).collect(),
        lost,
        warnings,
        param_warnings: Vec::new(),
    })
}

/// The mesh notes of an export, with those about the bodies the intent added put in the user's
/// words. A note such as "its shaping stopped at a bound (Points) with the 25° asked reached" is
/// the mesher's own and says the face is fine, so it is dropped; any other note about an added
/// body says only that its mesh falls a little short of the quality asked. Kernel text is never
/// passed on for them.
fn bridge_mesh_notes(notes: Vec<String>, added: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for note in notes {
        let Some(name) = added.iter().find(|n| note.strip_prefix(n.as_str()).is_some_and(|rest| rest.starts_with(": "))) else {
            out.push(note);
            continue;
        };
        if note.contains("asked reached") {
            continue;
        }
        let line = format!("`{name}`: its mesh is a little coarser than the quality asked for; the print is not affected");
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.list";
    let setup = setup_arg(cmd, s, p)?;
    let kind = kind_arg(cmd, p)?;
    let world = s.world_state()?;
    let found = report(s, cmd, &world, setup.as_ref(), kind.as_deref())?;
    reply(result(s, setup.as_ref(), &found))
}

fn detect(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.detect";
    let setup = setup_arg(cmd, s, p)?;
    let kind = kind_arg(cmd, p)?;
    let names = string_list(cmd, p, "bodies")?;
    let world = s.world_state()?;
    for name in &names {
        if world.body(name).is_none() {
            return Err(bad(cmd, format!("no body `{name}`")));
        }
    }
    let found: Vec<Entry> = report(s, cmd, &world, setup.as_ref(), kind.as_deref())?
        .into_iter()
        .filter(|f| f.detected && (names.is_empty() || names.contains(&f.instance)))
        .collect();
    reply(result(s, setup.as_ref(), &found))
}

/// The value change `value` asks for, for kind `kind` (which says the modes it takes one in).
fn value_change(cmd: &str, p: &Value, kind: &str) -> Result<ValueChange> {
    let v = match p.get("value") {
        None | Some(Value::Null) => return Ok(ValueChange::Keep),
        Some(v) => v,
    };
    let mode = mode_arg(cmd, v, "mode")?.ok_or_else(|| bad(cmd, "`value` needs its `mode`"))?;
    let Some(k) = intent::kind(kind).filter(|k| k.value_modes().contains(&mode)) else {
        return Err(bad(cmd, format!("the kind `{kind}` takes no value in the {} mode", mode.name())));
    };
    let number = v.get("number").filter(|x| !x.is_null());
    let text = v.get("text").filter(|x| !x.is_null());
    let flag = v.get("flag").filter(|x| !x.is_null());
    match (number, text, flag) {
        (None, None, None) => Ok(ValueChange::Clear(mode)),
        (Some(n), None, None) => {
            let n = n.as_f64().and_then(crate::params::finite).ok_or_else(|| bad(cmd, "`value.number` must be a finite number"))?;
            let v = IntentValue::Number { value: n };
            k.check_value(mode, &v).map_err(|e| bad(cmd, e))?;
            Ok(ValueChange::Set(mode, v))
        }
        (None, Some(t), None) => {
            let t = t.as_str().ok_or_else(|| bad(cmd, "`value.text` must be text"))?;
            let v = IntentValue::Text { value: t.to_string() };
            k.check_value(mode, &v).map_err(|e| bad(cmd, e))?;
            Ok(ValueChange::Set(mode, v))
        }
        (None, None, Some(f)) => {
            let f = f.as_bool().ok_or_else(|| bad(cmd, "`value.flag` must be true or false"))?;
            let v = IntentValue::Flag { value: f };
            k.check_value(mode, &v).map_err(|e| bad(cmd, e))?;
            Ok(ValueChange::Set(mode, v))
        }
        _ => Err(bad(cmd, "give one of `value.number`, `value.text` and `value.flag`")),
    }
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.set";
    let name = crate::params::str_(p, "body").ok_or_else(|| bad(cmd, "give `body`"))?;
    let Some(setup) = setup_arg(cmd, s, p)? else {
        return Err(bad(cmd, "the design has no active setup, so no kind has anything to say: add one with intent.setup.add, or pass `setup`"));
    };
    let mode = setup.process;
    let kind = kind_arg(cmd, p)?;
    let world = s.world_state()?;
    let body = world.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
    let key = body.definition_name().to_string();
    let found = report(s, cmd, &world, Some(&setup), kind.as_deref())?;
    let face = crate::params::str_(p, "face");
    let at = match p.get("point") {
        None | Some(Value::Null) => None,
        Some(v) => Some(crate::params::vec3(v).ok_or_else(|| bad(cmd, "`point` must be [x, y, z] of numbers"))?),
    };
    let target = match (face, at) {
        (Some(face), None) => found.iter().find(|f| f.body == key && f.target.first().is_some_and(|t| t == face)),
        (None, Some(point)) => {
            // The faces that hold the point, decided on the exact faces: a pick on the circle where
            // the wall meets the step lands on both.
            let mut faces = solidcraft_doc::appearance::faces_within(body, point, 1e-3 * (1.0 + body.body.size()));
            faces.extend(solidcraft_doc::appearance::face_index_at(body, point));
            found.iter().find(|f| f.instance == name && f.suggestion.as_ref().is_some_and(|x| x.faces.iter().any(|i| faces.contains(i))))
        }
        _ => return Err(bad(cmd, "give `face` or `point`, one of them")),
    };
    let wants_on = crate::params::str_(p, "state") == Some("on");
    // `auto` at a circle the person once set (and no rule finds) also reads the pick, so it can say
    // the thing now follows detection instead of refusing.
    let wants_auto = crate::params::str_(p, "state") == Some("auto");
    let mut warnings: Vec<String> = Vec::new();
    // Where no rule finds a thing, `on` at a picked point takes what was picked (a kind that can
    // build it from the pick, as print bridges do from a circular edge), and says so.
    let picked = match (target, at) {
        (None, Some(point)) if wants_on || wants_auto => {
            let cx = intent::Ctx::of(&s.doc, &world, &setup);
            let faces =
                intent::kinds().into_iter().filter(|k| kind.as_deref().is_none_or(|id| id == k.id()) && k.modes().contains(&mode)).find_map(|k| {
                    let faces = k.pick_edge(&cx, body, [point.x, point.y, point.z])?;
                    k.restore(&cx, body, &faces).map(|_| (k.id().to_string(), faces))
                });
            if faces.is_some() && wants_on {
                warnings.push("no rule finds anything to bridge at that edge: the floor uses the circle you picked".to_string());
            }
            faces
        }
        _ => None,
    };
    if target.is_none() && picked.is_none() {
        let why = if mode.is_none() {
            ""
        } else if wants_on {
            "no rule of any kind finds anything at that face in this mode, and the pick is not on a circular edge to use"
        } else {
            "no rule of any kind finds anything at that face in this mode"
        };
        return Err(bad(cmd, format!("no manufacturing intent there: {why}")));
    }
    let (kind_id, faces, current) = match (target, picked) {
        (_, Some((kind_id, faces))) => (kind_id, faces, IntentState::Auto),
        (Some(t), None) => (t.kind.clone(), t.target.clone(), t.state),
        (None, None) => return Err(bad(cmd, "no manufacturing intent there")),
    };
    let next = match crate::params::str_(p, "state").unwrap_or("toggle") {
        "toggle" if p.get("state").is_none_or(Value::is_null) && (p.get("visible").is_some() || p.get("value").is_some()) => current,
        "toggle" => current.next(),
        other => IntentState::parse(other).ok_or_else(|| bad(cmd, "`state` must be auto, on, off or toggle"))?,
    };
    // A saved choice for a thing the search no longer finds can be turned on only where the kind
    // can build it again from what it holds (a picked circle).
    if next == IntentState::On && target.is_some_and(|t| t.suggestion.is_none()) {
        let cx = intent::Ctx::of(&s.doc, &world, &setup);
        let rebuilt =
            intent::kind(&kind_id).zip(world.bodies.iter().find(|b| b.definition_name() == key)).and_then(|(k, b)| k.restore(&cx, b, &faces));
        if rebuilt.is_none() {
            return Err(bad(
                cmd,
                format!(
                    "no `{kind_id}` rule finds anything at `{}` now, so `on` is refused: nothing is guessed. Pick the circular edge itself to use that circle, or use `off` or `auto` to forget the saved choice",
                    faces.first().map_or("", String::as_str)
                ),
            ));
        }
    }
    let visible = match p.get("visible") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(bad(cmd, "`visible` must be true or false")),
    };
    let change = value_change(cmd, p, &kind_id)?;
    let first = faces.first().cloned().unwrap_or_default();
    s.doc_mut().set_intent_item(&kind_id, &key, &faces, next, change, visible).map_err(|e| bad(cmd, e.to_string()))?;
    let world = s.world_state()?;
    let now = report(s, cmd, &world, Some(&setup), Some(&kind_id))?;
    let out = match now.iter().find(|f| f.body == key && f.target.first().is_some_and(|t| *t == first)) {
        Some(f) => item(f),
        // Auto on something no rule finds forgets the saved choice and leaves nothing to report:
        // the reply says the thing now follows detection (and detection finds nothing there).
        None if next == IntentState::Auto => {
            warnings.push("the choice is forgotten and no rule finds anything there, so nothing is listed for it now".to_string());
            ItemOut {
                kind: kind_id,
                body: name.to_string(),
                variant: None,
                target: faces,
                state: IntentState::Auto.name().to_string(),
                visible: true,
                detected: false,
                active: false,
                status: "lost".to_string(),
                reason: Some(intent::LOST_REASON.to_string()),
                fits_mm: None,
                at: None,
                radius_mm: None,
                style: None,
            }
        }
        None => return Err(bad(cmd, "the item is gone")),
    };
    reply(SetResult { item: out, param_warnings: warnings })
}

/// `intent.move_from_hole`: an older design's bridged counterbore gives its printing layers to
/// manufacturing intent, on purpose. The flag is cleared (the model loses the layers it had cut)
/// and each of the feature's holes gets a print bridge, on, criss-cross, in an FDM setup.
fn move_from_hole(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "intent.move_from_hole";
    let id = super::edit::feature_id(s, p.get("feature"), cmd)?;
    let Some(feature) = s.doc.feature(id) else { return Err(bad(cmd, format!("no feature {id}"))) };
    let was = feature.kind.clone();
    let solidcraft_doc::FeatureKind::Hole { hole: solidcraft_doc::HoleKind::Counterbore { bridge: Some(layer), .. }, .. } = &was else {
        return Err(bad(
            cmd,
            "this is not a counterbore hole with a printing bridge: only an older design's counterbore has one, and a new bridge is set with intent.set",
        ));
    };
    let layer_mm = s.doc.eval(layer, solidcraft_doc::expr::Kind::Length).map_err(|e| bad(cmd, format!("the hole's bridge layer: {e}")))?;
    FdmSettings::check([0.0, 0.0, 1.0], layer_mm).map_err(|e| bad(cmd, format!("the hole's bridge layer is not a layer height: {e}")))?;
    let before_intent = s.doc.manufacturing_intent.clone();
    let mut warnings: Vec<String> = Vec::new();
    // The setup: the active one when it prints, else the first FDM setup, else a new "Print".
    let intent = &s.doc.manufacturing_intent;
    let existing =
        intent.active().filter(|x| x.process == FabricationMode::Fdm).or_else(|| intent.setups.iter().find(|x| x.process == FabricationMode::Fdm));
    let existing = existing.map(|x| (x.id.clone(), x.profile.layer_height));
    let setup_id = match existing {
        Some((id, height)) => {
            if (height - layer_mm).abs() > 1e-9 {
                warnings.push(format!(
                    "the setup's layer height is {height} mm and the hole's bridge layer was {layer_mm} mm: the layers follow the setup now"
                ));
            }
            id
        }
        None => {
            let name = if intent.setups.iter().any(|x| x.name == "Print") { "Print (hole bridge)" } else { "Print" };
            let profile = FdmSettings { layer_height: layer_mm, ..FdmSettings::default() };
            s.doc_mut().add_setup(name, FabricationMode::Fdm, SetupTarget::Design, profile).map_err(|e| bad(cmd, e.to_string()))?
        }
    };
    s.doc_mut().set_active_setup(Some(&setup_id)).map_err(|e| bad(cmd, e.to_string()))?;
    // The flag goes; the model is rebuilt without the layers, and the intent finds the hole's step.
    if let Some(f) = s.doc_mut().feature_mut(id)
        && let solidcraft_doc::FeatureKind::Hole { hole: solidcraft_doc::HoleKind::Counterbore { bridge, .. }, .. } = &mut f.kind
    {
        *bridge = None;
    }
    s.refresh();
    let done = (|| -> Result<Vec<Entry>> {
        let setup = s.doc.manufacturing_intent.setup(&setup_id).cloned().ok_or_else(|| bad(cmd, "the setup is gone"))?;
        let world = s.world_state()?;
        // Every body the hole cuts is looked at, not only the ones the setup covers: the flag
        // took the layers out of all of them. The kind's own search is asked, not the report: the
        // report lists at most the item limit, and a body past it must still be seen.
        let whole = IntentSetup { target: SetupTarget::Design, ..setup.clone() };
        let kind = intent::kind("print_bridge").ok_or_else(|| bad(cmd, "the print bridge kind is not there"))?;
        let prefix = format!("F{id}:");
        let mine: Vec<intent::Suggestion> = kind
            .detect(&intent::Ctx::of(&s.doc, &world, &whole))
            .map_err(|e| bad(cmd, e))?
            .into_iter()
            .filter(|f| f.target.first().is_some_and(|t| t.starts_with(&prefix)))
            .collect();
        if mine.is_empty() {
            return Err(bad(cmd, "no print bridge is found at the hole once its layers are taken out of the model: nothing was changed"));
        }
        // Read the hole's own result, before later features or placements. A changed exact
        // body is a cut even when bridge detection cannot name a finding on it.
        let at = s.model.results.iter().position(|r| r.id == id).ok_or_else(|| bad(cmd, "the hole result is gone"))?;
        let result = s.model.results.get(at).ok_or_else(|| bad(cmd, "the hole result is gone"))?;
        let input = at.checked_sub(1).and_then(|i| s.model.results.get(i));
        let cut: Vec<String> = result
            .state
            .bodies
            .iter()
            .filter(|b| {
                !b.body.is_mesh()
                    && input.is_none_or(|r| {
                        r.state.bodies.iter().find(|old| old.name == b.name).is_none_or(|old| !old.body.same_shape(&b.body))
                    })
            })
            .map(|b| b.definition_name().to_string())
            .collect();
        let mut left: Vec<&str> =
            mine.iter().map(|e| e.body.as_str()).chain(cut.iter().map(String::as_str)).filter(|b| !setup.target.includes(b)).collect();
        left.sort_unstable();
        left.dedup();
        if !left.is_empty() {
            return Err(bad(
                cmd,
                format!(
                    "the hole also cuts {}, which the setup does not cover, and it would lose its printing layers with no print bridge: use a setup for the whole design; nothing was changed",
                    left.iter().map(|b| format!("`{b}`")).collect::<Vec<_>>().join(", ")
                ),
            ));
        }
        let value = ValueChange::Set(FabricationMode::Fdm, IntentValue::Text { value: "criss_cross".into() });
        for e in &mine {
            s.doc_mut()
                .set_intent_item("print_bridge", &e.body, &e.target, IntentState::On, value.clone(), None)
                .map_err(|e| bad(cmd, e.to_string()))?;
        }
        let world = s.world_state()?;
        let now = report(s, cmd, &world, Some(&setup), Some("print_bridge"))?;
        Ok(now.into_iter().filter(|f| f.target.first().is_some_and(|t| t.starts_with(&prefix))).collect())
    })();
    let items = match done {
        Ok(items) => items,
        Err(e) => {
            // The command refuses whole: the hole keeps its layers and the setups are as they were.
            let doc = s.doc_mut();
            doc.manufacturing_intent = before_intent;
            if let Some(f) = doc.feature_mut(id) {
                f.kind = was;
            }
            s.refresh();
            return Err(e);
        }
    };
    let setup = s.doc.manufacturing_intent.setup(&setup_id).map(|x| setup_out(&s.doc, x)).ok_or_else(|| bad(cmd, "the setup is gone"))?;
    reply(MoveFromHoleResult { feature: id, layer_mm, setup, items: items.iter().map(item).collect(), shows_intent: true, param_warnings: warnings })
}

#[cfg(test)]
#[path = "intent_tests.rs"]
mod tests;

//! Decoding a file with cadmpeg's registry into its neutral model (CADIR), under caps for hostile
//! input, and the clean-up the model gets before its bodies are read: the model validated (a FreeCAD compound's loose edges and points left out where they
//! alone make it invalid), and the program an IGES file names as its writer.

use std::io::Cursor;

use cadmpeg_core::CodecError;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceLimits, View, WholeInput};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::validate::validate_neutral_for_decode;

use crate::{DEFAULT_MAX_BYTES, ExchangeError, Format};

/// Leading bytes inspected before probing archive structure or whole-input detection.
const DETECTION_PREFIX_LEN: usize = 128 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeCodec {
    Creo,
    Fcstd,
    Rhino,
    Step,
    Iges,
    Usd,
}

const CODECS: [NativeCodec; 6] = [NativeCodec::Creo, NativeCodec::Fcstd, NativeCodec::Rhino, NativeCodec::Step, NativeCodec::Iges, NativeCodec::Usd];

impl NativeCodec {
    fn id(self) -> &'static str {
        match self {
            Self::Creo => "creo",
            Self::Fcstd => "fcstd",
            Self::Rhino => "rhino",
            Self::Step => "step",
            Self::Iges => "iges",
            Self::Usd => "usd",
        }
    }

    fn detect_prefix(self, ctx: &DecodeContext<'_>, view: View<'_>) -> Result<Confidence, CodecError> {
        match self {
            Self::Creo => cadmpeg_codec_creo::CreoCodec.detect(ctx, view),
            Self::Fcstd => cadmpeg_codec_freecad::FcstdCodec.detect(ctx, view),
            Self::Rhino => cadmpeg_codec_rhino::RhinoCodec.detect(ctx, view),
            Self::Step => cadmpeg_codec_step::StepCodec::default().detect(ctx, view),
            Self::Iges => cadmpeg_codec_iges::IgesCodec.detect(ctx, view),
            Self::Usd => cadmpeg_codec_usd::UsdCodec.detect(ctx, view),
        }
    }

    fn detect_whole(self, ctx: &DecodeContext<'_>, whole: WholeInput<'_>) -> Result<Confidence, CodecError> {
        match self {
            Self::Creo => cadmpeg_codec_creo::CreoCodec.detect_whole(ctx, whole),
            Self::Fcstd => cadmpeg_codec_freecad::FcstdCodec.detect_whole(ctx, whole),
            Self::Rhino => cadmpeg_codec_rhino::RhinoCodec.detect_whole(ctx, whole),
            Self::Step => cadmpeg_codec_step::StepCodec::default().detect_whole(ctx, whole),
            Self::Iges => cadmpeg_codec_iges::IgesCodec.detect_whole(ctx, whole),
            Self::Usd => cadmpeg_codec_usd::UsdCodec.detect_whole(ctx, whole),
        }
    }

    fn decode(self, bytes: &[u8], options: &DecodeOptions) -> Result<DecodeResult, DecodeFailure> {
        let mut cursor = Cursor::new(bytes);
        match self {
            Self::Creo => cadmpeg_codec_creo::CreoCodec.decode(&mut cursor, options),
            Self::Fcstd => cadmpeg_codec_freecad::FcstdCodec.decode(&mut cursor, options),
            Self::Rhino => cadmpeg_codec_rhino::RhinoCodec.decode(&mut cursor, options),
            Self::Step => cadmpeg_codec_step::StepCodec::default().decode(&mut cursor, options),
            Self::Iges => cadmpeg_codec_iges::IgesCodec.decode(&mut cursor, options),
            Self::Usd => cadmpeg_codec_usd::UsdCodec.decode(&mut cursor, options),
        }
    }
}

fn forced_codec(ext: &str) -> Option<NativeCodec> {
    match ext {
        "creo" => Some(NativeCodec::Creo),
        "fcstd" => Some(NativeCodec::Fcstd),
        "rhino" | "3dm" => Some(NativeCodec::Rhino),
        "step" | "stp" => Some(NativeCodec::Step),
        "iges" | "igs" => Some(NativeCodec::Iges),
        "usd" => Some(NativeCodec::Usd),
        _ => None,
    }
}

enum DetectionOutcome {
    None,
    Detected(NativeCodec, Confidence),
    Ambiguous(Confidence),
}

fn rank_codecs(mut probe: impl FnMut(NativeCodec) -> Result<Confidence, CodecError>) -> Result<DetectionOutcome, CodecError> {
    let mut best = Confidence::No;
    let mut winner = None;
    let mut tied = false;
    for codec in CODECS {
        let conf = probe(codec)?;
        if conf == Confidence::No {
            continue;
        }
        if conf > best {
            best = conf;
            winner = Some(codec);
            tied = false;
        } else if conf == best {
            tied = true;
        }
    }
    Ok(match (winner, tied) {
        (Some(codec), false) => DetectionOutcome::Detected(codec, best),
        (Some(_), true) => DetectionOutcome::Ambiguous(best),
        (None, _) => DetectionOutcome::None,
    })
}

fn resolve_with_archive_probe(ctx: &DecodeContext<'_>, prefix: View<'_>, bytes: &[u8]) -> Result<DetectionOutcome, CodecError> {
    let initial = rank_codecs(|c| c.detect_prefix(ctx, prefix))?;
    let probe =
        matches!(initial, DetectionOutcome::None | DetectionOutcome::Detected(_, Confidence::Low) | DetectionOutcome::Ambiguous(Confidence::Low));
    if !probe {
        return Ok(initial);
    }
    let image = match cadmpeg_container::ArchiveSnapshot::detection_image(ctx, &mut Cursor::new(bytes)) {
        Ok(image) => image,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(initial),
    };
    let Some(image) = image else {
        return Ok(initial);
    };
    match rank_codecs(|c| c.detect_prefix(ctx, View::over_retained(&image)))? {
        DetectionOutcome::None => Ok(initial),
        resolved => Ok(resolved),
    }
}

fn resolve_seekable(ctx: &DecodeContext<'_>, prefix: View<'_>, bytes: &[u8]) -> Result<DetectionOutcome, CodecError> {
    let resolved = resolve_with_archive_probe(ctx, prefix, bytes)?;
    if matches!(resolved, DetectionOutcome::None)
        && let Some(whole) = WholeInput::of_source(prefix, &mut Cursor::new(bytes))?
    {
        match rank_codecs(|c| c.detect_whole(ctx, whole))? {
            DetectionOutcome::None => Ok(DetectionOutcome::None),
            other => Ok(other),
        }
    } else {
        Ok(resolved)
    }
}

/// Caps for hostile input: cadmpeg's tight `service` profile, its caps scaled with the size limit
/// `limit` (never below `service`) and that limit on the input. The service profile already admits a detailed part's 8 million entities:
/// cadmpeg 0.6.3 dropped the collection-item budget that refused one at a million (#1783)
/// and the work-unit budget that went with it.
pub(crate) fn policy(limit: u64) -> DecodePolicy {
    let service = ResourceLimits::service();
    // Scaled with the limit, or a file it lets in is still refused by a default-sized cap.
    let scale = |cap: u64| {
        let scaled = u128::from(cap) * u128::from(limit) / u128::from(DEFAULT_MAX_BYTES);
        u64::try_from(scaled).unwrap_or(u64::MAX).max(cap)
    };
    DecodePolicy {
        limits: ResourceLimits {
            max_input_bytes: limit,
            max_decompressed_bytes_total: scale(service.max_decompressed_bytes_total),
            max_decompressed_bytes_per_expand: scale(service.max_decompressed_bytes_per_expand),
            max_retained_bytes: scale(service.max_retained_bytes),
            max_entities: scale(service.max_entities),
            ..service
        },
    }
}

/// The native codec that reads `bytes`: the format the contents state, else the one `ext`
/// names when the contents are not recognised (an empty `ext` asks the contents alone).
/// `None` when neither names a native codec.
fn detect(policy: &DecodePolicy, ext: &str, bytes: &[u8]) -> Result<Option<NativeCodec>, String> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy).map_err(|e| e.to_string())?;
    let prefix = bytes.get(..DETECTION_PREFIX_LEN).unwrap_or(bytes);
    let resolved = resolve_seekable(&ctx, View::over_retained(prefix), bytes).map_err(|e| e.to_string())?;
    ctx.finish_session().map_err(|e| e.to_string())?;
    Ok(match resolved {
        DetectionOutcome::Detected(codec, _) => Some(codec),
        DetectionOutcome::None | DetectionOutcome::Ambiguous(_) => forced_codec(ext),
    })
}

/// The format `bytes` are, from the contents alone: `None` when they are none of [`Format`]'s.
pub(crate) fn contents_format(bytes: &[u8]) -> Option<Format> {
    let codec = detect(&policy(DEFAULT_MAX_BYTES), "", bytes).ok()??;
    Format::of_codec(codec.id())
}

/// Decode `bytes` (a file called `name`, extension `ext`) with the codec cadmpeg detects from the
/// bytes, else the one the extension names, if it is one of `accepted` (cadmpeg codec ids), under
/// the caps for `limit`. Returns the codec id and the decoded model.
pub(crate) fn decode(name: &str, ext: &str, bytes: &[u8], accepted: &[&str], limit: u64) -> Result<(String, DecodeResult), ExchangeError> {
    // Both the records and STEP routes validate the model they receive. A FreeCAD
    // file's saved solids must stand on their own if its history cannot rebuild
    // (for example a hole whose profile is a face rather than a sketch).
    decode_with_fcstd_depth(name, ext, bytes, accepted, limit, DecodeDepth::Geometry)
}

pub(crate) fn decode_with_fcstd_depth(
    name: &str,
    ext: &str,
    bytes: &[u8],
    accepted: &[&str],
    limit: u64,
    fcstd_depth: DecodeDepth,
) -> Result<(String, DecodeResult), ExchangeError> {
    let policy = policy(limit);
    let codec = detect(&policy, ext, bytes)
        .map_err(|e| ExchangeError::Unreadable(format!("{name}: {e}")))?
        .ok_or_else(|| ExchangeError::WrongFormat(format!("{name}: unrecognised file contents")))?;
    let id = codec.id().to_string();
    if !accepted.contains(&id.as_str()) {
        return Err(ExchangeError::WrongFormat(format!("{name}: {id} files are not supported here")));
    }

    let without_empty_lists =
        (id == "fcstd").then(|| crate::fcstd_lists::without_empty_lists(bytes, policy.limits.max_decompressed_bytes_per_expand)).flatten();
    let bytes = without_empty_lists.as_deref().unwrap_or(bytes);
    let depth = if id == "fcstd" { fcstd_depth } else { DecodeDepth::Design };
    let options = DecodeOptions { demand: depth.into(), policy, strictness: Default::default() };
    let decoded = codec.decode(bytes, &options).map_err(|error| match error {
        DecodeFailure::Codec(codec) => decode_error(name, &id, codec, bytes, &options.policy),
        other => ExchangeError::Unreadable(format!("{name}: {other}")),
    })?;
    Ok((id, decoded))
}

pub(crate) fn decode_error(name: &str, id: &str, codec: cadmpeg_core::CodecError, bytes: &[u8], policy: &DecodePolicy) -> ExchangeError {
    use cadmpeg_core::decode::{LimitScope, ResourceDimension, ResourceFailure};
    let detail = format!("{name}: could not read this {id} file: {codec}");
    if let cadmpeg_core::CodecError::ResourceLimit(limit) = codec
        && limit.dimension == ResourceDimension::RetainedBytes
        && limit.reason == ResourceFailure::BudgetExceeded
        && limit.scope == LimitScope::Session
    {
        let required = limit.used.saturating_add(limit.additional);
        // Ask the codec for the allowance with just the policy cap raised. Its other
        // bound depends on the input length, even when the policy cap was hit first.
        let mut raised = *policy;
        raised.limits.max_retained_bytes = required;
        let arena = DecodeArena::new();
        if limit.limit == policy.limits.max_retained_bytes
            && DecodeContext::from_root_bytes(bytes, &arena, &raised).is_ok_and(|(ctx, _)| ctx.retained_bytes_available() >= required)
        {
            return ExchangeError::ImportMemory { detail, required };
        }
        return ExchangeError::Unreadable(format!("{detail}. The import setting cannot raise the memory allowance for this input size."));
    }
    ExchangeError::Unreadable(detail)
}

/// Mark hidden the shapes FreeCAD does not show though the file marks them visible, which the
/// import leaves out: a binder's (a `ShapeBinder` or `SubShapeBinder`: a reference copy of other
/// geometry for sketches to use), and a tool body's (a Body a PartDesign `Boolean` depends on,
/// other than the one that holds the Boolean: FreeCAD shows the Boolean's result, and its "show the tools" display mode is a view setting,
/// which the import does not follow). A tool an `App::Link` places is left as the file says:
/// hiding its shape would hide the linked copy too. cadmpeg 0.7.0 hides a PartDesign body's
/// members itself, a binder in a body among them, but not a binder outside one. A FreeCAD body's
/// id names its object (`fcstd:model:body#<object>:...`).
///
/// The Boolean's `Group` names its tools, but cadmpeg keeps properties only when it decodes a
/// design's history, so this reads each object's dependencies, which every decode keeps.
pub(crate) fn hide_unshown(ir: &mut CadIr) {
    use std::collections::{HashMap, HashSet};
    let Some(native) = ir.native.namespace("fcstd") else { return };
    let text = |r: &cadmpeg_ir::native::NativeRecord, field: &str| r.field(field).and_then(|v| v.as_str().map(str::to_string));
    let (mut hidden, mut linked) = (HashSet::new(), HashSet::new());
    // Each body's and each Boolean's dependencies.
    let (mut bodies, mut booleans) = (HashMap::new(), Vec::new());
    for object in native.arenas().get("objects").into_iter().flatten() {
        let (Some(kind), Some(name)) = (text(object, "type_name"), text(object, "name")) else { continue };
        // A dependency names its target object by name or by record id.
        let depends = || {
            let list = object.field("dependencies");
            let list = list.as_ref().and_then(|v| v.as_array()).into_iter().flatten().filter_map(|d| d.as_str());
            list.map(|d| d.rsplit_once('#').map_or(d, |(_, name)| name).to_string()).collect::<Vec<_>>()
        };
        if kind.ends_with("ShapeBinder") {
            hidden.insert(name);
        } else if kind == "PartDesign::Body" {
            bodies.insert(name, depends());
        } else if kind == "PartDesign::Boolean" {
            booleans.push((name, depends()));
        } else if kind == "App::Link" {
            linked.extend(depends());
        }
    }
    for (boolean, depends) in booleans {
        // A body depends on its members, and a Boolean on the body that holds it too.
        let tools = depends.into_iter().filter(|d| bodies.get(d).is_some_and(|members: &Vec<String>| !members.contains(&boolean)));
        hidden.extend(tools.filter(|tool| !linked.contains(tool)));
    }
    if hidden.is_empty() {
        return;
    }
    let object = |id: &str| id.strip_prefix("fcstd:model:body#").and_then(|rest| rest.split(':').next()).map(str::to_string);
    for body in &mut ir.geometry.bodies {
        if object(body.id.as_str()).is_some_and(|o| hidden.contains(&o)) {
            body.visible = Some(false);
        }
    }
}

/// Name each body of a FreeCAD file after its object's label (the name FreeCAD's tree shows), which
/// cadmpeg 0.7.13 reads but does not put on the body (#16160). A PartDesign Body's solid is the
/// Body object's own shape, so it takes the Body's label. A body that has a name keeps it, and an
/// object without a label leaves its body unnamed. A body's id names its object, as in
/// [`hide_unshown`].
pub(crate) fn name_freecad_bodies(ir: &mut CadIr) {
    let object = |id: &str| id.strip_prefix("fcstd:model:body#").and_then(|rest| rest.split(':').next()).map(str::to_string);
    let unnamed = |b: &cadmpeg_ir::topology::Body| b.name.as_deref().is_none_or(|n| n.trim().is_empty());
    let wanted: std::collections::HashSet<String> = ir.geometry.bodies.iter().filter(|b| unnamed(b)).filter_map(|b| object(b.id.as_str())).collect();
    if wanted.is_empty() {
        return;
    }
    let labels: std::collections::HashMap<String, String> = ir
        .native
        .namespace("fcstd")
        .and_then(|n| n.arenas().get("objects"))
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r.id().strip_prefix("fcstd:native:object#")?, r)))
        .filter(|(object, _)| wanted.contains(*object))
        .filter_map(|(object, r)| Some((object.to_string(), object_label(r.field("raw_xml")?.as_str()?)?)))
        .collect();
    for body in ir.geometry.bodies.iter_mut().filter(|b| unnamed(b)) {
        if let Some(label) = object(body.id.as_str()).and_then(|o| labels.get(&o)) {
            body.name = Some(label.clone());
        }
    }
}

/// The value of the `Label` property in `xml`, a FreeCAD object's element of `Document.xml`:
/// `<Property name="Label" type="App::PropertyString"><String value="..."/></Property>`. `None`
/// when there is none, it is blank or the XML cannot be read.
pub(crate) fn object_label(xml: &str) -> Option<String> {
    use quick_xml::events::{BytesStart, Event};
    let value = |e: &BytesStart, key: &str| {
        let a = e.try_get_attribute(key).ok()??;
        Some(a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()?.into_owned())
    };
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut in_label = false;
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) if e.name().as_ref() == b"Property" => in_label = value(&e, "name").is_some_and(|n| n == "Label"),
            Event::End(e) if e.name().as_ref() == b"Property" => in_label = false,
            Event::Start(e) | Event::Empty(e) if in_label && e.name().as_ref() == b"String" => {
                return value(&e, "value").map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// Fold each FreeCAD PartDesign Body back into the document, so a FreeCAD file's solids come in
/// as one component, as before cadmpeg 0.7.2: 0.7.2 makes each Body a definition of its own,
/// placed in the document by one occurrence. A definition the document places once that holds
/// only bodies, and that no look, mesh or layer names, gives its bodies to the document, its
/// placement put on each, and a drawing view of it shows its first body; anything else stays as
/// cadmpeg read it.
pub(crate) fn fold_freecad_bodies(ir: &mut CadIr) {
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::pmi::PmiTarget;
    use cadmpeg_ir::tessellation::Meshed;
    if ir.native.namespace("fcstd").is_none() {
        return;
    }
    // The document: the definition stored as the file, which no occurrence places.
    let placed_anywhere: std::collections::HashSet<&str> = ir.model.occurrences.iter().map(|o| o.prototype.as_str()).collect();
    let mut tops = ir
        .model
        .product_definitions
        .iter()
        .filter(|d| matches!(d.storage, cadmpeg_ir::products::Storage::File { .. }) && !placed_anywhere.contains(d.id.as_str()));
    let (Some(root), None) = (tops.next().map(|d| d.id.clone()), tops.next()) else { return };
    let placed = |ir: &CadIr, id: &str| ir.model.occurrences.iter().filter(|o| o.prototype.as_str() == id).count();
    let occurrences = ir.model.product_definitions.iter().find(|d| d.id == root).map(|d| d.occurrences.clone()).unwrap_or_default();
    for occurrence in occurrences {
        let Some(o) = ir.model.occurrences.iter().find(|o| o.id == occurrence) else { continue };
        let (definition, placement) = (o.prototype.clone(), o.transform);
        let Some(d) = ir.model.product_definitions.iter().find(|d| d.id == definition) else { continue };
        let lone = placed(ir, definition.as_str()) == 1
            && !d.bodies.is_empty()
            && d.occurrences.is_empty()
            && d.instance_bodies.is_empty()
            && d.representations.as_ref().is_none_or(Vec::is_empty);
        let named = ir.model.appearance_bindings.iter().any(|b| match &b.target.entity {
            AppearanceTarget::Occurrence(x) => *x == occurrence,
            AppearanceTarget::Definition(x) => *x == definition,
            _ => false,
        }) || ir.model.tessellations.iter().any(|t| matches!(&t.of, Meshed::Definition { definition: x, .. } if *x == definition))
            || ir.model.presentation_layers.iter().any(|l| {
                l.items.iter().any(|item| {
                    let path_hits = item.path.as_ref().is_some_and(|path| {
                        path.0.iter().any(|step| match &step.occurrence {
                            cadmpeg_ir::design::selection::StepRef::Occurrence(id) => *id == occurrence,
                            cadmpeg_ir::design::selection::StepRef::Native(name) => match &name.value {
                                cadmpeg_ir::design::names::NativeNameValue::Text(text) => {
                                    text.as_str().contains(definition.as_str()) || text.as_str().contains(occurrence.as_str())
                                }
                                _ => false,
                            },
                        })
                    });
                    let entity_hits = match &item.entity {
                        cadmpeg_ir::presentation::PresentationItem::Product { product } => *product == definition,
                        cadmpeg_ir::presentation::PresentationItem::Occurrence { occurrence: id } => *id == occurrence,
                        cadmpeg_ir::presentation::PresentationItem::Source { source_id } => {
                            source_id.as_str().contains(definition.as_str()) || source_id.as_str().contains(occurrence.as_str())
                        }
                        _ => false,
                    };
                    path_hits || entity_hits
                })
            });
        if !lone || named {
            continue;
        }
        let bodies = d.bodies.clone();
        let first = bodies.first().cloned();
        // Each body placed where the occurrence put it.
        let mut placed_bodies = Vec::with_capacity(bodies.len());
        for id in &bodies {
            let Some(b) = ir.geometry.bodies.iter().find(|b| b.id == *id) else { continue };
            let t = match (placement, b.transform) {
                (Some(p), Some(t)) => match p.compose(t) {
                    Ok(t) => Some(t),
                    Err(_) => break,
                },
                (Some(p), None) => Some(p),
                (None, t) => t,
            };
            placed_bodies.push((id.clone(), t));
        }
        if placed_bodies.len() != bodies.len() {
            continue;
        }
        for (id, t) in placed_bodies {
            if let Some(b) = ir.geometry.bodies.iter_mut().find(|b| b.id == id) {
                b.transform = t;
            }
        }
        if let Some(r) = ir.model.product_definitions.iter_mut().find(|d| d.id == root) {
            r.occurrences.retain(|x| *x != occurrence);
            r.bodies.extend(bodies);
        }
        ir.model.occurrences.retain(|x| x.id != occurrence);
        ir.model.product_definitions.retain(|d| d.id != definition);
        // A drawing view, or a note, of the Body shows its solid instead (#37556): one that still
        // named what is gone here would make the whole model invalid.
        let shown = ir.model.drawings.iter_mut().filter_map(|d| d.shows_mut()).flatten();
        for target in shown.chain(ir.model.pmi.iter_mut().flat_map(|a| &mut a.targets)) {
            let gone = match &target.entity {
                PmiTarget::Occurrence { occurrence: x } => *x == occurrence,
                PmiTarget::Product { product: x } => *x == definition,
                _ => false,
            };
            if gone && let Some(body) = &first {
                target.entity = PmiTarget::Body { body: body.clone() };
            }
        }
        for f in &mut ir.design.features {
            // The document's own features name no component.
            if f.component.as_ref() == Some(&definition) {
                f.component = None;
            }
        }
    }
}

/// What an import of file `name` says when the file holds drawings: they do not come in.
pub(crate) fn drawings_note(name: &str, ir: &CadIr) -> Option<String> {
    (!ir.model.drawings.is_empty()).then(|| format!("{name}: the file's drawings are not imported, only its parts"))
}

/// Validate the neutral model `ir` decoded from `bytes` (file `name`, `format`), as cadmpeg's
/// own conversion does, adding its findings to `warnings`. The loose edges and points a body
/// with faces also lists (a FreeCAD compound that holds a solid and, again, some of the solid's
/// own edges) are left out first, with a warning naming how many: the solids are what is
/// imported. cadmpeg 0.7.1 gives a listed edge a face runs along to the face, leaving its wire
/// shell empty; such a shell goes too, with what cadmpeg reports about its edges. An invalid
/// model is refused, naming its errors.
pub(crate) fn validated(name: &str, format: &str, ir: &mut CadIr, bytes: &[u8], limit: u64, warnings: &mut Vec<String>) -> Result<(), String> {
    let check = |ir: &CadIr| -> Result<cadmpeg_ir::report::check::ValidationReport, String> {
        let policy = policy(limit);
        let arena = DecodeArena::new();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, bytes.len() as u64).map_err(|e| e.to_string())?;
        let validation = validate_neutral_for_decode(&ctx, ir).map_err(|e| e.to_string())?;
        ctx.finish_session().map_err(|e| e.to_string())?;
        Ok(validation)
    };
    relink_unread_entries(ir);
    let left_out = drop_loose_shells(ir);
    if !left_out.is_empty() {
        let shells: std::collections::HashSet<&str> = ir.geometry.shells.iter().map(|s| s.id.as_str()).collect();
        warnings.retain(|w| {
            let shell = w.strip_prefix(WIRE_OWNERSHIP).and_then(|rest| rest.strip_prefix(": shell ")).and_then(|rest| rest.split(' ').next());
            shell.is_none_or(|shell| shells.contains(shell))
        });
        warnings.extend(left_out.iter().filter(|(_, n)| *n > 0).map(|(body, n)| {
            let body = body.as_deref().map_or_else(|| "a body".to_string(), |b| format!("body '{b}'"));
            format!(
                "{name}: {n} loose edges and points of {body} left out; the file lists them beside the body's faces, and only its solids are imported"
            )
        }));
    }
    group_open_shells(ir);
    // First: the window names only the first warning, and this one says that something is missing.
    warnings.splice(0..0, drawings_note(name, ir));
    let validation = check(ir)?;
    warnings.extend(validation.findings.iter().map(|f| format!("{}: {}", f.severity, f.message)));
    if !validation.is_ok() {
        let mut errors: Vec<&str> = Vec::new();
        for f in validation.findings.iter().filter(|f| f.severity >= cadmpeg_ir::report::Severity::Error) {
            if !errors.contains(&f.message.as_str()) {
                errors.push(&f.message);
            }
        }
        return Err(format!("{name}: the {format} model is invalid ({} errors: {})", validation.error_count(), errors.join("; ")));
    }
    Ok(())
}

/// Link each archive entry of a FreeCAD file that could not be read to the document. cadmpeg 0.7.12
/// links such an entry to its span of the archive, which it lists at `DecodeDepth::Design` only, so
/// at `DecodeDepth::Geometry` the check would refuse the whole file for a damaged preview picture.
/// What could not be read stays among the decode's warnings.
fn relink_unread_entries(ir: &mut CadIr) {
    let Some(arenas) = ir.native.namespace("fcstd").map(|n| n.arenas()) else { return };
    let Some(document) = arenas.get("document").and_then(|d| d.first()).map(|d| d.id().to_string()) else { return };
    let spans: std::collections::HashSet<&str> = arenas.get("physical_ledger").into_iter().flatten().map(|s| s.id()).collect();
    let unlinked = |links: serde_json::Value| {
        links.as_array().into_iter().flatten().filter_map(|l| l.as_str()).any(|l| l.starts_with("fcstd:native:archive-span#") && !spans.contains(l))
    };
    let unread: Vec<String> =
        arenas.get("unknowns").into_iter().flatten().filter(|r| r.field("links").is_some_and(unlinked)).map(|r| r.id().to_string()).collect();
    for id in unread {
        if let Ok(document) = cadmpeg_ir::ids::Identity::new(document.clone()) {
            // An entry that cannot be linked is left for the check to name.
            let _ = cadmpeg_ir::unknown::part::link_committed(ir, "fcstd", &id, document);
        }
    }
}

/// cadmpeg's loss for an edge of a wire shell that a face's boundary owns as well.
const WIRE_OWNERSHIP: &str = "fcstd/topology.wire-ownership-retained";

/// Leave out of `ir` the shells without faces (wire edges and free vertices) of each body that
/// also has shells with faces, with the edges and points only they held, and the regions left
/// with no shell, and say what each body touched is then: for each, its name and how many loose
/// edges and points went.
fn drop_loose_shells(ir: &mut CadIr) -> Vec<(Option<String>, usize)> {
    use std::collections::HashSet;
    let g = &mut ir.geometry;
    // CADIR states a face's shell: a shell with faces is one some face names.
    let faced: HashSet<String> = g.faces.iter().map(|f| f.shell.as_str().to_string()).collect();
    let faced_regions: HashSet<&str> = g.shells.iter().filter(|s| faced.contains(s.id.as_str())).map(|s| s.region.as_str()).collect();
    let solid_bodies: HashSet<String> =
        g.regions.iter().filter(|r| faced_regions.contains(r.id.as_str())).map(|r| r.body.as_str().to_string()).collect();
    let in_solid_body: HashSet<String> =
        g.regions.iter().filter(|r| solid_bodies.contains(r.body.as_str())).map(|r| r.id.as_str().to_string()).collect();
    let loose = |s: &cadmpeg_ir::topology::Shell| !faced.contains(s.id.as_str()) && in_solid_body.contains(s.region.as_str());
    let gone: HashSet<String> = g.shells.iter().filter(|s| loose(s)).map(|s| s.id.as_str().to_string()).collect();
    if gone.is_empty() {
        return Vec::new();
    }
    let members: std::collections::HashMap<&str, usize> = g
        .shells
        .iter()
        .filter(|s| gone.contains(s.id.as_str()))
        .map(|s| (s.id.as_str(), s.wire_edges().count() + s.free_vertices().count()))
        .collect();
    let mut per_body: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for r in g.regions.iter().filter(|r| r.stated_shells().any(|s| gone.contains(s.as_str()))) {
        *per_body.entry(r.body.as_str().to_string()).or_default() += r.stated_shells().filter_map(|s| members.get(s.as_str())).sum::<usize>();
    }
    let gone_shells = g.shells.iter().filter(|s| gone.contains(s.id.as_str()));
    let wire_edges: HashSet<String> = gone_shells.clone().flat_map(|s| s.wire_edges()).map(|e| e.as_str().to_string()).collect();
    let mut points: HashSet<String> = gone_shells.flat_map(|s| s.free_vertices()).map(|v| v.as_str().to_string()).collect();
    g.shells.retain(|s| !gone.contains(s.id.as_str()));
    // What only those shells held: their edges no face runs along, and the points no edge,
    // face or other shell still uses.
    let faced_edges: HashSet<&str> = g.coedges.iter().map(|c| c.edge.as_str()).collect();
    let lone = |e: &cadmpeg_ir::topology::Edge| wire_edges.contains(e.id.as_str()) && !faced_edges.contains(e.id.as_str());
    points.extend(g.edges.iter().filter(|e| lone(e)).flat_map(|e| e.vertices().map(|v| v.as_str().to_string()).collect::<Vec<_>>()));
    let lone_edges: HashSet<String> = g.edges.iter().filter(|e| lone(e)).map(|e| e.id.as_str().to_string()).collect();
    g.edges.retain(|e| !lone_edges.contains(e.id.as_str()));
    let used: HashSet<&str> = g
        .edges
        .iter()
        .flat_map(|e| e.vertices().map(|v| v.as_str()))
        .chain(g.loops.iter().flat_map(|l| l.vertices().map(|v| v.as_str())))
        .chain(g.shells.iter().flat_map(|s| s.free_vertices().map(|v| v.as_str())))
        .collect();
    let lone_points: HashSet<String> = points.into_iter().filter(|v| !used.contains(v.as_str())).collect();
    g.vertices.retain(|v| !lone_points.contains(v.id.as_str()));
    for r in &mut g.regions {
        r.retain_stated_shells(|s| !gone.contains(s.as_str()));
    }
    let regions_before: HashSet<String> = g.regions.iter().map(|r| r.id.as_str().to_string()).collect();
    g.regions.retain(|r| r.stated_shells().next().is_some());
    // The names of what went go with it (cadmpeg 0.7.1 names the current geometry's entities).
    let mut removed: HashSet<String> = regions_before;
    removed.retain(|r| !g.regions.iter().any(|x| x.id.as_str() == r));
    removed.extend(gone.iter().cloned().chain(lone_edges.iter().cloned()).chain(lone_points.iter().cloned()));
    let names: std::collections::BTreeMap<_, _> =
        ir.design.names.entries().iter().filter(|(entity, _)| !removed.contains(entity.id())).map(|(e, n)| (e.clone(), n.clone())).collect();
    ir.design.names = names.into();
    let g = &mut ir.geometry;
    // What the body is without them: a solid where each shell it keeps is closed, every edge
    // with a curve used twice in it, else a sheet.
    let closed = |shell: &str| {
        let faces: HashSet<&str> = g.faces.iter().filter(|f| f.shell.as_str() == shell).map(|f| f.id.as_str()).collect();
        let loops: HashSet<&str> = g.loops.iter().filter(|l| faces.contains(l.face.as_str())).map(|l| l.id.as_str()).collect();
        let mut uses: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for c in g.coedges.iter().filter(|c| loops.contains(c.owner_loop.as_str())) {
            *uses.entry(c.edge.as_str()).or_default() += 1;
        }
        let curved = |e: &str| g.edges.iter().find(|x| x.id.as_str() == e).is_some_and(|x| x.carrier.curve().is_some());
        !uses.is_empty() && uses.iter().all(|(e, n)| *n == 2 || !curved(e))
    };
    let kinds: Vec<(String, cadmpeg_ir::topology::BodyKind)> = per_body
        .keys()
        .map(|b| {
            let solid = g.regions.iter().filter(|r| r.body.as_str() == b).flat_map(|r| r.stated_shells()).all(|s| closed(s.as_str()));
            (b.clone(), if solid { cadmpeg_ir::topology::BodyKind::Solid } else { cadmpeg_ir::topology::BodyKind::Sheet })
        })
        .collect();
    for (b, kind) in kinds {
        if let Some(body) = g.bodies.iter_mut().find(|x| x.id.as_str() == b) {
            body.kind = kind;
        }
    }
    let name = |id: &str| g.bodies.iter().find(|b| b.id.as_str() == id).and_then(|b| b.name.clone());
    per_body.into_iter().map(|(b, n)| (name(&b), n)).collect()
}

use solidcraft_kernel::api::record::brep::MAX_SHELLS;

/// The largest distance between two faces of a FreeCAD object that the file is taken at its word
/// for, in millimetres: what the STEP reader takes at most of a file's uncertainty.
const MOST_FACE_ACCURACY: f64 = 1.0;

/// Put the open faces and shells of each FreeCAD object into one region. cadmpeg gives every child
/// of a compound shape a region of its own, and a region is imported as one body, so an object
/// that is a whole part as a group of its faces came in as one body per face (#46170). A solid and
/// a closed shell of the object keep their own region, and objects are never put together. Nor are
/// more loose shells than a body may have, unless their corners show that they meet.
fn group_open_shells(ir: &mut CadIr) {
    use std::collections::{HashMap, HashSet};
    if ir.native.namespace("fcstd").is_none() {
        return;
    }
    let open = open_shells(ir);
    let g = &ir.geometry;
    let bodies: HashMap<&str, &str> = g.regions.iter().flat_map(|r| r.stated_shells().map(|s| (s.as_str(), r.body.as_str()))).collect();
    let mut loose: HashMap<&str, usize> = HashMap::new();
    for body in open.iter().filter_map(|s| bodies.get(s.as_str())) {
        *loose.entry(body).or_default() += 1;
    }
    loose.retain(|_, shells| *shells > MAX_SHELLS);
    let scattered: HashSet<String> =
        loose.into_keys().filter(|body| groups_by_corner(ir, |s| bodies.get(s) == Some(body)) > MAX_SHELLS).map(str::to_string).collect();
    // Each region to go, by the one that takes its shells: the object's first.
    let mut first: HashMap<&str, &cadmpeg_ir::ids::RegionId> = HashMap::new();
    let mut into: HashMap<String, cadmpeg_ir::ids::RegionId> = HashMap::new();
    for region in &g.regions {
        let mut shells = region.stated_shells().peekable();
        if region.unstated.is_some()
            || scattered.contains(region.body.as_str())
            || shells.peek().is_none()
            || !shells.all(|s| open.contains(s.as_str()))
        {
            continue;
        }
        if let Some(taker) = first.get(region.body.as_str()) {
            into.insert(region.id.as_str().to_string(), (*taker).clone());
        } else {
            first.insert(region.body.as_str(), &region.id);
        }
    }
    if into.is_empty() {
        return;
    }
    let mut moved: HashMap<String, Vec<cadmpeg_ir::ids::ShellId>> = HashMap::new();
    for region in &g.regions {
        if let Some(taker) = into.get(region.id.as_str()) {
            moved.entry(taker.as_str().to_string()).or_default().extend(region.stated_shells().cloned());
        }
    }
    let g = &mut ir.geometry;
    for shell in &mut g.shells {
        if let Some(taker) = into.get(shell.region.as_str()) {
            shell.region = taker.clone();
        }
    }
    for region in &mut g.regions {
        for shell in moved.remove(region.id.as_str()).into_iter().flatten() {
            region.push_shell(shell);
        }
    }
    g.regions.retain(|r| !into.contains_key(r.id.as_str()));
    // The names of the regions that went go with them, as in [`drop_loose_shells`].
    let gone: HashSet<&str> = into.keys().map(String::as_str).collect();
    let names: std::collections::BTreeMap<_, _> =
        ir.design.names.entries().iter().filter(|(entity, _)| !gone.contains(entity.id())).map(|(e, n)| (e.clone(), n.clone())).collect();
    ir.design.names = names.into();
}

/// How many groups the shells `of` says fall into, where shells with a corner at the same place are
/// one group.
fn groups_by_corner(ir: &CadIr, of: impl Fn(&str) -> bool) -> usize {
    use std::collections::HashMap;
    let g = &ir.geometry;
    let places: HashMap<&str, [u64; 3]> =
        g.points.iter().map(|p| (p.id.as_str(), p.position().coordinates().map(|c| (c.get() + 0.0).to_bits()))).collect();
    let corners: HashMap<&str, [u64; 3]> = g.vertices.iter().filter_map(|v| Some((v.id.as_str(), *places.get(v.point.as_str())?))).collect();
    let ends: HashMap<&str, Vec<[u64; 3]>> =
        g.edges.iter().map(|e| (e.id.as_str(), e.vertices().filter_map(|v| corners.get(v.as_str()).copied()).collect())).collect();
    // Shells and places are numbered as they come up, and joined where a shell has a place.
    let (mut shells, mut at): (HashMap<&str, usize>, HashMap<[u64; 3], usize>) = Default::default();
    let mut up: Vec<usize> = Vec::new();
    let root = |up: &mut [usize], mut k: usize| {
        while let Some(&above) = up.get(k).filter(|above| **above != k) {
            let next = up.get(above).copied().unwrap_or(above);
            if let Some(slot) = up.get_mut(k) {
                *slot = next;
            }
            k = next;
        }
        k
    };
    let mut groups = 0;
    for (shell, edge) in shell_edges(ir).filter(|(shell, _)| of(shell)) {
        let shell = *shells.entry(shell).or_insert_with(|| {
            groups += 1;
            up.push(up.len());
            up.len() - 1
        });
        for place in ends.get(edge).into_iter().flatten() {
            let place = *at.entry(*place).or_insert_with(|| {
                groups += 1;
                up.push(up.len());
                up.len() - 1
            });
            let (a, b) = (root(&mut up, shell), root(&mut up, place));
            if a != b {
                groups -= 1;
                if let Some(slot) = up.get_mut(a.max(b)) {
                    *slot = a.min(b);
                }
            }
        }
    }
    groups
}

/// The shells of `ir` that have faces and do not close: some edge with a curve is used other than
/// twice.
fn open_shells(ir: &CadIr) -> std::collections::HashSet<String> {
    use std::collections::{HashMap, HashSet};
    let mut uses: HashMap<(&str, &str), usize> = HashMap::new();
    let curved: HashSet<&str> = ir.geometry.edges.iter().filter(|e| e.carrier.curve().is_some()).map(|e| e.id.as_str()).collect();
    for (shell, edge) in shell_edges(ir).filter(|(_, edge)| curved.contains(edge)) {
        *uses.entry((shell, edge)).or_default() += 1;
    }
    uses.into_iter().filter(|(_, n)| *n != 2).map(|((shell, _), _)| shell.to_string()).collect()
}

/// Each use of an edge by a face of `ir`, with that face's shell.
fn shell_edges(ir: &CadIr) -> impl Iterator<Item = (&str, &str)> {
    let g = &ir.geometry;
    let shells: std::collections::HashMap<&str, &str> = g.faces.iter().map(|f| (f.id.as_str(), f.shell.as_str())).collect();
    let loops: std::collections::HashMap<&str, &str> = g.loops.iter().filter_map(|l| Some((l.id.as_str(), *shells.get(l.face.as_str())?))).collect();
    g.coedges.iter().filter_map(move |c| Some((*loops.get(c.owner_loop.as_str())?, c.edge.as_str())))
}

/// The bodies of a FreeCAD file whose open shells lie in one region ([`group_open_shells`]), each
/// with how closely its faces meet: the largest tolerance the file gives an edge or a vertex of
/// them, `None` where it gives none.
pub(crate) fn grouped_faces(ir: &CadIr) -> std::collections::BTreeMap<String, Option<f64>> {
    use std::collections::{BTreeMap, HashMap};
    if ir.native.namespace("fcstd").is_none() {
        return BTreeMap::new();
    }
    let open = open_shells(ir);
    let grouped = ir.geometry.regions.iter().filter(|r| r.stated_shells().filter(|s| open.contains(s.as_str())).count() > 1);
    let bodies: HashMap<&str, &str> = grouped.flat_map(|r| r.stated_shells().map(|s| (s.as_str(), r.body.as_str()))).collect();
    let mut out: BTreeMap<String, Option<f64>> = bodies.values().map(|b| ((*b).to_string(), None)).collect();
    let edges: HashMap<&str, &cadmpeg_ir::topology::Edge> = ir.geometry.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let vertices: HashMap<&str, f64> = ir.geometry.vertices.iter().filter_map(|v| Some((v.id.as_str(), v.tolerance?.get()))).collect();
    for (shell, edge) in shell_edges(ir) {
        let (Some(slot), Some(edge)) = (bodies.get(shell).and_then(|b| out.get_mut(*b)), edges.get(edge)) else { continue };
        let ends = edge.vertices().filter_map(|v| vertices.get(v.as_str()).copied());
        for tolerance in ends.chain(edge.tolerance.map(|t| t.get())).filter(|t| t.is_finite() && *t > 0.0) {
            *slot = Some(slot.map_or(tolerance, |most| most.max(tolerance)).min(MOST_FACE_ACCURACY));
        }
    }
    out
}

/// The global section of an IGES file cadmpeg decoded into `ir`, its lines in the file's order,
/// from which the program that wrote the file is named ([`crate::ImportOptions::iges_system`]).
/// cadmpeg (0.7.0) checks the native system ID but keeps it nowhere in its model; it does keep
/// every physical card of the file in its `iges` namespace (`cards`: each card's section, byte
/// offset and bytes), so the global section's cards are read from there. Empty when they are
/// not there.
pub(crate) fn iges_global(ir: &CadIr) -> Vec<u8> {
    let cards = ir.native.namespace("iges").and_then(|n| n.arenas().get("cards"));
    // The arena is in the order of the cards' ids, not the file's: each global card is put
    // back at its place in the file (its byte offset).
    let mut lines: Vec<(u64, Vec<u8>)> = Vec::new();
    for card in cards.into_iter().flatten() {
        if card.field("section").as_ref().and_then(serde_json::Value::as_str) != Some("global") {
            continue;
        }
        let offset = card.field("offset").as_ref().and_then(serde_json::Value::as_u64);
        let payload = card.field("payload").as_ref().and_then(serde_json::Value::as_str).and_then(unhex);
        if let (Some(offset), Some(payload)) = (offset, payload) {
            lines.push((offset, payload));
        }
    }
    lines.sort_by_key(|(offset, _)| *offset);
    let mut global = Vec::new();
    for (_, line) in lines {
        global.extend_from_slice(&line);
        global.push(b'\n');
    }
    global
}

/// Bytes written as two hexadecimal digits each (cadmpeg's native byte payloads).
fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| (b as char).to_digit(16);
    text.as_bytes()
        .chunks(2)
        .map(|pair| match pair {
            [hi, lo] => Some((digit(*hi)? * 16 + digit(*lo)?) as u8),
            _ => None,
        })
        .collect()
}

/// Whether the layer cadmpeg read says Y is up: anything but `Z`, as OpenUSD has it (Y when the
/// layer says nothing).
pub(crate) fn says_y_up(ir: &CadIr) -> bool {
    ir.up_axis != Some(cadmpeg_ir::up_axis::UpAxis::Z)
}

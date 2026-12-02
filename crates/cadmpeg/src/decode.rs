//! Decoding a file with cadmpeg's registry into its neutral model (CADIR), under caps for hostile
//! input, and the clean-up the model gets before its bodies are read: FreeCAD's body members
//! hidden, the model validated (a FreeCAD compound's loose edges and points left out where they
//! alone make it invalid), and the program an IGES file names as its writer.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodeMode, DecodePolicy, ResourceLimits, View};
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::validate::validate_neutral_for_decode;
use cadmpeg_registry::{DETECTION_PREFIX_LEN, InputCatalog, ResolveSourceError, ResolvedSource, forced_input};

use crate::{DEFAULT_MAX_BYTES, ExchangeError, Format};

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
        mode: DecodeMode::Salvage,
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
fn detect<'a>(catalog: &'a InputCatalog, policy: &DecodePolicy, ext: &str, bytes: &[u8]) -> Result<Option<&'a dyn Codec>, String> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy).map_err(|e| e.to_string())?;
    let prefix = bytes.get(..DETECTION_PREFIX_LEN).unwrap_or(bytes);
    let resolved = catalog.resolve_seekable_source(&ctx, View::over_retained(prefix), &mut Cursor::new(bytes), None);
    let resolved = match resolved {
        Ok(ResolvedSource::Unrecognized | ResolvedSource::Cadir) | Err(ResolveSourceError::Ambiguous(_)) => {
            match forced_input(ext).map_err(|e| e.to_string())? {
                Some(forced) => catalog.resolve_source(&ctx, View::over_retained(prefix), Some(forced)),
                None => Ok(ResolvedSource::Unrecognized),
            }
        }
        other => other,
    };
    ctx.finish_session().map_err(|e| e.to_string())?;
    match resolved.map_err(|e| e.to_string())? {
        ResolvedSource::Native { codec, .. } => Ok(Some(codec)),
        _ => Ok(None),
    }
}

/// The format `bytes` are, from the contents alone: `None` when they are none of [`Format`]'s.
pub(crate) fn contents_format(bytes: &[u8]) -> Option<Format> {
    let catalog = InputCatalog::with_builtins();
    let codec = detect(&catalog, &policy(DEFAULT_MAX_BYTES), "", bytes).ok()??;
    Format::of_codec(codec.id().as_str())
}

/// Decode `bytes` (a file called `name`, extension `ext`) with the codec cadmpeg detects from the
/// bytes, else the one the extension names, if it is one of `accepted` (cadmpeg codec ids), under
/// the caps for `limit`. Returns the codec id and the decoded model, the whole of it.
pub(crate) fn decode(name: &str, ext: &str, bytes: &[u8], accepted: &[&str], limit: u64) -> Result<(String, DecodeResult), ExchangeError> {
    let policy = policy(limit);
    let catalog = InputCatalog::with_builtins();
    let codec = detect(&catalog, &policy, ext, bytes)
        .map_err(|e| ExchangeError::Unreadable(format!("{name}: {e}")))?
        .ok_or_else(|| ExchangeError::WrongFormat(format!("{name}: unrecognised file contents")))?;
    let id = codec.id().as_str().to_string();
    if !accepted.contains(&id.as_str()) {
        return Err(ExchangeError::WrongFormat(format!("{name}: {id} files are not supported here")));
    }

    // Decode in memory under the caps, the whole model: the records read the bodies, and a
    // FreeCAD history rebuild reads the design too.
    let options = DecodeOptions { depth: DecodeDepth::Full, policy };
    let decoded = codec.decode(&mut Cursor::new(bytes), &options).map_err(|e| {
        ExchangeError::Unreadable(match e {
            DecodeFailure::Codec(e) => format!("{name}: could not read this {id} file: {e}"),
            other => format!("{name}: {other}"),
        })
    })?;
    Ok((id, decoded))
}

/// Mark hidden what FreeCAD shows only through its body: the shapes of the features inside a
/// PartDesign body that has a shape of its own (a file saved from FreeCAD's window keeps the
/// tip feature's shape visible beside the body's identical one), and binders, which are
/// reference copies of other geometry. The import leaves them out (on the STEP route the STEP
/// writer marks them invisible).
pub(crate) fn hide_body_members(ir: &mut CadIr) {
    use serde_json::Value;
    let Ok(Value::Array(features)) = serde_json::to_value(&ir.model.features) else { return };
    let operation = |f: &Value| {
        let d = f.get("definition")?;
        if d.get("definition").and_then(Value::as_str) == Some("post_process") { d.get("operation").cloned() } else { Some(d.clone()) }
    };
    let outputs = |f: &Value| -> Vec<String> {
        f.get("outputs").and_then(Value::as_array).into_iter().flatten().filter_map(|o| o.as_str().map(str::to_string)).collect()
    };
    let mut members = std::collections::HashSet::new();
    for f in &features {
        let Some(d) = operation(f) else { continue };
        let body = d.get("role").and_then(Value::as_str) == Some("solid_bodies") && !outputs(f).is_empty();
        if d.get("definition").and_then(Value::as_str) == Some("tree_node") && body {
            members.extend(
                d.pointer("/children/children").and_then(Value::as_array).into_iter().flatten().filter_map(|c| c.as_str().map(str::to_string)),
            );
        }
    }
    let mut hidden = std::collections::HashSet::new();
    for f in &features {
        let member = f.get("id").and_then(Value::as_str).is_some_and(|id| members.contains(id));
        let binder = operation(f).is_some_and(|d| d.get("definition").and_then(Value::as_str) == Some("binder"));
        if member || binder {
            hidden.extend(outputs(f));
        }
    }
    for body in ir.model.bodies.iter_mut().filter(|b| hidden.contains(b.id.as_str())) {
        body.visible = Some(false);
    }
}

/// Validate the neutral model `ir` decoded from `bytes` (file `name`, `format`), as cadmpeg's
/// own conversion does, adding its findings to `warnings`. A model that fails only for the
/// loose edges and points a body with faces also lists (a FreeCAD compound that holds a solid
/// and, again, some of the solid's own edges) has those left out, with a warning: the solids
/// are what is imported. Otherwise an invalid model is refused, naming its errors.
pub(crate) fn validated(name: &str, format: &str, ir: &mut CadIr, bytes: &[u8], limit: u64, warnings: &mut Vec<String>) -> Result<(), String> {
    let check = |ir: &CadIr| -> Result<cadmpeg_ir::report::check::ValidationReport, String> {
        let policy = policy(limit);
        let arena = DecodeArena::new();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, bytes.len() as u64).map_err(|e| e.to_string())?;
        let validation = validate_neutral_for_decode(&ctx, ir, Vec::new()).map_err(|e| e.to_string())?;
        ctx.finish_session().map_err(|e| e.to_string())?;
        Ok(validation)
    };
    let mut validation = check(ir)?;
    if !validation.is_ok() {
        let left_out = drop_loose_shells(ir);
        if !left_out.is_empty() {
            let retry = check(ir)?;
            if retry.is_ok() {
                warnings.extend(left_out.iter().map(|(body, n)| {
                    let body = body.as_deref().map_or_else(|| "a body".to_string(), |b| format!("body '{b}'"));
                    format!("{name}: {n} loose edges and points of {body} left out; the file lists them beside the body's faces, and only its solids are imported")
                }));
            }
            validation = retry;
        }
    }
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

/// Leave out of `ir` the shells without faces (wire edges and free vertices) of each body that
/// also has shells with faces, with the edges and points only they held, and the regions left
/// with no shell, and say what each body touched is then: for each, its name and how many loose
/// edges and points went.
fn drop_loose_shells(ir: &mut CadIr) -> Vec<(Option<String>, usize)> {
    use std::collections::HashSet;
    let faced: HashSet<&str> = ir.model.shells.iter().filter(|s| !s.faces().is_empty()).map(|s| s.region.as_str()).collect();
    let solid_bodies: HashSet<String> =
        ir.model.regions.iter().filter(|r| faced.contains(r.id.as_str())).map(|r| r.body.as_str().to_string()).collect();
    let in_solid_body: HashSet<String> =
        ir.model.regions.iter().filter(|r| solid_bodies.contains(r.body.as_str())).map(|r| r.id.as_str().to_string()).collect();
    let loose = |s: &cadmpeg_ir::topology::Shell| s.faces().is_empty() && in_solid_body.contains(s.region.as_str());
    let gone: HashSet<String> = ir.model.shells.iter().filter(|s| loose(s)).map(|s| s.id.as_str().to_string()).collect();
    if gone.is_empty() {
        return Vec::new();
    }
    let members: std::collections::HashMap<&str, usize> = ir
        .model
        .shells
        .iter()
        .filter(|s| gone.contains(s.id.as_str()))
        .map(|s| (s.id.as_str(), s.wire_edges().len() + s.free_vertices().len()))
        .collect();
    let mut per_body: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for r in ir.model.regions.iter().filter(|r| r.shells.iter().any(|s| gone.contains(s.as_str()))) {
        *per_body.entry(r.body.as_str().to_string()).or_default() += r.shells.iter().filter_map(|s| members.get(s.as_str())).sum::<usize>();
    }
    let gone_shells = ir.model.shells.iter().filter(|s| gone.contains(s.id.as_str()));
    let wire_edges: HashSet<String> = gone_shells.clone().flat_map(|s| s.wire_edges()).map(|e| e.as_str().to_string()).collect();
    let mut points: HashSet<String> = gone_shells.flat_map(|s| s.free_vertices()).map(|v| v.as_str().to_string()).collect();
    ir.model.shells.retain(|s| !gone.contains(s.id.as_str()));
    // What only those shells held: their edges no face runs along, and the points no edge,
    // face or other shell still uses.
    let faced_edges: HashSet<&str> = ir.model.coedges.iter().map(|c| c.edge.as_str()).collect();
    let lone = |e: &cadmpeg_ir::topology::Edge| wire_edges.contains(e.id.as_str()) && !faced_edges.contains(e.id.as_str());
    points.extend(ir.model.edges.iter().filter(|e| lone(e)).flat_map(|e| [e.start.as_str().to_string(), e.end.as_str().to_string()]));
    let lone_edges: HashSet<String> = ir.model.edges.iter().filter(|e| lone(e)).map(|e| e.id.as_str().to_string()).collect();
    ir.model.edges.retain(|e| !lone_edges.contains(e.id.as_str()));
    let used: HashSet<&str> = ir
        .model
        .edges
        .iter()
        .flat_map(|e| [e.start.as_str(), e.end.as_str()])
        .chain(ir.model.loops.iter().flat_map(|l| l.vertices().map(|v| v.as_str())))
        .chain(ir.model.shells.iter().flat_map(|s| s.free_vertices().iter().map(|v| v.as_str())))
        .collect();
    let lone_points: HashSet<String> = points.into_iter().filter(|v| !used.contains(v.as_str())).collect();
    ir.model.vertices.retain(|v| !lone_points.contains(v.id.as_str()));
    for r in &mut ir.model.regions {
        r.shells.retain(|s| !gone.contains(s.as_str()));
    }
    let empty: HashSet<String> = ir.model.regions.iter().filter(|r| r.shells.is_empty()).map(|r| r.id.as_str().to_string()).collect();
    ir.model.regions.retain(|r| !r.shells.is_empty());
    for b in &mut ir.model.bodies {
        b.regions.retain(|r| !empty.contains(r.as_str()));
    }
    // What the body is without them: a solid where each shell it keeps is closed, every edge
    // with a curve used twice in it, else a sheet.
    let closed = |shell: &str| {
        let faces: HashSet<&str> = ir.model.faces.iter().filter(|f| f.shell.as_str() == shell).map(|f| f.id.as_str()).collect();
        let loops: HashSet<&str> = ir.model.loops.iter().filter(|l| faces.contains(l.face.as_str())).map(|l| l.id.as_str()).collect();
        let mut uses: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for c in ir.model.coedges.iter().filter(|c| loops.contains(c.owner_loop.as_str())) {
            *uses.entry(c.edge.as_str()).or_default() += 1;
        }
        let curved = |e: &str| ir.model.edges.iter().find(|x| x.id.as_str() == e).is_some_and(|x| x.carrier.curve().is_some());
        !uses.is_empty() && uses.iter().all(|(e, n)| *n == 2 || !curved(e))
    };
    let kinds: Vec<(String, cadmpeg_ir::topology::BodyKind)> = per_body
        .keys()
        .map(|b| {
            let solid = ir.model.regions.iter().filter(|r| r.body.as_str() == b).flat_map(|r| r.shells.iter()).all(|s| closed(s.as_str()));
            (b.clone(), if solid { cadmpeg_ir::topology::BodyKind::Solid } else { cadmpeg_ir::topology::BodyKind::Sheet })
        })
        .collect();
    for (b, kind) in kinds {
        if let Some(body) = ir.model.bodies.iter_mut().find(|x| x.id.as_str() == b) {
            body.kind = kind;
        }
    }
    let name = |id: &str| ir.model.bodies.iter().find(|b| b.id.as_str() == id).and_then(|b| b.name.clone());
    per_body.into_iter().map(|(b, n)| (name(&b), n)).collect()
}

/// The global section of an IGES file cadmpeg decoded into `ir`, its lines in the file's order,
/// from which the program that wrote the file is named ([`crate::ImportOptions::iges_system`]).
/// cadmpeg (0.6.12) checks the native system ID but keeps it nowhere in its model; it does keep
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

/// USD's colours are linear; SolidCraft's are sRGB. For a file read into records.
pub(crate) fn colours_to_srgb(ir: &mut CadIr) {
    use cadmpeg_ir::topology::Color;
    let srgb = |c: Color| {
        let f = |v: f32| solidcraft_color::srgb::encode(f64::from(v).clamp(0.0, 1.0)).clamp(0.0, 1.0) as f32;
        Color::new(f(c.r()), f(c.g()), f(c.b()), c.a()).unwrap_or(c)
    };
    for b in &mut ir.model.bodies {
        b.color = b.color.map(srgb);
    }
    for f in &mut ir.model.faces {
        f.color = f.color.map(srgb);
    }
    for a in &mut ir.model.appearances {
        a.base_color = a.base_color.map(srgb);
    }
}

/// Whether the layer cadmpeg read says Y is up: anything but `Z`, as OpenUSD has it (Y when the
/// layer says nothing).
pub(crate) fn says_y_up(ir: &CadIr) -> bool {
    ir.source.as_ref().and_then(|s| s.attributes.iter().find(|(k, _)| k.as_str() == "up_axis").map(|(_, v)| v.clone())).is_none_or(|axis| axis != "Z")
}

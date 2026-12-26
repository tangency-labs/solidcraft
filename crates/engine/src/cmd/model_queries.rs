//! Bounded exact model queries for command, plugin and agent callers (`#17901`).

use serde_json::Value;
use solidcraft_kernel::{FaceLabel, KernelError, OutlineSegment as KernelSegment};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::model_queries::{
    FaceOutline, FaceOutlines, FaceOutlinesParams, MAX_FACE_SELECTORS, MAX_OUTLINE_PAGE_LIMIT, OutlinePlane, OutlineRegion, OutlineSegment,
    RefusedFaceOutline,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "model.face_outlines";
const CONTRACT: TypedContract<FaceOutlinesParams> = TypedContract::new();

/// Maximum faces on one body accepted by `model.face_outlines`.
const MAX_FACES: usize = 20_000;

/// Maximum serialized JSON reply size in bytes (900 KiB).
const MAX_REPLY_BYTES: usize = 900 * 1024;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Read Face Outlines", crate::checked!("model.face_outlines", face_outlines))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<FaceOutlines>)
    .params(
        "body: name; faces?: [{index}] from model.faces (at most 256; refresh after edits; omitted selects all analytic planar faces); \
             offset?: selected-list position (default 0); limit?: 1..=64 (default 64) → exact analytic planar face loops in model mm \
             (lines, arcs and full circles; outer loops CCW about outward normal, holes CW; when faces is omitted, unsupported planar faces \
             are listed in refused with their reason while the rest are returned; explicit unsupported faces and mesh bodies are refused; \
             reply stays within 900 KiB; next is the next selected-list position or null at end). Read-only",
    )];

fn face_outlines(s: &mut Session, p: &Value) -> Result<Value> {
    face_outlines_with_budget(s, p, MAX_REPLY_BYTES)
}

fn map_segment(seg: KernelSegment) -> OutlineSegment {
    match seg {
        KernelSegment::Line { a, b } => OutlineSegment::Line { a: a.into(), b: b.into() },
        KernelSegment::Arc { center, radius, axis, start, sweep_rad } => {
            OutlineSegment::Arc { center: center.into(), radius, axis: axis.into(), start: start.into(), sweep_rad }
        }
        KernelSegment::Circle { center, radius, axis, start, sweep_rad } => {
            OutlineSegment::Circle { center: center.into(), radius, axis: axis.into(), start: start.into(), sweep_rad }
        }
    }
}

fn face_outlines_with_budget(s: &mut Session, p: &Value, max_reply: usize) -> Result<Value> {
    let args: FaceOutlinesParams = crate::schema::read(CMD, p)?;
    if args.body.is_empty() || args.body.len() > 512 {
        return Err(bad(CMD, "`body` must be a name of 1 to 512 bytes"));
    }
    if !(1..=MAX_OUTLINE_PAGE_LIMIT).contains(&args.limit) {
        return Err(bad(CMD, "limit must be 1..=64"));
    }
    if args.faces.as_ref().is_some_and(|f| f.len() > MAX_FACE_SELECTORS) {
        return Err(bad(CMD, "faces accepts at most 256 indices"));
    }
    let state = s.world_state()?;
    let body = state.body(&args.body).ok_or_else(|| bad(CMD, format!("no body `{}`", args.body)))?;
    if body.body.is_mesh() {
        return Err(bad(CMD, "a B-rep body is required; mesh bodies are not supported"));
    }
    let face_count = body.body.face_count();
    if face_count > MAX_FACES {
        return Err(bad(CMD, "body exceeds the 20000-face query budget"));
    }
    let all_planar = args.faces.is_none();
    let indices: Vec<usize> = match args.faces {
        Some(faces) => {
            let selected: Vec<usize> = faces.into_iter().map(|f| f.index).collect();
            if selected.iter().any(|&i| i >= face_count) {
                return Err(bad(CMD, "face index is out of range"));
            }
            selected
        }
        None => (0..face_count).filter(|&i| solidcraft_kernel::face_label(&body.body, i) == FaceLabel::Plane).collect(),
    };
    if args.offset > indices.len() {
        return Err(bad(CMD, "offset is past the selected face list"));
    }
    let warnings_reserve = if s.param_check == crate::schema::ParamCheck::Warn {
        let issues = crate::schema::issues(CMD, p);
        if issues.is_empty() {
            0
        } else {
            let messages: Vec<String> = issues.into_iter().map(|i| i.message).collect();
            // `,"param_warnings":` (18 bytes) plus the serialized array added by `checked!`.
            serde_json::to_vec(&messages).map_err(|e| bad(CMD, e.to_string()))?.len() + 18
        }
    } else {
        0
    };
    let page_budget = max_reply.saturating_sub(warnings_reserve);
    let names = solidcraft_doc::naming::face_names(body);
    let mut result = FaceOutlines { body: body.name.clone(), faces: Vec::new(), refused: Vec::new(), next: None, param_warnings: Vec::new() };
    let mut position = args.offset;
    for &index in indices.iter().skip(args.offset).take(args.limit) {
        let pushed_face = match solidcraft_kernel::planar_face_outline(&body.body, index) {
            Ok(outline) => {
                let loops = outline
                    .regions
                    .into_iter()
                    .map(|r| OutlineRegion {
                        outer: r.outer.into_iter().map(map_segment).collect(),
                        holes: r.holes.into_iter().map(|h| h.into_iter().map(map_segment).collect()).collect(),
                    })
                    .collect();
                result.faces.push(FaceOutline {
                    index,
                    name: names.get(index).cloned(),
                    exact: solidcraft_doc::naming::face_name_exact(body, index),
                    plane: OutlinePlane { origin: outline.origin.into(), normal: outline.normal.into() },
                    loops,
                });
                true
            }
            Err(KernelError::Invalid(reason)) if all_planar => {
                result.refused.push(RefusedFaceOutline {
                    index,
                    name: names.get(index).cloned(),
                    exact: solidcraft_doc::naming::face_name_exact(body, index),
                    reason,
                });
                false
            }
            Err(KernelError::Invalid(message)) => return Err(bad(CMD, message)),
            Err(e) => return Err(e.into()),
        };
        result.next = (position + 1 < indices.len()).then_some(position + 1);
        let bytes = serde_json::to_vec(&result).map_err(|e| bad(CMD, e.to_string()))?;
        if bytes.len() > page_budget {
            if pushed_face {
                result.faces.pop();
            } else {
                result.refused.pop();
            }
            if result.faces.is_empty() && result.refused.is_empty() {
                return Err(bad(CMD, "one face exceeds the 900 KiB reply budget"));
            }
            break;
        }
        position += 1;
    }
    result.next = (position < indices.len()).then_some(position);
    let value = serde_json::to_value(&result).map_err(|e| bad(CMD, e.to_string()))?;
    if serde_json::to_vec(&value).map_err(|e| bad(CMD, e.to_string()))?.len() > page_budget {
        return Err(bad(CMD, "reply exceeds the 900 KiB budget"));
    }
    Ok(value)
}

#[cfg(test)]
#[path = "model_queries_tests.rs"]
mod tests;

//! Commands for retained tube copes and their fabrication templates.

use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_doc::frame_cope::{End, MAX_CUTTERS, MAX_TEMPLATE_SEGMENTS};
use solidcraft_doc::{BodyName, FeatureKind};
use solidcraft_io::{DxfEntity, DxfLayer, DxfShape};

use crate::params::{bad, expr, str_, string_list};
use crate::schema::frame::CopeDxfResult;
use crate::{Result, Session};

/// The required `end` parameter: `start` or `end` of the original path, never chosen by proximity.
fn end(cmd: &str, p: &Value) -> Result<End> {
    match str_(p, "end") {
        Some("start") => Ok(End::Start),
        Some("end") => Ok(End::End),
        _ => Err(bad(cmd, "`end` must be start or end")),
    }
}

/// `frame.cope`: add a retained cope feature cutting `member` at `end` against `tools`.
pub(super) fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.cope";
    let member = str_(p, "member").filter(|n| !n.is_empty() && n.len() <= 1024).ok_or_else(|| bad(cmd, "`member` must name a round-tube member"))?;
    let tool_features = crate::cmd::features::feature_body_refs(s, p, "tool_features", cmd)?;
    let tools_raw: Vec<String> = match p.get("tools") {
        None | Some(Value::Null) if !tool_features.is_empty() => Vec::new(),
        Some(Value::Array(a)) if a.len() <= MAX_CUTTERS && (!a.is_empty() || !tool_features.is_empty()) => {
            if a.iter().any(|v| v.as_str().is_none_or(|n| n.is_empty() || n.len() > 1024)) {
                return Err(bad(cmd, "invalid mating member name"));
            }
            string_list(cmd, p, "tools")?
        }
        _ => return Err(bad(cmd, "`tools` must list 1..16 mating members")),
    };
    if !tool_features.is_empty() {
        let mut resolved = crate::cmd::features::resolved_body_names(s, &tools_raw, &tool_features);
        if !tools_raw.iter().any(|t| t == member) {
            resolved.retain(|n| n != member);
        }
        if resolved.is_empty() || resolved.len() > MAX_CUTTERS {
            return Err(bad(cmd, "`tools` must list 1..16 mating members"));
        }
    }
    let tools = tools_raw.into_iter().map(BodyName).collect();
    super::add_feature(s, p, FeatureKind::FrameCope { member: member.into(), tools, tool_features, end: end(cmd, p)? })
}

/// `frame.export_cope_dxf`: unwrap a retained cope onto the tube's outside as a 1:1 millimetre DXF
/// template, returned as text or written to `path`. The design is not changed.
pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.export_cope_dxf";
    let member = str_(p, "member").ok_or_else(|| bad(cmd, "`member` is required"))?;
    let end = end(cmd, p)?;
    let seam = match p.get("seam") {
        None | Some(Value::Null) => 0.0,
        Some(Value::Number(v)) => v.as_f64().ok_or_else(|| bad(cmd, "invalid seam angle"))?,
        Some(_) => {
            let e = expr(p, "seam").ok_or_else(|| bad(cmd, "invalid seam angle"))?;
            crate::cmd::features::typed_value(&s.doc, &e, solidcraft_doc::expr::Kind::Angle)?
        }
    };
    let tolerance = match p.get("tolerance") {
        None | Some(Value::Null) => 0.01,
        Some(v) => v.as_f64().ok_or_else(|| bad(cmd, "invalid tolerance"))?,
    };
    let path = match p.get("path") {
        None | Some(Value::Null) => None,
        Some(_) => Some(str_(p, "path").filter(|p| !p.trim().is_empty() && p.len() < 4096).ok_or_else(|| bad(cmd, "invalid path"))?),
    };
    if let Some(path) = path {
        solidcraft_io::vfs::check(path).map_err(|e| bad(cmd, e.to_string()))?;
    }
    let state = s.model.state();
    let mb = state.body(member).ok_or_else(|| bad(cmd, format!("unknown member `{member}`")))?;
    if s.doc.body_offsets.contains_key(member) {
        return Err(bad(cmd, "not supported yet: export of an offset member"));
    }
    let data = mb.round_member()?;
    let unwrapped = data.template(end, seam, tolerance)?;
    let points = unwrapped.points;
    let terminal = data.terminal(end)?;
    let circumference = unwrapped.circumference;
    let height = points.iter().map(|p| p.y).fold(0.0_f64, f64::max);
    let mut entities = vec![DxfEntity { layer: "CUT_PROFILE".into(), shape: DxfShape::Polyline { points: points.clone() } }];
    let line = |layer: &str, a, b| DxfEntity { layer: layer.into(), shape: DxfShape::Line(a, b) };
    entities.extend([
        line("DATUM", Vec2::ZERO, Vec2::new(circumference, 0.0)),
        line("SEAM", Vec2::ZERO, Vec2::new(0.0, height + 5.0)),
        line("SEAM", Vec2::new(circumference, 0.0), Vec2::new(circumference, height + 5.0)),
        line("SCALE_CHECK", Vec2::new(0.0, -12.0), Vec2::new(100.0, -12.0)),
        line("SCALE_CHECK", Vec2::new(0.0, -14.0), Vec2::new(0.0, -10.0)),
        line("SCALE_CHECK", Vec2::new(100.0, -14.0), Vec2::new(100.0, -10.0)),
    ]);
    let vector = |p: cad_values::Vec3| [p.x, p.y, p.z];
    let coordinates = |p: cad_values::Vec3| format!("({:.6}, {:.6}, {:.6})", p.x, p.y, p.z);
    let seam_direction = unwrapped.seam_direction;
    let labels = [
        format!(
            "SolidCraft | {member} | {} end | mm | 1:1 | OD {:.6} | circumference {:.6} mm",
            end.label(),
            unwrapped.outer_diameter,
            circumference
        ),
        format!("Datum: component {} original endpoint {}; +Y inward {}", mb.component, coordinates(terminal.origin), coordinates(terminal.axis)),
        format!("Seam {:.9} rad; radial {}; +X right-hand wrap about inward axis", seam, coordinates(seam_direction)),
        format!("CUT_PROFILE: keep +Y side; interpolation error <= {tolerance} mm; no kerf allowance"),
        "Scale check: 100 mm between end ticks. Print at 100%; disable fit-to-page.".into(),
    ];
    for (i, label) in labels.into_iter().enumerate() {
        entities.push(DxfEntity {
            layer: "NOTES".into(),
            shape: DxfShape::Text { at: Vec2::new(0.0, -20.0 - i as f64 * 5.0), height: 2.5, angle_deg: 0.0, text: label },
        });
    }
    let layers = [
        DxfLayer::new("CUT_PROFILE", 7),
        DxfLayer::new("DATUM", 8),
        DxfLayer::new("SEAM", 3),
        DxfLayer::new("SCALE_CHECK", 5),
        DxfLayer::new("NOTES", 8),
    ];
    let dxf = solidcraft_io::write_dxf_drawing_units(&layers, &entities, 4)?;
    if solidcraft_doc::kernel::watch::current().is_some_and(|w| w.cancelled()) {
        return Err(bad(cmd, "cope template cancelled"));
    }
    let mut result = CopeDxfResult {
        member: member.into(),
        end: end.label().into(),
        units: "mm".into(),
        scale: 1.0,
        outer_diameter: unwrapped.outer_diameter,
        circumference,
        seam,
        origin: vector(terminal.origin),
        component: mb.component,
        axis: vector(terminal.axis),
        seam_direction: vector(seam_direction),
        wrap_direction: "right_hand_about_inward_axis".into(),
        tolerance,
        segments: points.len().saturating_sub(1),
        max_segments: MAX_TEMPLATE_SEGMENTS,
        profile: points.iter().map(|p| [p.x, p.y]).collect(),
        dxf: None,
        path: path.map(str::to_owned),
    };
    if let Some(path) = path {
        solidcraft_io::vfs::check(path).map_err(|e| bad(cmd, e.to_string()))?;
        solidcraft_io::write_atomic(std::path::Path::new(path), dxf.as_bytes(), false).map_err(|e| bad(cmd, e.to_string()))?;
    } else {
        result.dxf = Some(dxf);
    }
    Ok(json!(result))
}

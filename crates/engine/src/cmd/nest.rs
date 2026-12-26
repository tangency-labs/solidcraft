//! `sheet.nest`: Solid Edge-style 2D sheet nesting for sheet-metal flat patterns and imported
//! DXF files (with automatic `cut` / `attach` / `ignore` layer roles, `max_sheets` cap, attached
//! inner holes and bend/mark lines, and multi-sheet DXF export).

use std::collections::BTreeMap;

use serde_json::{Value, json};
use solidcraft_feature_fabrication::nest::{
    AttachedPath, LayerRole, NestPart, SheetResult, SheetSpec, auto_rotations_for, infer_layer_role, nest_parts, parse_dxf_part,
};
use solidcraft_geom::prelude::*;

use super::CommandSpec;
use crate::params::bad;
use crate::{Result, Session};

const DEFAULT_WIDTH_MM: f64 = 1250.0;
const DEFAULT_HEIGHT_MM: f64 = 2500.0;
const DEFAULT_MARGIN_MM: f64 = 10.0;
const DEFAULT_SPACING_MM: f64 = 5.0;
const FLATTEN_MM: f64 = 0.25;
const MAX_DXF_BYTES: usize = 64 << 20;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("sheet.nest", "2D Nesting Studio", crate::checked!("sheet.nest", run))
    .at("NESTING", "NESTING")
    .icon("sheet")
    .noundo()
    .params(
        "width_mm?: sheet width (default 1250); height_mm?: sheet height (default 2500); \
         thickness_mm?: sheet metal thickness (default 2.0); \
         margin_x_mm?: border margin along X (default 10); margin_y_mm?: border margin along Y (default 10); \
         spacing_mm?: part gap / kerf (default 5); \
         max_sheets?: cap on sheet count; rotations_deg?: [f64] (default auto per part); \
         bodies?: [string] (default: all sheet metal bodies); quantities?: {body: count}; \
         dxf_files?: [{path, quantity?, layer_roles?: {layer: cut|attach|ignore}}]; \
         export_dir?: path (writes nest-sheet-N.dxf per sheet) → \
         sheet_count, total_utilization_pct, total_cut_length_mm, sheets, unplaced, unplaced_reasons, exported_files",
    )];

fn num(p: &Value, key: &str, default: f64) -> Result<f64> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| bad("sheet.nest", format!("`{key}` must be a finite number"))),
    }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let max_sheets = match p.get("max_sheets") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v.as_u64().ok_or_else(|| bad("sheet.nest", "`max_sheets` must be a positive integer"))?;
            Some(usize::try_from(n).unwrap_or(usize::MAX))
        }
    };
    let fallback_margin = num(p, "margin_mm", DEFAULT_MARGIN_MM)?;
    let sheet = SheetSpec {
        width: num(p, "width_mm", DEFAULT_WIDTH_MM)?,
        height: num(p, "height_mm", DEFAULT_HEIGHT_MM)?,
        margin_x: num(p, "margin_x_mm", fallback_margin)?,
        margin_y: num(p, "margin_y_mm", fallback_margin)?,
        spacing: num(p, "spacing_mm", DEFAULT_SPACING_MM)?,
        max_sheets,
    };
    sheet.validate().map_err(|e| bad("sheet.nest", e.to_string()))?;

    let thickness_mm = num(p, "thickness_mm", 2.0)?;
    let rotations_deg: Option<Vec<f64>> = match p.get("rotations_deg") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => Some(
            arr.iter()
                .map(|v| v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| bad("sheet.nest", "`rotations_deg` entries must be finite numbers")))
                .collect::<Result<Vec<_>>>()?,
        ),
        Some(_) => return Err(bad("sheet.nest", "`rotations_deg` must be an array of numbers")),
    };

    let body_filter: Option<Vec<String>> = match p.get("bodies") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => Some(
            arr.iter()
                .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad("sheet.nest", "`bodies` entries must be strings")))
                .collect::<Result<Vec<_>>>()?,
        ),
        Some(_) => return Err(bad("sheet.nest", "`bodies` must be an array of body names")),
    };

    let mut quantities: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(Value::Object(map)) = p.get("quantities") {
        for (k, v) in map {
            let q = v.as_u64().ok_or_else(|| bad("sheet.nest", format!("quantity for `{k}` must be a non-negative integer")))?;
            quantities.insert(k.clone(), usize::try_from(q).unwrap_or(usize::MAX));
        }
    }

    let mut parts: Vec<NestPart> = Vec::new();
    let state = s.model.state();
    for sk in &state.surface_sheets {
        if let Some(filter) = &body_filter
            && !filter.iter().any(|name| name == &sk.body)
        {
            continue;
        }
        let qty = quantities.get(&sk.body).copied().unwrap_or(1);
        if qty == 0 {
            continue;
        }
        let shown = sk.shown();
        let bends = shown.bend_infos();
        for (region_idx, region) in shown.regions.iter().enumerate() {
            let ring = region.outer.polyline(FLATTEN_MM);
            let mut contour: Vec<[f64; 2]> = ring.iter().map(|pt| [pt.x, pt.y]).collect();
            if contour.len() >= 2 && contour.first() == contour.last() {
                contour.pop();
            }
            if contour.len() < 3 {
                continue;
            }
            let mut attached: Vec<AttachedPath> = Vec::new();
            for hole in &region.holes {
                let mut pts: Vec<[f64; 2]> = hole.polyline(FLATTEN_MM).iter().map(|pt| [pt.x, pt.y]).collect();
                if pts.len() >= 2 && pts.first() == pts.last() {
                    pts.pop();
                }
                if pts.len() >= 3 {
                    attached.push(AttachedPath { layer: "CUT".into(), role: LayerRole::Cut, points: pts, closed: true });
                }
            }
            for b in &bends {
                attached.push(AttachedPath {
                    layer: if b.up { "BEND_UP" } else { "BEND_DOWN" }.into(),
                    role: LayerRole::Attach,
                    points: vec![[b.start.x, b.start.y], [b.end.x, b.end.y]],
                    closed: false,
                });
            }
            let id = if shown.regions.len() == 1 { sk.body.clone() } else { format!("{}#{}", sk.body, region_idx + 1) };
            let rots = rotations_deg.clone().unwrap_or_else(|| auto_rotations_for(&contour));
            parts.push(NestPart { id, contour, outer_is_envelope: false, quantity: qty, rotations_deg: rots, attached });
        }
    }

    if let Some(Value::Array(dxf_list)) = p.get("dxf_files") {
        for item in dxf_list {
            let Some(path_str) = item.get("path").and_then(Value::as_str) else {
                return Err(bad("sheet.nest", "each `dxf_files` entry needs a `path` string"));
            };
            let qty = item.get("quantity").and_then(Value::as_u64).map_or(1, |q| usize::try_from(q).unwrap_or(usize::MAX));
            if qty == 0 {
                continue;
            }
            let mut role_overrides: BTreeMap<String, LayerRole> = BTreeMap::new();
            if let Some(Value::Object(map)) = item.get("layer_roles") {
                for (layer, role_val) in map {
                    let Some(role_name) = role_val.as_str() else { continue };
                    let role = LayerRole::parse(role_name)
                        .ok_or_else(|| bad("sheet.nest", format!("unknown layer role `{role_name}` (use cut, attach, or ignore)")))?;
                    role_overrides.insert(layer.to_ascii_uppercase(), role);
                }
            }
            let id = std::path::Path::new(path_str).file_stem().and_then(|s| s.to_str()).unwrap_or("DXF").to_string();
            let bytes =
                solidcraft_io::vfs::read(path_str, MAX_DXF_BYTES).map_err(|e| bad("sheet.nest", format!("could not read DXF `{path_str}`: {e}")))?;
            let text = std::str::from_utf8(&bytes).map_err(|e| bad("sheet.nest", format!("DXF `{path_str}` is not valid UTF-8: {e}")))?;
            let mut part = parse_dxf_part(text, path_str, id, qty, rotations_deg.as_deref().unwrap_or(&[]), &role_overrides)
                .map_err(|e| bad("sheet.nest", e))?;
            if rotations_deg.is_none() {
                part.rotations_deg = auto_rotations_for(&part.contour);
            }
            parts.push(part);
        }
    }

    if parts.is_empty() {
        return Err(bad("sheet.nest", "no sheet metal flat patterns or DXF files to nest"));
    }

    let result = nest_parts(&sheet, &parts).map_err(|e| bad("sheet.nest", e.to_string()))?;

    let mut exported_files: Vec<String> = Vec::new();
    if let Some(export_dir) = p.get("export_dir").and_then(Value::as_str).filter(|d| !d.trim().is_empty()) {
        let dir = std::path::Path::new(export_dir);
        for sr in &result.sheets {
            let file_path = dir.join(format!("nest-sheet-{}.dxf", sr.index + 1));
            let file_str = file_path.display().to_string();
            let content = write_sheet_dxf(&sheet, sr);
            solidcraft_io::vfs::write(&file_str, content.as_bytes()).map_err(|e| bad("sheet.nest", format!("could not write `{file_str}`: {e}")))?;
            exported_files.push(file_str);
        }
    }

    let sheets_json: Vec<Value> = result
        .sheets
        .iter()
        .map(|sr| {
            let placements: Vec<Value> = sr
                .placements
                .iter()
                .map(|pl| {
                    let attached: Vec<Value> = pl
                        .attached
                        .iter()
                        .map(|a| {
                            json!({
                                "layer": a.layer,
                                "role": a.role.name(),
                                "closed": a.closed,
                                "points": a.points,
                            })
                        })
                        .collect();
                    json!({
                        "part_id": pl.part_id,
                        "copy_index": pl.copy_index,
                        "position_mm": pl.position,
                        "rotation_deg": pl.rotation_deg,
                        "cut_length_mm": pl.cut_length_mm(),
                        "contour": pl.contour,
                        "attached": attached,
                    })
                })
                .collect();
            json!({
                "index": sr.index,
                "used_area_mm2": sr.used_area,
                "utilization_pct": sr.utilization_pct,
                "cut_length_mm": sr.cut_length_mm(),
                "placements": placements,
            })
        })
        .collect();

    Ok(json!({
        "sheet": {
            "width_mm": sheet.width,
            "height_mm": sheet.height,
            "thickness_mm": thickness_mm,
            "margin_x_mm": sheet.margin_x,
            "margin_y_mm": sheet.margin_y,
            "spacing_mm": sheet.spacing,
            "max_sheets": sheet.max_sheets,
        },
        "sheet_count": result.sheets.len(),
        "total_utilization_pct": result.total_utilization_pct,
        "total_cut_length_mm": result.total_cut_length_mm(),
        "sheets": sheets_json,
        "unplaced": result.unplaced,
        "unplaced_reasons": result.unplaced_reasons.iter().map(|u| json!({"id": u.id, "reason": u.reason})).collect::<Vec<_>>(),
        "exported_files": exported_files,
    }))
}

/// Writes a clean, standard ASCII DXF (millimetres, `$INSUNITS = 4`) containing the sheet border
/// on layer `SHEET`, each nested part's closed outer contour on layer `OUTLINE`, and all attached
/// holes, bend lines, etch lines, and marks on their original layers.
fn write_sheet_dxf(sheet: &SheetSpec, result: &SheetResult) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC");
    let _ = writeln!(out, "0\nSECTION\n2\nENTITIES");
    let push_poly = |buf: &mut String, layer: &str, pts: &[[f64; 2]], closed: bool| {
        if pts.len() < 2 {
            return;
        }
        let flag = usize::from(closed);
        let _ = writeln!(buf, "0\nLWPOLYLINE\n8\n{layer}\n90\n{}\n70\n{flag}", pts.len());
        for p in pts {
            let _ = writeln!(buf, "10\n{:.6}\n20\n{:.6}", p[0], p[1]);
        }
    };
    push_poly(&mut out, "SHEET", &[[0.0, 0.0], [sheet.width, 0.0], [sheet.width, sheet.height], [0.0, sheet.height]], true);
    for pl in &result.placements {
        for a in &pl.attached {
            // Preserve the user's selected role when the original layer name would infer differently.
            let layer = if infer_layer_role(&a.layer) == a.role {
                a.layer.as_str()
            } else {
                match a.role {
                    LayerRole::Cut => "CUT",
                    LayerRole::Attach => "MARK",
                    LayerRole::Ignore => continue,
                }
            };
            push_poly(&mut out, layer, &a.points, a.closed);
        }
        if !pl.outer_is_envelope {
            push_poly(&mut out, "OUTLINE", &pl.contour, true);
        }
    }
    let _ = writeln!(out, "0\nENDSEC\n0\nEOF");
    out
}

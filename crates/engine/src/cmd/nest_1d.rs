//! `frame.nest_1d`: 1D profile / linear cutting-stock nesting for structural frame members and
//! manually entered or CSV-imported cut lists.

use serde_json::{Value, json};
use solidcraft_feature_fabrication::nest_1d::{BarStockSpec, CutPiece, Nest1DOptions, Nest1DResult, nest_profiles_1d};

use super::CommandSpec;
use crate::params::bad;
use crate::{Result, Session};

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("frame.nest_1d", "1D Profile Nesting", crate::checked!("frame.nest_1d", run))
    .at("NESTING", "NESTING")
    .icon("frame_member")
    .noundo()
    .params(
        "stocks: [{id?, length_mm, trim_left_mm?, trim_right_mm?, quantity?, cost_per_bar?, is_remnant?}]; \
         pieces: [{id?, profile?, length_mm, quantity?, angle_left_deg?, angle_right_deg?, reversible?, weight_kg_per_m?}]; \
         kerf_mm?: saw kerf (default 3); remnant_min_mm?: reusable remnant threshold (default 500); \
         miter_nesting?: bool (default false); profile_width_mm?: number (default 40); \
         set_multiplier?: int (default 1); prefer_remnants?: bool (default true); \
         export_csv?: path → total_bars, total_utilization_pct, total_remnant_mm, total_scrap_mm, total_saw_cuts, groups, unplaced_count",
    )];

fn num_or(v: &Value, key: &str, default: f64) -> Result<f64> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(x) => x.as_f64().filter(|n| n.is_finite()).ok_or_else(|| bad("frame.nest_1d", format!("`{key}` must be a finite number"))),
    }
}

fn run(_s: &mut Session, p: &Value) -> Result<Value> {
    let options = Nest1DOptions {
        kerf_mm: num_or(p, "kerf_mm", 3.0)?,
        remnant_min_mm: num_or(p, "remnant_min_mm", 500.0)?,
        miter_nesting: p.get("miter_nesting").and_then(Value::as_bool).unwrap_or(false),
        profile_width_mm: num_or(p, "profile_width_mm", 40.0)?,
        set_multiplier: p.get("set_multiplier").and_then(Value::as_u64).map_or(1, |q| usize::try_from(q).unwrap_or(usize::MAX)),
        prefer_remnants: p.get("prefer_remnants").and_then(Value::as_bool).unwrap_or(true),
        allow_full_bar_use: p.get("allow_full_bar_use").and_then(Value::as_bool).unwrap_or(true),
    };

    let mut stocks = Vec::new();
    if let Some(Value::Array(arr)) = p.get("stocks") {
        for (i, item) in arr.iter().enumerate() {
            let length_mm = num_or(item, "length_mm", 0.0)?;
            let id = item.get("id").and_then(Value::as_str).map_or_else(|| format!("Stock-{}", i + 1), str::to_string);
            stocks.push(BarStockSpec {
                id,
                length_mm,
                trim_left_mm: num_or(item, "trim_left_mm", 0.0)?,
                trim_right_mm: num_or(item, "trim_right_mm", 0.0)?,
                quantity: item.get("quantity").and_then(Value::as_u64).map_or(0, |q| usize::try_from(q).unwrap_or(usize::MAX)),
                cost_per_bar: num_or(item, "cost_per_bar", 0.0)?,
                is_remnant: item.get("is_remnant").and_then(Value::as_bool).unwrap_or(false),
            });
        }
    }
    if stocks.is_empty() {
        stocks.push(BarStockSpec {
            id: "6000 mm".into(),
            length_mm: 6000.0,
            trim_left_mm: 0.0,
            trim_right_mm: 0.0,
            quantity: 0,
            cost_per_bar: 0.0,
            is_remnant: false,
        });
    }

    let mut pieces = Vec::new();
    if let Some(Value::Array(arr)) = p.get("pieces") {
        for (i, item) in arr.iter().enumerate() {
            let id = item.get("id").and_then(Value::as_str).map_or_else(|| format!("P{}", i + 1), str::to_string);
            let profile = item.get("profile").and_then(Value::as_str).unwrap_or("Default Profile").to_string();
            pieces.push(CutPiece {
                id,
                profile,
                length_mm: num_or(item, "length_mm", 0.0)?,
                quantity: item.get("quantity").and_then(Value::as_u64).map_or(1, |q| usize::try_from(q).unwrap_or(usize::MAX)),
                angle_left_deg: num_or(item, "angle_left_deg", 90.0)?,
                angle_right_deg: num_or(item, "angle_right_deg", 90.0)?,
                reversible: item.get("reversible").and_then(Value::as_bool).unwrap_or(true),
                weight_kg_per_m: num_or(item, "weight_kg_per_m", 0.0)?,
            });
        }
    }

    let result = nest_profiles_1d(&pieces, &stocks, &options).map_err(|e| bad("frame.nest_1d", e.to_string()))?;

    let mut exported_csv: Option<String> = None;
    if let Some(path) = p.get("export_csv").and_then(Value::as_str).filter(|d| !d.trim().is_empty()) {
        let csv = format_cut_list_csv(&result);
        solidcraft_io::vfs::write(path, csv.as_bytes()).map_err(|e| bad("frame.nest_1d", format!("could not write `{path}`: {e}")))?;
        exported_csv = Some(path.to_string());
    }

    Ok(result_to_json(&result, exported_csv))
}

fn format_cut_list_csv(res: &Nest1DResult) -> String {
    use std::fmt::Write as _;
    let mut out = String::from(
        "profile,bar_index,stock_id,stock_length_mm,is_remnant,pattern,cut_index,piece_id,start_mm,length_mm,angle_left_deg,angle_right_deg,bar_waste_mm,reusable_remnant\n",
    );
    for g in &res.groups {
        for (bi, bar) in g.bars.iter().enumerate() {
            let pat =
                g.patterns.iter().find(|pt| pt.stock_id == bar.stock_id && pt.sample_bar.cuts.len() == bar.cuts.len()).map_or(0, |pt| pt.pattern_id);
            for (ci, cut) in bar.cuts.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "\"{}\",{},\"{}\",{:.2},{},P{},{},\"{}\",{:.2},{:.2},{:.1},{:.1},{:.2},{}",
                    g.profile.replace('"', "\"\""),
                    bi + 1,
                    bar.stock_id.replace('"', "\"\""),
                    bar.stock_length_mm,
                    bar.is_remnant,
                    pat,
                    ci + 1,
                    cut.piece_id.replace('"', "\"\""),
                    cut.start_mm,
                    cut.length_mm,
                    cut.angle_left_deg,
                    cut.angle_right_deg,
                    bar.waste_mm,
                    bar.is_reusable_remnant
                );
            }
        }
    }
    out
}

fn result_to_json(res: &Nest1DResult, exported_csv: Option<String>) -> Value {
    let groups: Vec<Value> = res
        .groups
        .iter()
        .map(|g| {
            let patterns: Vec<Value> = g
                .patterns
                .iter()
                .map(|pt| {
                    json!({
                        "pattern_id": pt.pattern_id,
                        "stock_id": pt.stock_id,
                        "stock_length_mm": pt.stock_length_mm,
                        "is_remnant": pt.is_remnant,
                        "count": pt.count,
                        "summary": pt.summary,
                    })
                })
                .collect();
            let bars: Vec<Value> = g
                .bars
                .iter()
                .enumerate()
                .map(|(idx, b)| {
                    json!({
                        "index": idx,
                        "stock_id": b.stock_id,
                        "stock_length_mm": b.stock_length_mm,
                        "used_mm": b.used_mm,
                        "waste_mm": b.waste_mm,
                        "is_remnant_stock": b.is_remnant,
                        "is_reusable_remnant": b.is_reusable_remnant,
                        "utilization_pct": b.utilization_pct,
                        "saw_cuts": b.saw_cuts,
                        "cuts": b.cuts.iter().map(|c| json!({
                            "piece_id": c.piece_id,
                            "start_mm": c.start_mm,
                            "length_mm": c.length_mm,
                            "angle_left_deg": c.angle_left_deg,
                            "angle_right_deg": c.angle_right_deg,
                        })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            let unplaced: Vec<Value> =
                g.unplaced.iter().map(|u| json!({"id": u.id, "profile": u.profile, "length_mm": u.length_mm, "reason": u.reason})).collect();
            json!({
                "profile": g.profile,
                "bar_count": g.bars.len(),
                "utilization_pct": g.utilization_pct,
                "scrap_pct": g.scrap_pct,
                "total_stock_mm": g.total_stock_mm,
                "total_used_mm": g.total_used_mm,
                "total_remnant_mm": g.total_remnant_mm,
                "total_scrap_mm": g.total_scrap_mm,
                "total_saw_cuts": g.total_saw_cuts,
                "total_weight_kg": g.total_weight_kg,
                "material_cost": g.material_cost,
                "patterns": patterns,
                "bars": bars,
                "unplaced": unplaced,
            })
        })
        .collect();

    json!({
        "total_bars": res.total_bars,
        "total_stock_mm": res.total_stock_mm,
        "total_used_mm": res.total_used_mm,
        "total_remnant_mm": res.total_remnant_mm,
        "total_scrap_mm": res.total_scrap_mm,
        "total_saw_cuts": res.total_saw_cuts,
        "total_utilization_pct": res.total_utilization_pct,
        "total_weight_kg": res.total_weight_kg,
        "total_material_cost": res.total_material_cost,
        "unplaced_count": res.unplaced_count,
        "groups": groups,
        "exported_csv": exported_csv,
    })
}

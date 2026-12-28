//! Single-window 2D Sheet Nesting Studio (Solid Edge 2D Nesting style).
//!
//! Features:
//! - Standard sheet presets plus editable custom sheet dimensions (`+ Save Size` / remove).
//! - Sheet metal thickness (`mm`), margin, spacing/kerf, and optional max sheet count.
//! - Automatic rotation optimization (`Auto (optimize)`) plus manual angle presets.
//! - Open design sheet-metal flat patterns combined with imported DXF files (native multi-file
//!   Windows Explorer picker and drag-and-drop onto the window) with per-layer `cut` / `attach` /
//!   `ignore` role toggles.
//! - Background worker thread with live progress bar, cancel button, and streaming 2D preview.
//! - Total cut length (`m`) calculation and vector **PDF Report** export + multi-sheet **DXF** export.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

use egui::{Color32, Pos2, Rect, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_feature_fabrication::nest::{
    AttachedPath, LayerRole, NestPart, NestResult, SheetResult, SheetSpec, auto_rotations_for, infer_layer_role, load_dxf_part, nest_parts_live,
};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::{self, Button};

/// Rotation preset choices. Index `0` (`Auto (optimize)`) selects optimal angles per part.
const ROTATION_LABELS: [&str; 5] = ["Auto (optimize)", "0°", "0° / 90°", "0° / 90° / 180° / 270°", "45° step"];

const MATERIAL_PRESETS: [(&str, f64); 5] =
    [("S235JR", 7850.0), ("AISI 304", 7930.0), ("AISI 316L", 7980.0), ("Al 5052", 2680.0), ("Galvanized", 7850.0)];

const CURRENCIES: [&str; 3] = ["€", "$", "₺"];

fn material_density_kg_m3(material: &str) -> f64 {
    if let Some((_, d)) = MATERIAL_PRESETS.iter().find(|(name, _)| name.eq_ignore_ascii_case(material.trim())) {
        return *d;
    }
    let up = material.to_ascii_uppercase();
    if up.contains("316") {
        7980.0
    } else if up.contains("304") || up.contains("AISI") || up.contains("INOX") || up.contains("STAINLESS") {
        7930.0
    } else if up.contains("ALUMIN") || up.contains("5052") || up.contains("6061") || up.starts_with("AL ") || up == "AL" {
        2680.0
    } else if up.contains("BRASS") {
        8500.0
    } else if up.contains("COPPER") {
        8960.0
    } else {
        7850.0
    }
}

/// Extracts a part quantity from common Turkish/English DXF naming patterns such as
/// `"1882-R1-S10; 2mm - AISI316L - 2 ADET"`, `"bracket_5_pcs"`, `"plate 4 pieces"`, `"qty 3"`.
fn parse_quantity_from_name(name: &str) -> Option<usize> {
    let tokens: Vec<String> = name.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase()).collect();
    let suffix_words = ["adet", "adt", "tane", "pcs", "pc", "piece", "pieces", "unit", "units", "ea"];
    let prefix_words = ["qty", "adet", "pcs"];

    for w in tokens.windows(2) {
        if suffix_words.contains(&w[1].as_str())
            && let Ok(n) = w[0].parse::<usize>()
            && n > 0
            && n <= 100_000
        {
            return Some(n);
        }
        if prefix_words.contains(&w[0].as_str())
            && let Ok(n) = w[1].parse::<usize>()
            && n > 0
            && n <= 100_000
        {
            return Some(n);
        }
    }
    None
}

/// Extracts a sheet-metal thickness in millimetres from a filename or folder name such as
/// `"1882-R1-S13; 1,5mm - AISI316L - 6 ADET"`, `"2mm_S235"`, `"3.0 mm"`, `"t=1.5"`, or `"t2.5"`.
/// Accepts both `.` and `,` decimal separators and clamps to realistic sheet thickness `0.1..=200.0 mm`.
fn parse_thickness_mm_from_text(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let lower = text.to_ascii_lowercase();
    let lb = lower.as_bytes();
    let mut i = 0;
    while i < lb.len() {
        if lb[i].is_ascii_digit() {
            let start = i;
            let mut seen_sep = false;
            while i < lb.len() {
                let c = lb[i];
                if c.is_ascii_digit() {
                    i += 1;
                } else if (c == b'.' || c == b',') && !seen_sep {
                    seen_sep = true;
                    i += 1;
                } else {
                    break;
                }
            }
            let num_end = i;
            while i < lb.len() && lb[i] == b' ' {
                i += 1;
            }
            let rest = &lower[i..];
            let followed_by_mm = rest.starts_with("mm") && rest.as_bytes().get(2).is_none_or(|c| !c.is_ascii_alphabetic());
            let preceded_by_t = start > 0 && {
                let prev = lower[..start].trim_end();
                let pb = prev.as_bytes();
                (pb.last() == Some(&b't') && pb.len() >= 2 && !pb[pb.len() - 2].is_ascii_alphabetic())
                    || (pb.last() == Some(&b'=') && pb.len() >= 2 && pb[pb.len() - 2] == b't')
                    || prev == "t"
            };
            if followed_by_mm || preceded_by_t {
                let num_str = text[start..num_end].replace(',', ".");
                if let Ok(val) = num_str.parse::<f64>()
                    && val >= 0.1
                    && val <= 200.0
                {
                    let _ = bytes;
                    return Some(val);
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Detects thickness from a DXF path by checking the filename first, then its parent folder name.
fn detect_thickness_from_path(path: &str) -> Option<f64> {
    let p = std::path::Path::new(path);
    if let Some(stem) = p.file_stem().and_then(|s| s.to_str())
        && let Some(t) = parse_thickness_mm_from_text(stem)
    {
        return Some(t);
    }
    if let Some(folder) = p.parent().and_then(|d| d.file_name()).and_then(|s| s.to_str())
        && let Some(t) = parse_thickness_mm_from_text(folder)
    {
        return Some(t);
    }
    None
}

fn preset_rotations(idx: usize) -> Option<&'static [f64]> {
    match idx {
        0 => None, // auto optimize per part
        1 => Some(&[0.0]),
        2 => Some(&[0.0, 90.0]),
        3 => Some(&[0.0, 90.0, 180.0, 270.0]),
        4 => Some(&[0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0]),
        _ => None,
    }
}

/// Detects a common sheet-metal material grade from a body name, filename, or parent folder name.
fn parse_material_from_text(text: &str) -> Option<String> {
    let up = text.to_ascii_uppercase();
    if up.contains("316L") || up.contains("AISI316") || up.contains("AISI 316") || up.contains("1.4404") || up.contains("1.4401") {
        Some("AISI 316L".into())
    } else if up.contains("304L") || up.contains("304") || up.contains("INOX") || up.contains("STAINLESS") || up.contains("1.4301") {
        Some("AISI 304".into())
    } else if up.contains("S355") || up.contains("ST52") {
        Some("S355JR".into())
    } else if up.contains("S235") || up.contains("ST37") || up.contains("DC01") || up.contains("DKP") || up.contains("HRP") {
        Some("S235JR".into())
    } else if up.contains("6061") {
        Some("Al 6061".into())
    } else if up.contains("5052") || up.contains("ALUMIN") || up.contains("ALMG3") || up.contains("5754") {
        Some("Al 5052".into())
    } else if up.contains("GALV") || up.contains("DX51") || up.contains("SGCC") {
        Some("Galvanized".into())
    } else {
        None
    }
}

/// Detects material from a DXF path by checking the filename first, then its parent folder name.
fn detect_material_from_path(path: &str) -> Option<String> {
    let p = std::path::Path::new(path);
    if let Some(stem) = p.file_stem().and_then(|s| s.to_str())
        && let Some(m) = parse_material_from_text(stem)
    {
        return Some(m);
    }
    if let Some(folder) = p.parent().and_then(|d| d.file_name()).and_then(|s| s.to_str())
        && let Some(m) = parse_material_from_text(folder)
    {
        return Some(m);
    }
    None
}

/// Standard industrial fiber-laser part-to-part gap / kerf defaults (mm) by sheet thickness.
fn default_gap_for_thickness_mm(t_mm: f64) -> f64 {
    if t_mm <= 2.0 {
        3.0
    } else if t_mm <= 3.0 {
        4.0
    } else if t_mm <= 5.0 {
        5.0
    } else if t_mm <= 8.0 {
        6.0
    } else if t_mm <= 12.0 {
        8.0
    } else if t_mm <= 15.0 {
        10.0
    } else {
        12.0
    }
}

const STANDARD_GAP_THICKNESSES: [f64; 12] = [1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 20.0];

/// Returns `true` when a body name looks like a standard structural steel profile (angle, tube,
/// beam, channel) rather than a sheet-metal part so STEP recognition can skip it cleanly.
fn looks_like_profile_name(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    const MARKERS: &[&str] = &[
        "10056", "10219", "10210", "10365", "10025", "1025", "30245", "3192", "SHS", "RHS", "CHS", "IPE", "HEA", "HEB", "HEM", "UPN", "UPE", "PFC",
        "HSS", "RSC",
    ];
    if MARKERS.iter().any(|m| up.contains(m)) {
        return true;
    }
    // Common angle/profile prefixes like "L50x50x5" or "L 25x25x3".
    for token in up.split(|c: char| !c.is_alphanumeric() && c != 'X') {
        if let Some(rest) = token.strip_prefix('L')
            && rest.contains('X')
            && rest.chars().next().is_some_and(|c| c.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

/// One imported DXF file entry in the nesting list.
#[derive(Clone, Debug)]
pub struct DxfEntry {
    pub path: String,
    pub name: String,
    pub quantity: usize,
    pub detected_thickness_mm: Option<f64>,
    pub detected_material: Option<String>,
    pub layers: BTreeMap<String, String>,
}

struct RunningJob {
    progress: Arc<Mutex<(usize, usize)>>,
    snapshot: Arc<Mutex<Option<Value>>>,
    cancel: Arc<AtomicBool>,
    rx: std::sync::mpsc::Receiver<Result<(NestResult, Vec<(f64, f64)>, Vec<f64>, Vec<String>), String>>,
    started: std::time::Instant,
}

/// One selectable raw sheet stock size with an optional quantity cap (`0` = unlimited).
#[derive(Clone, Debug)]
pub struct SheetStockRow {
    pub enabled: bool,
    pub width: f64,
    pub height: f64,
    pub quantity: usize,
    pub custom: bool,
}

/// Persistent UI state for the 2D Nesting window.
pub struct NestingPanel {
    pub open: bool,
    pub sheet_width: f64,
    pub sheet_height: f64,
    pub stock_sheets: Vec<SheetStockRow>,
    pub thickness_mm: f64,
    pub use_inches: bool,
    pub group_by_thickness: bool,
    pub group_by_material: bool,
    pub material: String,
    pub margin_x: f64,
    pub margin_y: f64,
    pub spacing: f64,
    pub max_sheets: usize,
    pub set_multiplier: usize,
    pub rotation_preset: usize,
    pub custom_presets: Vec<(String, f64, f64)>,
    pub body_quantities: BTreeMap<String, usize>,
    pub body_thicknesses: BTreeMap<String, f64>,
    pub body_materials: BTreeMap<String, String>,
    pub gap_by_thickness: BTreeMap<i64, f64>,
    pub disabled_bodies: BTreeSet<String>,
    pub removed_bodies: BTreeSet<String>,
    pub body_col_widths: [f32; 5],
    pub body_table_h: f32,
    pub dxf_files: Vec<DxfEntry>,
    pub dxf_path_input: String,
    pub active_sheet: usize,
    pub active_group_filter: Option<(i64, String)>,
    pub selected_preview: Option<String>,
    pub show_part_preview: bool,
    preview_cache: BTreeMap<String, Result<NestPart, String>>,
    // Cost & time estimation parameters
    pub feed_rate_m_per_min: f64,
    pub pierce_time_sec: f64,
    pub machine_rate_per_hour: f64,
    pub gas_cost_per_hour: f64,
    pub load_cost_per_sheet: f64,
    pub use_sheet_price: bool,
    pub sheet_price: f64,
    pub material_price_per_kg: f64,
    pub currency_idx: usize,
    pub last_result: Option<Value>,
    pub last_nest: Option<NestResult>,
    pub last_sheet_spec: Option<SheetSpec>,
    pub last_sheet_dims: Vec<(f64, f64)>,
    pub last_sheet_thicknesses: Vec<f64>,
    pub last_sheet_materials: Vec<String>,
    pub last_requested: BTreeMap<String, usize>,
    pub error: Option<String>,
    pub status: Option<String>,
    job: Option<RunningJob>,
}

impl Default for NestingPanel {
    fn default() -> Self {
        Self {
            open: true,
            sheet_width: 1500.0,
            sheet_height: 3000.0,
            stock_sheets: vec![
                SheetStockRow { enabled: false, width: 1000.0, height: 2000.0, quantity: 0, custom: false },
                SheetStockRow { enabled: false, width: 1250.0, height: 2500.0, quantity: 0, custom: false },
                SheetStockRow { enabled: true, width: 1500.0, height: 3000.0, quantity: 0, custom: false },
                SheetStockRow { enabled: false, width: 2000.0, height: 4000.0, quantity: 0, custom: false },
            ],
            thickness_mm: 2.0,
            use_inches: false,
            group_by_thickness: false,
            group_by_material: false,
            material: "AISI 304".into(),
            margin_x: 10.0,
            margin_y: 10.0,
            spacing: 5.0,
            max_sheets: 0,
            set_multiplier: 1,
            rotation_preset: 0, // Auto (optimize)
            custom_presets: Vec::new(),
            body_quantities: BTreeMap::new(),
            body_thicknesses: BTreeMap::new(),
            body_materials: BTreeMap::new(),
            gap_by_thickness: STANDARD_GAP_THICKNESSES.iter().map(|&t| ((t * 100.0).round() as i64, default_gap_for_thickness_mm(t))).collect(),
            disabled_bodies: BTreeSet::new(),
            removed_bodies: BTreeSet::new(),
            body_col_widths: [200.0, 92.0, 72.0, 58.0, 60.0],
            body_table_h: 210.0,
            dxf_files: Vec::new(),
            dxf_path_input: String::new(),
            active_sheet: 0,
            active_group_filter: None,
            selected_preview: None,
            show_part_preview: true,
            preview_cache: BTreeMap::new(),
            feed_rate_m_per_min: 3.5,
            pierce_time_sec: 0.8,
            machine_rate_per_hour: 120.0,
            gas_cost_per_hour: 18.0,
            load_cost_per_sheet: 5.0,
            use_sheet_price: false,
            sheet_price: 120.0,
            material_price_per_kg: 3.50,
            currency_idx: 0,
            last_result: None,
            last_nest: None,
            last_sheet_spec: None,
            last_sheet_dims: Vec::new(),
            last_sheet_thicknesses: Vec::new(),
            last_sheet_materials: Vec::new(),
            last_requested: BTreeMap::new(),
            error: None,
            status: None,
            job: None,
        }
    }
}

impl NestingPanel {
    fn reset_job(&mut self) {
        self.dxf_files.clear();
        self.dxf_path_input.clear();
        self.disabled_bodies.clear();
        self.removed_bodies.clear();
        self.active_sheet = 0;
        self.active_group_filter = None;
        self.selected_preview = None;
        self.preview_cache.clear();
        self.last_result = None;
        self.last_nest = None;
        self.last_sheet_spec = None;
        self.last_sheet_dims.clear();
        self.last_sheet_thicknesses.clear();
        self.last_sheet_materials.clear();
        self.last_requested.clear();
        self.error = None;
        self.status = Some("Started new nesting job.".into());
    }
}

/// Scans an ASCII DXF file's layer names and assigns default roles (`cut`, `attach`, `ignore`).
fn scan_dxf_layers(path: &str) -> Result<BTreeMap<String, String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Could not read DXF `{path}`: {e}"))?;
    let mut layers = BTreeMap::new();
    let mut lines = text.lines();
    let mut in_entity = false;
    while let (Some(code_s), Some(val)) = (lines.next(), lines.next()) {
        let Ok(code) = code_s.trim().parse::<i32>() else { continue };
        let val = val.trim();
        if code == 0 {
            in_entity = matches!(val, "LWPOLYLINE" | "POLYLINE" | "LINE" | "CIRCLE" | "ARC" | "ELLIPSE" | "SPLINE" | "TEXT" | "MTEXT");
        } else if code == 8 && in_entity && !val.is_empty() {
            layers.entry(val.to_string()).or_insert_with(|| infer_layer_role(val).name().to_string());
        }
    }
    if layers.is_empty() {
        layers.insert("0".into(), "cut".into());
    }
    Ok(layers)
}

fn add_dxf_path(panel: &mut NestingPanel, raw_path: &str) -> usize {
    let trimmed = raw_path.trim().trim_matches('"').to_string();
    if trimmed.is_empty() {
        return 0;
    }
    let path_obj = std::path::Path::new(&trimmed);
    if path_obj.is_dir() {
        let mut added = 0usize;
        match std::fs::read_dir(path_obj) {
            Ok(entries) => {
                let mut dxf_paths: Vec<String> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file() && p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("dxf")))
                    .map(|p| p.display().to_string())
                    .collect();
                dxf_paths.sort();
                for p in dxf_paths {
                    added += add_dxf_single(panel, &p);
                }
                if added == 0 {
                    panel.error = Some(format!("No .dxf files found in `{trimmed}`."));
                }
            }
            Err(err) => {
                panel.error = Some(format!("Could not read folder `{trimmed}`: {err}"));
            }
        }
        return added;
    }
    add_dxf_single(panel, &trimmed)
}

fn add_dxf_single(panel: &mut NestingPanel, trimmed: &str) -> usize {
    if let Some(existing) = panel.dxf_files.iter_mut().find(|e| e.path.eq_ignore_ascii_case(trimmed)) {
        existing.quantity = existing.quantity.saturating_add(1);
        panel.selected_preview = Some(format!("dxf:{}", existing.path));
        panel.error = None;
        return 1;
    }
    match scan_dxf_layers(trimmed) {
        Ok(layers) => {
            let name = std::path::Path::new(trimmed).file_stem().and_then(|s| s.to_str()).unwrap_or("DXF").to_string();
            let qty = parse_quantity_from_name(&name).unwrap_or(1);
            let detected_thickness_mm = detect_thickness_from_path(trimmed);
            let detected_material = detect_material_from_path(trimmed);
            let key = format!("dxf:{trimmed}");
            panel.dxf_files.push(DxfEntry { path: trimmed.to_string(), name, quantity: qty, detected_thickness_mm, detected_material, layers });
            panel.preview_cache.remove(&key);
            panel.selected_preview = Some(key);
            panel.error = None;
            1
        }
        Err(err) => {
            panel.error = Some(err);
            0
        }
    }
}

fn build_params(panel: &NestingPanel, export_dir: Option<&str>) -> Value {
    let mult = panel.set_multiplier.max(1);
    let quantities: serde_json::Map<String, Value> = panel.body_quantities.iter().map(|(k, v)| (k.clone(), json!(v.saturating_mul(mult)))).collect();
    let dxf_files: Vec<Value> = panel
        .dxf_files
        .iter()
        .map(|entry| {
            let roles: serde_json::Map<String, Value> = entry.layers.iter().map(|(l, r)| (l.clone(), json!(r))).collect();
            json!({
                "path": entry.path,
                "quantity": entry.quantity.saturating_mul(mult),
                "layer_roles": roles,
            })
        })
        .collect();
    let mut params = json!({
        "width_mm": panel.sheet_width,
        "height_mm": panel.sheet_height,
        "thickness_mm": panel.thickness_mm,
        "margin_x_mm": panel.margin_x,
        "margin_y_mm": panel.margin_y,
        "spacing_mm": panel.spacing,
        "quantities": quantities,
        "dxf_files": dxf_files,
    });
    if let Some(rotations) = preset_rotations(panel.rotation_preset) {
        params["rotations_deg"] = json!(rotations);
    }
    if panel.max_sheets > 0 {
        params["max_sheets"] = json!(panel.max_sheets);
    }
    if let Some(dir) = export_dir {
        params["export_dir"] = json!(dir);
    }
    params
}

/// Renders the 2D Nesting Studio window when open.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut panel) = app.nesting_panel.take() else { return };
    if !panel.open {
        return;
    }

    // Compute exact placement counts per component ID by walking `doc.occurrences` upward to root `0`
    // (memoized DAG walk: if a subassembly is placed 3× and a part sits inside it 2×, total = 6),
    // then map each body name (`frame.0`) via its owning component ID (`frame.1: u64`).
    let (instance_counts, total_frames, total_occurrences, all_sheet_bodies): (BTreeMap<String, usize>, usize, usize, Vec<String>) = {
        let state = app.session.model.state();
        let frames = app.session.doc.body_frames(&state);
        let frames_len = frames.len();
        let occ_len = app.session.doc.occurrences.len();
        let mut parents_of: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        for occ in &app.session.doc.occurrences {
            parents_of.entry(occ.component).or_default().push(occ.parent);
        }
        fn comp_qty(comp: u64, parents_of: &BTreeMap<u64, Vec<u64>>, memo: &mut BTreeMap<u64, usize>, depth: usize) -> usize {
            if comp == 0 || depth > 64 {
                return usize::from(comp == 0);
            }
            if let Some(&c) = memo.get(&comp) {
                return c;
            }
            let sum: usize = parents_of.get(&comp).into_iter().flatten().map(|&p| comp_qty(p, parents_of, memo, depth + 1)).sum();
            let qty = sum.max(1);
            memo.insert(comp, qty);
            qty
        }
        let mut memo: BTreeMap<u64, usize> = BTreeMap::new();
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for frame in &frames {
            let qty = comp_qty(frame.1, &parents_of, &mut memo, 0);
            counts.entry(frame.0.clone()).and_modify(|v| *v = (*v).max(qty)).or_insert(qty);
        }
        let bodies = state.surface_sheets.iter().map(|s| s.body.clone()).collect();
        (counts, frames_len, occ_len, bodies)
    };
    for body in &all_sheet_bodies {
        let auto_qty = instance_counts.get(body).copied().unwrap_or(1).max(1);
        panel.body_quantities.entry(body.clone()).or_insert(auto_qty);
        if !panel.body_materials.contains_key(body) {
            let detected = app
                .session
                .doc
                .materials
                .get(body)
                .cloned()
                .filter(|m| !m.trim().is_empty())
                .or_else(|| parse_material_from_text(body))
                .unwrap_or_else(|| panel.material.clone());
            panel.body_materials.insert(body.clone(), detected);
        }
    }
    let sheet_bodies: Vec<String> = all_sheet_bodies.into_iter().filter(|b| !panel.removed_bodies.contains(b)).collect();

    let mut run_now = false;
    let mut recognize_sheet_now = false;
    let mut sync_qty_now = false;
    let mut export_dxf_now = false;
    let mut export_pdf_now = false;
    let mut browse_dxf_now = false;
    let mut browse_folder_now = false;
    let mut cancel_now = false;
    let mut open = panel.open;
    let t = Tokens::get();

    // Poll background nesting worker if running (and pull live partial sheet snapshots).
    if let Some(job) = &panel.job {
        ctx.request_repaint();
        if let Ok(mut snap) = job.snapshot.try_lock()
            && let Some(live) = snap.take()
        {
            panel.last_result = Some(live);
        }
        if let Ok(outcome) = job.rx.try_recv() {
            let elapsed = job.started.elapsed().as_secs_f32();
            let was_cancelled = job.cancel.load(Ordering::Relaxed);
            panel.job = None;
            match outcome {
                Ok((res, dims, thicknesses, materials)) => {
                    panel.active_sheet = 0;
                    panel.active_group_filter = None;
                    panel.error = None;
                    let cut_str = if panel.use_inches {
                        format!("{:.2} ft", res.total_cut_length_mm() / 304.8)
                    } else {
                        format!("{:.2} m", res.total_cut_length_mm() / 1000.0)
                    };
                    panel.status = Some(if was_cancelled {
                        format!("Cancelled — partial layout on {} sheet(s) ({elapsed:.2}s).", res.sheets.len())
                    } else {
                        format!(
                            "Nested onto {} sheet(s) — {:.1}% utilization — cut {cut_str} ({elapsed:.2}s).",
                            res.sheets.len(),
                            res.total_utilization_pct
                        )
                    });
                    panel.last_result = Some(result_to_json(&res));
                    panel.last_sheet_dims = dims;
                    panel.last_sheet_thicknesses = thicknesses;
                    panel.last_sheet_materials = materials;
                    panel.last_nest = Some(res);
                }
                Err(err) => {
                    panel.error = Some(err);
                    panel.status = None;
                }
            }
        }
    }
    let is_running = panel.job.is_some();
    let has_result = panel.last_nest.as_ref().is_some_and(|r| !r.sheets.is_empty());

    ui_kit::Container::new(ctx, ui_kit::Surface::Feature)
        .window("2D Nesting Studio")
        .id(egui::Id::unique("nesting_studio_v3"))
        .open(&mut open)
        .resizable(true)
        .default_size(vec2(1140.0, 700.0))
        .min_size(vec2(760.0, 480.0))
        .show(ctx, |ui| {
            // Modern top action + KPI pill bar
            egui::Frame::NONE
                .fill(t.panel)
                .stroke(Stroke::new(1.0, t.border))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled_ui(!is_running, |ui| ui_kit::button(ui, "Run Nesting", Button::Primary)).inner.clicked() {
                            run_now = true;
                        }
                        if is_running && ui_kit::button(ui, "Cancel", Button::Normal).clicked() {
                            cancel_now = true;
                        }
                        if ui.add_enabled_ui(!is_running, |ui| ui_kit::button(ui, "New Job", Button::Normal)).inner.clicked() {
                            panel.reset_job();
                        }
                        if ui.add_enabled_ui(!is_running, |ui| ui_kit::button(ui, "Export DXF…", Button::Normal)).inner.clicked() {
                            export_dxf_now = true;
                        }
                        if ui.add_enabled_ui(!is_running && has_result, |ui| ui_kit::button(ui, "Export PDF Report…", Button::Normal)).inner.clicked() {
                            export_pdf_now = true;
                        }
                        if let Some(res) = &panel.last_result {
                            let count = res["sheet_count"].as_u64().unwrap_or(0);
                            let util = res["total_utilization_pct"].as_f64().unwrap_or(0.0);
                            let cut_m = res["total_cut_length_mm"].as_f64().unwrap_or(0.0) / 1000.0;
                            let unplaced = res["unplaced"].as_array().map_or(0, Vec::len);
                            ui.add_space(6.0);
                            ui.separator();
                            ui.add_space(4.0);
                            let kpi = |ui: &mut egui::Ui, label: &str, value: String, color: Color32| {
                                egui::Frame::NONE
                                    .stroke(Stroke::new(1.0, t.border))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(8, 3))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(egui::RichText::new(label).size(10.0).color(t.text_dim));
                                            ui.label(egui::RichText::new(value).size(11.5).strong().color(color));
                                        });
                                    });
                            };
                            kpi(ui, "SHEETS", count.to_string(), t.text);
                            kpi(ui, "UTIL", format!("{util:.1}%"), t.accent);
                            let cut_kpi = if panel.use_inches {
                                format!("{:.1} ft", cut_m * 3.28084)
                            } else {
                                format!("{cut_m:.1} m")
                            };
                            kpi(ui, "CUT", cut_kpi, t.text);
                            let t_kpi = if panel.use_inches {
                                format!("{} {:.3}\"", panel.material, panel.thickness_mm / 25.4)
                            } else {
                                format!("{} {:.2}mm", panel.material, panel.thickness_mm)
                            };
                            kpi(ui, "MAT", t_kpi, t.text);
                            if unplaced > 0 {
                                kpi(ui, "UNPLACED", unplaced.to_string(), t.error);
                            }
                        }
                    });
                });
            if let Some(job) = &panel.job {
                let (done, total) = job.progress.lock().map(|g| *g).unwrap_or((0, 0));
                let frac = if total > 0 { (done as f32 / total as f32).clamp(0.0, 1.0) } else { 0.0 };
                let elapsed = job.started.elapsed().as_secs_f32();
                ui.add(
                    egui::ProgressBar::new(frac)
                        .text(format!("Placing {done} / {total} ({:.0}%)  —  {elapsed:.1}s", frac * 100.0))
                        .animate(true),
                );
            }
            if let Some(err) = &panel.error {
                ui.colored_label(t.error, err);
            }
            if let Some(msg) = &panel.status {
                ui.colored_label(t.form_success, msg);
            }
            ui.separator();

            ui.columns(2, |cols| {
                // Left column: pinned top settings panels + independently scrolling DXF / Unplaced lists below.
                let left = &mut cols[0];
                let card_frame = || {
                    egui::Frame::NONE
                        .fill(t.panel)
                        .stroke(Stroke::new(1.0, t.border))
                        .corner_radius(6.0)
                        .inner_margin(egui::Margin::symmetric(10, 7))
                };

                card_frame().show(left, |ui| {
                    // Populate gap defaults for any newly detected thicknesses from model or DXF files.
                    let mut detected_ts: BTreeSet<i64> = BTreeSet::new();
                    for b in &sheet_bodies {
                        if let Some(&bt) = panel.body_thicknesses.get(b) {
                            let k = (bt * 100.0).round() as i64;
                            detected_ts.insert(k);
                            panel.gap_by_thickness.entry(k).or_insert_with(|| default_gap_for_thickness_mm(bt));
                        }
                    }
                    for entry in &panel.dxf_files {
                        if let Some(dt) = entry.detected_thickness_mm {
                            let k = (dt * 100.0).round() as i64;
                            detected_ts.insert(k);
                            panel.gap_by_thickness.entry(k).or_insert_with(|| default_gap_for_thickness_mm(dt));
                        }
                    }
                    let card_w = ui.available_width();
                    let side_by_side = card_w >= 680.0;
                    let draw_stock_controls = |ui: &mut egui::Ui, panel: &mut NestingPanel| {
                        ui_kit::section_heading(ui, "Sheet Stock (checked sizes & qty, 0 = ∞)");
                        let mut remove_stock: Option<usize> = None;
                        ui.horizontal_wrapped(|ui| {
                            for (idx, row) in panel.stock_sheets.iter_mut().enumerate() {
                                egui::Frame::NONE
                                    .stroke(Stroke::new(1.0, if row.enabled { t.accent } else { t.border }))
                                    .corner_radius(4.0)
                                    .inner_margin(egui::Margin::symmetric(5, 2))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.checkbox(&mut row.enabled, format!("{:.0}×{:.0}", row.width, row.height));
                                            ui.add_sized([42.0, 17.0], egui::DragValue::new(&mut row.quantity).range(0..=10_000).prefix("×"))
                                                .on_hover_text("Stock sheet count (0 = unlimited)");
                                            if row.custom && ui.small_button("×").on_hover_text("Remove custom sheet size").clicked() {
                                                remove_stock = Some(idx);
                                            }
                                        });
                                    });
                            }
                        });
                        if let Some(idx) = remove_stock {
                            panel.stock_sheets.remove(idx);
                        }
                        ui.add_space(3.0);

                        egui::Grid::new("nesting_sheet_grid")
                            .num_columns(5)
                            .spacing([8.0, 4.0])
                            .show(ui, |ui| {
                                ui.add_sized([92.0, 20.0], egui::Label::new("Add W (mm)"));
                                ui.add_sized([70.0, 20.0], egui::DragValue::new(&mut panel.sheet_width).range(10.0..=10_000.0).speed(5.0));
                                ui.add_sized([92.0, 20.0], egui::Label::new("Add H (mm)"));
                                ui.add_sized([70.0, 20.0], egui::DragValue::new(&mut panel.sheet_height).range(10.0..=10_000.0).speed(5.0));
                                if ui.small_button("+ Add Size").on_hover_text("Add custom W×H to stock list").clicked() {
                                    let w = panel.sheet_width;
                                    let h = panel.sheet_height;
                                    if let Some(existing) = panel.stock_sheets.iter_mut().find(|r| (r.width - w).abs() < 0.1 && (r.height - h).abs() < 0.1) {
                                        existing.enabled = true;
                                    } else {
                                        panel.stock_sheets.push(SheetStockRow { enabled: true, width: w, height: h, quantity: 0, custom: true });
                                    }
                                }
                                ui.end_row();

                                let t_label = if panel.group_by_thickness { "Default t (mm)" } else { "Thickness (mm)" };
                                ui.add_sized([92.0, 20.0], egui::Label::new(t_label))
                                    .on_hover_text("Used as default thickness when a part has no detected thickness");
                                ui.add_sized(
                                    [70.0, 20.0],
                                    egui::DragValue::new(&mut panel.thickness_mm).range(0.1..=200.0).speed(0.1).fixed_decimals(2),
                                );
                                ui.add_sized([92.0, 20.0], egui::Label::new("Max sheets (0=∞)"));
                                ui.add_sized([70.0, 20.0], egui::DragValue::new(&mut panel.max_sheets).range(0..=1000));
                                ui.label("");
                                ui.end_row();

                                ui.add_sized([92.0, 20.0], egui::Label::new("Margin W (mm)"));
                                ui.add_sized([70.0, 20.0], egui::DragValue::new(&mut panel.margin_x).range(0.0..=500.0).speed(0.5));
                                ui.add_sized([92.0, 20.0], egui::Label::new("Margin H (mm)"));
                                ui.add_sized([70.0, 20.0], egui::DragValue::new(&mut panel.margin_y).range(0.0..=500.0).speed(0.5));
                                ui.label("");
                                ui.end_row();

                                let gap_label = if panel.group_by_thickness { "Fallback Gap" } else { "Kerf / Gap (mm)" };
                                ui.add_sized([92.0, 20.0], egui::Label::new(gap_label))
                                    .on_hover_text("When Group by thickness is on, each thickness uses the Gap by Thickness table");
                                ui.add_sized([70.0, 20.0], egui::DragValue::new(&mut panel.spacing).range(0.0..=500.0).speed(0.5));
                                ui.add_sized([92.0, 20.0], egui::Label::new("Set / Kit Qty"));
                                ui.add_sized([70.0, 20.0], egui::DragValue::new(&mut panel.set_multiplier).range(1..=10_000).prefix("×"));
                                if panel.set_multiplier > 1 {
                                    ui.colored_label(t.accent, format!("all ×{}", panel.set_multiplier));
                                } else {
                                    ui.label("");
                                }
                                ui.end_row();
                            });

                        ui.add_space(3.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.add_sized([92.0, 20.0], egui::Label::new("Material"));
                            ui.add(egui::TextEdit::singleline(&mut panel.material).desired_width(92.0));
                            for (mat, _) in MATERIAL_PRESETS {
                                if ui.selectable_label(panel.material.eq_ignore_ascii_case(mat), mat).clicked() {
                                    panel.material = mat.to_string();
                                }
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.add_sized([92.0, 20.0], egui::Label::new("Rotation"));
                            for (idx, label) in ROTATION_LABELS.iter().enumerate() {
                                if ui.selectable_label(panel.rotation_preset == idx, *label).clicked() {
                                    panel.rotation_preset = idx;
                                }
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.add_sized([92.0, 20.0], egui::Label::new("Units"));
                            ui.selectable_value(&mut panel.use_inches, false, "mm");
                            ui.selectable_value(&mut panel.use_inches, true, "in");
                            ui.separator();
                            ui.checkbox(&mut panel.group_by_thickness, "Group by thickness");
                            ui.checkbox(&mut panel.group_by_material, "Group by material");
                        });
                    };

                    let draw_gap_table = |ui: &mut egui::Ui, panel: &mut NestingPanel| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("GAP / KERF BY THICKNESS").size(11.0).strong().color(t.text));
                            if ui
                                .small_button("Reset Defaults")
                                .on_hover_text("Reset part-to-part gaps to standard fiber-laser defaults")
                                .clicked()
                            {
                                let keys: Vec<i64> = panel.gap_by_thickness.keys().copied().collect();
                                for k in keys {
                                    let t_mm = k as f64 / 100.0;
                                    panel.gap_by_thickness.insert(k, default_gap_for_thickness_mm(t_mm));
                                }
                            }
                        });
                        ui.add_space(3.0);
                        let keys: Vec<i64> = if !detected_ts.is_empty() {
                            detected_ts.iter().copied().collect()
                        } else {
                            STANDARD_GAP_THICKNESSES.iter().map(|&t| (t * 100.0).round() as i64).collect()
                        };
                        egui::Frame::NONE
                            .stroke(Stroke::new(1.0, t.border))
                            .corner_radius(4.0)
                            .inner_margin(egui::Margin::symmetric(6, 4))
                            .show(ui, |ui| {
                                // Fixed 2-pair header (`t | Gap | t | Gap`)
                                egui::Grid::new("nesting_gap_hdr")
                                    .num_columns(4)
                                    .spacing([8.0, 2.0])
                                    .show(ui, |ui| {
                                        for _ in 0..2 {
                                            ui.add_sized([54.0, 16.0], egui::Label::new(egui::RichText::new("t (mm)").size(10.0).strong().color(t.text_dim)));
                                            ui.add_sized([56.0, 16.0], egui::Label::new(egui::RichText::new("Gap (mm)").size(10.0).strong().color(t.text_dim)));
                                        }
                                        ui.end_row();
                                    });
                                ui.add_space(2.0);
                                egui::ScrollArea::vertical()
                                    .id_salt("nesting_gap_tbl_scroll")
                                    .max_height(138.0)
                                    .auto_shrink([false, false])
                                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                    .show(ui, |ui| {
                                        egui::Grid::new("nesting_gap_tbl")
                                            .num_columns(4)
                                            .striped(true)
                                            .spacing([8.0, 3.0])
                                            .show(ui, |ui| {
                                                for pair in keys.chunks(2) {
                                                    for &k in pair {
                                                        let t_mm = k as f64 / 100.0;
                                                        let gap = panel
                                                            .gap_by_thickness
                                                            .entry(k)
                                                            .or_insert_with(|| default_gap_for_thickness_mm(t_mm));
                                                        ui.add_sized(
                                                            [54.0, 18.0],
                                                            egui::Label::new(egui::RichText::new(format!("{t_mm:.1}mm")).size(10.5).strong().color(t.accent)),
                                                        );
                                                        ui.add_sized(
                                                            [56.0, 18.0],
                                                            egui::DragValue::new(gap).range(0.0..=50.0).speed(0.1).fixed_decimals(1),
                                                        )
                                                        .on_hover_text(format!("Part gap / kerf for {t_mm:.1} mm sheets (mm)"));
                                                    }
                                                    if pair.len() == 1 {
                                                        ui.label("");
                                                        ui.label("");
                                                    }
                                                    ui.end_row();
                                                }
                                            });
                                    });
                            });
                    };

                    if side_by_side {
                        ui.columns(2, |stock_cols| {
                            draw_stock_controls(&mut stock_cols[0], &mut panel);
                            draw_gap_table(&mut stock_cols[1], &mut panel);
                        });
                    } else {
                        draw_stock_controls(ui, &mut panel);
                        ui.add_space(6.0);
                        draw_gap_table(ui, &mut panel);
                    }
                    let _ = card_w;
                    // Thickness mismatch warning banner for DXF files whose detected thickness differs.
                    let mismatches: usize = panel
                        .dxf_files
                        .iter()
                        .filter(|e| e.detected_thickness_mm.is_some_and(|dt| (dt - panel.thickness_mm).abs() > 0.05))
                        .count();
                    if mismatches > 0 && !panel.group_by_thickness {
                        ui.horizontal(|ui| {
                            ui.colored_label(
                                Color32::from_rgb(245, 158, 11),
                                format!("Warning: {mismatches} DXF file(s) have a different thickness than {:.2} mm.", panel.thickness_mm),
                            );
                            if ui.small_button("Group by thickness").clicked() {
                                panel.group_by_thickness = true;
                            }
                        });
                    }
                });

                left.add_space(5.0);

                // Modern framed Cost & Time Estimation card (pinned, collapsible)
                card_frame().show(left, |ui| {
                        egui::CollapsingHeader::new(egui::RichText::new("Cost & Time Estimate").strong())
                            .id_salt("nesting_cost_section")
                            .default_open(false)
                            .show(ui, |ui| {
                                let cur = CURRENCIES.get(panel.currency_idx).copied().unwrap_or("€");
                                ui.horizontal(|ui| {
                                    ui.label("Currency:");
                                    for (ci, sym) in CURRENCIES.iter().enumerate() {
                                        if ui.selectable_label(panel.currency_idx == ci, *sym).clicked() {
                                            panel.currency_idx = ci;
                                        }
                                    }
                                    ui.separator();
                                    ui.label("Material pricing:");
                                    ui.selectable_value(&mut panel.use_sheet_price, false, "Per kg");
                                    ui.selectable_value(&mut panel.use_sheet_price, true, "Per sheet");
                                });
                                ui.add_space(3.0);

                                egui::Grid::new("nesting_cost_grid")
                                    .num_columns(4)
                                    .spacing([8.0, 5.0])
                                    .show(ui, |ui| {
                                        ui.add_sized([110.0, 20.0], egui::Label::new("Feed rate (m/min)"));
                                        ui.add_sized(
                                            [74.0, 20.0],
                                            egui::DragValue::new(&mut panel.feed_rate_m_per_min).range(0.1..=100.0).speed(0.1).fixed_decimals(1),
                                        );
                                        ui.add_sized([114.0, 20.0], egui::Label::new("Pierce time (s)"));
                                        ui.add_sized(
                                            [74.0, 20.0],
                                            egui::DragValue::new(&mut panel.pierce_time_sec).range(0.0..=30.0).speed(0.1).fixed_decimals(1),
                                        );
                                        ui.end_row();

                                        ui.add_sized([110.0, 20.0], egui::Label::new(format!("Machine ({cur}/hr)")));
                                        ui.add_sized(
                                            [74.0, 20.0],
                                            egui::DragValue::new(&mut panel.machine_rate_per_hour).range(0.0..=5000.0).speed(5.0).fixed_decimals(0),
                                        );
                                        ui.add_sized([114.0, 20.0], egui::Label::new(format!("Gas ({cur}/hr)")));
                                        ui.add_sized(
                                            [74.0, 20.0],
                                            egui::DragValue::new(&mut panel.gas_cost_per_hour).range(0.0..=1000.0).speed(1.0).fixed_decimals(1),
                                        );
                                        ui.end_row();

                                        ui.add_sized([110.0, 20.0], egui::Label::new(format!("Load ({cur}/sheet)")));
                                        ui.add_sized(
                                            [74.0, 20.0],
                                            egui::DragValue::new(&mut panel.load_cost_per_sheet).range(0.0..=500.0).speed(0.5).fixed_decimals(2),
                                        );
                                        if panel.use_sheet_price {
                                            ui.add_sized([114.0, 20.0], egui::Label::new(format!("Sheet ({cur}/sheet)")));
                                            ui.add_sized(
                                                [74.0, 20.0],
                                                egui::DragValue::new(&mut panel.sheet_price).range(0.0..=50_000.0).speed(5.0).fixed_decimals(2),
                                            );
                                        } else {
                                            ui.add_sized([114.0, 20.0], egui::Label::new(format!("Material ({cur}/kg)")));
                                            ui.add_sized(
                                                [74.0, 20.0],
                                                egui::DragValue::new(&mut panel.material_price_per_kg).range(0.0..=500.0).speed(0.1).fixed_decimals(2),
                                            );
                                        }
                                        ui.end_row();
                                    });

                                if let Some(nest) = &panel.last_nest {
                                    let spec = panel.last_sheet_spec.as_ref();
                                    let w = spec.map_or(panel.sheet_width, |s| s.width);
                                    let h = spec.map_or(panel.sheet_height, |s| s.height);
                                    let sheet_count = nest.sheets.len() as f64;
                                    let cut_m = nest.total_cut_length_mm() / 1000.0;
                                    let pierces = nest.total_pierce_count();
                                    let time_min = (cut_m / panel.feed_rate_m_per_min.max(0.01)) + (pierces as f64 * panel.pierce_time_sec / 60.0);
                                    let time_hr = time_min / 60.0;
                                    let density = material_density_kg_m3(&panel.material);
                                    let total_weight_kg = sheet_count * (w / 1000.0) * (h / 1000.0) * (panel.thickness_mm / 1000.0) * density;
                                    let cut_cost = time_hr * panel.machine_rate_per_hour;
                                    let gas_cost = time_hr * panel.gas_cost_per_hour;
                                    let load_cost = sheet_count * panel.load_cost_per_sheet;
                                    let mat_cost = if panel.use_sheet_price {
                                        sheet_count * panel.sheet_price
                                    } else {
                                        total_weight_kg * panel.material_price_per_kg
                                    };
                                    let total_cost = cut_cost + gas_cost + load_cost + mat_cost;
                                    ui.add_space(5.0);
                                    egui::Frame::NONE
                                        .stroke(Stroke::new(1.0, t.accent))
                                        .corner_radius(4.0)
                                        .inner_margin(egui::Margin::symmetric(8, 5))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "Time: {time_min:.1} min   |   Pierces: {pierces}   |   Weight: {total_weight_kg:.1} kg"
                                                ))
                                                .size(11.0)
                                                .color(t.text_dim),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "Cut: {cut_cost:.2} {cur}   |   Gas: {gas_cost:.2} {cur}   |   Load: {load_cost:.2} {cur}   |   Mat: {mat_cost:.2} {cur}"
                                                ))
                                                .size(11.0),
                                            );
                                            ui.label(
                                                egui::RichText::new(format!("TOTAL: {total_cost:.2} {cur}"))
                                                    .size(13.5)
                                                    .strong()
                                                    .color(t.accent),
                                            );
                                        });
                                } else {
                                    ui.weak("Run nesting to see estimated time & cost.");
                                }
                            });
                    });

                    left.add_space(5.0);
                    let active_body_count = sheet_bodies.iter().filter(|b| !panel.disabled_bodies.contains(*b)).count();
                    let disabled_body_count = sheet_bodies.len().saturating_sub(active_body_count);
                    let removed_body_count = panel.removed_bodies.len();
                    let total_body_pcs: usize = sheet_bodies
                        .iter()
                        .filter(|b| !panel.disabled_bodies.contains(*b))
                        .map(|b| panel.body_quantities.get(b).copied().unwrap_or(1).saturating_mul(panel.set_multiplier.max(1)))
                        .sum();

                    card_frame().show(left, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new("SHEET METAL BODIES").size(12.0).strong().color(t.text));
                            ui.label(
                                egui::RichText::new(format!(
                                    "· {active_body_count} active ({total_body_pcs} pcs)"
                                ))
                                .size(11.0)
                                .strong()
                                .color(t.accent),
                            );
                            if disabled_body_count > 0 {
                                ui.label(egui::RichText::new(format!("· {disabled_body_count} off")).size(11.0).color(t.text_dim));
                            }
                            if removed_body_count > 0 {
                                ui.label(egui::RichText::new(format!("· {removed_body_count} removed")).size(11.0).color(t.error));
                            }
                            if ui
                                .add_enabled_ui(!is_running, |ui| ui.small_button("Recognize Sheet Metal (STEP)"))
                                .inner
                                .on_hover_text("Scan imported STEP solids, skip standard profiles, and convert sheet-metal parts for 2D nesting")
                                .clicked()
                            {
                                recognize_sheet_now = true;
                            }
                            if !sheet_bodies.is_empty()
                                && ui
                                    .small_button("Sync Qty")
                                    .on_hover_text("Update part quantities from assembly occurrence counts")
                                    .clicked()
                            {
                                sync_qty_now = true;
                            }
                            if !sheet_bodies.is_empty() {
                                if disabled_body_count > 0 && ui.small_button("Enable all").clicked() {
                                    panel.disabled_bodies.clear();
                                } else if disabled_body_count == 0
                                    && ui.small_button("Disable all").on_hover_text("Deactivate all sheet bodies without removing them").clicked()
                                {
                                    for b in &sheet_bodies {
                                        panel.disabled_bodies.insert(b.clone());
                                    }
                                }
                            }
                            if removed_body_count > 0 && ui.small_button(format!("Restore {removed_body_count}")).clicked() {
                                panel.removed_bodies.clear();
                            }
                        });

                        if sheet_bodies.is_empty() {
                            ui.weak("No sheet-metal bodies in this design (click Recognize Sheet Metal (STEP) or add DXF files below).");
                        } else {
                            let w_use = 28.0_f32;
                            let w_idx = 28.0_f32;
                            let w_name = panel.body_col_widths[0].clamp(80.0, 520.0);
                            let w_mat = panel.body_col_widths[1].clamp(64.0, 180.0);
                            let w_t = panel.body_col_widths[2].clamp(54.0, 140.0);
                            let w_qty = panel.body_col_widths[3].clamp(46.0, 120.0);
                            let w_act = panel.body_col_widths[4].clamp(52.0, 110.0);

                            let col_divider = |ui: &mut egui::Ui, width: &mut f32, id_salt: usize| {
                                let (rect, resp) = ui.allocate_exact_size(vec2(6.0, 18.0), egui::Sense::drag());
                                if resp.hovered() || resp.dragged() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                    ui.painter().vline(rect.center().x, rect.y_range(), Stroke::new(1.5, t.accent));
                                } else {
                                    ui.painter().vline(rect.center().x, rect.y_range().shrink(2.0), Stroke::new(1.0, t.border));
                                }
                                if resp.dragged() {
                                    *width = (*width + resp.drag_delta().x).clamp(46.0, 520.0);
                                }
                                let _ = id_salt;
                            };

                            // Pinned resizable column header row
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                ui.add_sized([w_use, 18.0], egui::Label::new(egui::RichText::new("On").size(11.0).strong().color(t.text_dim)));
                                ui.add_sized([w_idx, 18.0], egui::Label::new(egui::RichText::new("#").size(11.0).strong().color(t.text_dim)));
                                ui.add_sized([w_name, 18.0], egui::Label::new(egui::RichText::new("Part Name").size(11.0).strong().color(t.text)));
                                col_divider(ui, &mut panel.body_col_widths[0], 0);
                                ui.add_sized([w_mat, 18.0], egui::Label::new(egui::RichText::new("Material").size(11.0).strong().color(t.text)));
                                col_divider(ui, &mut panel.body_col_widths[1], 1);
                                ui.add_sized([w_t, 18.0], egui::Label::new(egui::RichText::new("t (mm)").size(11.0).strong().color(t.text)));
                                col_divider(ui, &mut panel.body_col_widths[2], 2);
                                ui.add_sized([w_qty, 18.0], egui::Label::new(egui::RichText::new("Qty").size(11.0).strong().color(t.text)));
                                col_divider(ui, &mut panel.body_col_widths[3], 3);
                                ui.add_sized([w_act, 18.0], egui::Label::new(egui::RichText::new("Action").size(11.0).strong().color(t.text)));
                            });
                            ui.separator();

                            let mut remove_body: Option<String> = None;
                            egui::ScrollArea::vertical()
                                .id_salt("nesting_sheet_bodies_scroll")
                                .max_height(panel.body_table_h.clamp(90.0, 620.0))
                                .auto_shrink([false, false])
                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                .show(ui, |ui| {
                                    for (idx, body) in sheet_bodies.iter().enumerate() {
                                        let qty = panel.body_quantities.entry(body.clone()).or_insert(1);
                                        let body_t = panel.body_thicknesses.entry(body.clone()).or_insert(panel.thickness_mm);
                                        let body_mat = panel.body_materials.entry(body.clone()).or_insert_with(|| panel.material.clone());
                                        let key = format!("body:{body}");
                                        let is_sel = panel.selected_preview.as_deref() == Some(key.as_str());
                                        let mut is_enabled = !panel.disabled_bodies.contains(body);
                                        let is_profile = looks_like_profile_name(body);
                                        let text_color = if !is_enabled {
                                            t.text_dim
                                        } else if is_profile {
                                            Color32::from_rgb(245, 158, 11)
                                        } else {
                                            t.text
                                        };

                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 2.0;
                                            let cb = ui.add_sized([w_use, 19.0], egui::Checkbox::without_text(&mut is_enabled));
                                            if cb.changed() {
                                                if is_enabled {
                                                    panel.disabled_bodies.remove(body);
                                                } else {
                                                    panel.disabled_bodies.insert(body.clone());
                                                }
                                            }
                                            cb.on_hover_text(if is_enabled {
                                                "Included in nesting (uncheck to deactivate)"
                                            } else {
                                                "Deactivated — skipped during nesting"
                                            });
                                            ui.add_sized(
                                                [w_idx, 19.0],
                                                egui::Label::new(egui::RichText::new((idx + 1).to_string()).size(10.5).color(t.text_dim)),
                                            );
                                            let label_text = if is_profile { format!("! {body}") } else { body.clone() };
                                            let name_btn = egui::Button::new(egui::RichText::new(label_text).size(11.0).color(text_color))
                                                .selected(is_sel)
                                                .truncate()
                                                .frame(is_sel);
                                            let name_resp = ui.add_sized([w_name + 6.0, 19.0], name_btn).on_hover_text(if is_profile {
                                                "Looks like a structural profile — uncheck or Remove if it belongs in 1D Profile Nesting"
                                            } else {
                                                "Click to preview shape"
                                            });
                                            if name_resp.clicked() {
                                                panel.selected_preview = Some(key.clone());
                                                panel.show_part_preview = true;
                                            }
                                            ui.add_sized([w_mat + 6.0, 19.0], egui::TextEdit::singleline(body_mat))
                                                .on_hover_text("Material group (auto-detected from model or filename)");
                                            ui.add_sized(
                                                [w_t + 6.0, 19.0],
                                                egui::DragValue::new(body_t).range(0.1..=200.0).speed(0.1).fixed_decimals(1).suffix("mm"),
                                            )
                                            .on_hover_text("Thickness group (mm)");
                                            let qty_resp = ui.add_sized(
                                                [w_qty + 6.0, 19.0],
                                                egui::DragValue::new(qty).range(0..=10_000).prefix("×"),
                                            );
                                            if panel.set_multiplier > 1 {
                                                qty_resp.on_hover_text(format!("Effective qty: {}", qty.saturating_mul(panel.set_multiplier)));
                                            }
                                            if ui
                                                .add_sized(
                                                    [w_act, 19.0],
                                                    egui::Button::new(egui::RichText::new("Remove").size(10.5).color(t.error)),
                                                )
                                                .clicked()
                                            {
                                                remove_body = Some(body.clone());
                                            }
                                        });
                                    }
                                });
                            if let Some(body) = remove_body {
                                panel.removed_bodies.insert(body.clone());
                                panel.disabled_bodies.remove(&body);
                                let key = format!("body:{body}");
                                if panel.selected_preview.as_deref() == Some(key.as_str()) {
                                    panel.selected_preview = None;
                                }
                            }
                        }
                    });

                    // Draggable horizontal splitter to resize the Sheet Metal Bodies table height.
                    let (split_rect, split_resp) = left.allocate_exact_size(vec2(left.available_width(), 8.0), egui::Sense::drag());
                    let split_hovered = split_resp.hovered() || split_resp.dragged();
                    if split_hovered {
                        left.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    }
                    let line_color = if split_hovered { t.accent } else { t.border };
                    let cy = split_rect.center().y;
                    left.painter().hline(split_rect.x_range(), cy, Stroke::new(if split_hovered { 2.0 } else { 1.0 }, line_color));
                    let grip_w = 24.0;
                    let cx = split_rect.center().x;
                    left.painter().hline((cx - grip_w)..=(cx + grip_w), cy, Stroke::new(2.5, if split_hovered { t.accent } else { t.text_dim }));
                    if split_resp.dragged() {
                        panel.body_table_h = (panel.body_table_h + split_resp.drag_delta().y).clamp(90.0, 620.0);
                    }
                    left.label(egui::RichText::new("IMPORTED DXF PARTS").small().strong().color(t.text_dim));
                    left.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut panel.dxf_path_input).hint_text("DXF or folder path").desired_width(180.0));
                        if ui_kit::button(ui, "+ Add DXF…", Button::Normal).clicked() {
                            let trimmed = panel.dxf_path_input.trim().trim_matches('"').to_string();
                            if trimmed.is_empty() {
                                browse_dxf_now = true;
                            } else {
                                let added = add_dxf_path(&mut panel, &trimmed);
                                if added > 0 {
                                    panel.status = Some(format!("Added {added} DXF file(s)."));
                                    panel.dxf_path_input.clear();
                                }
                            }
                        }
                        if ui_kit::button(ui, "+ Folder…", Button::Normal).clicked() {
                            browse_folder_now = true;
                        }
                    });

                    // Independently scrolling side-by-side panels: Imported DXF Parts | Unplaced Parts
                    let list_h = (left.available_height() - 4.0).max(160.0);
                    let mut remove_idx = None;
                    let mut invalidate_preview_keys: Vec<String> = Vec::new();
                    left.columns(2, |sub| {
                        // Left sub-panel: Imported DXF Parts (own vertical scroll!)
                        egui::ScrollArea::vertical()
                            .id_salt("nesting_dxf_list_scroll")
                            .max_height(list_h)
                            .auto_shrink([false, true])
                            .show(&mut sub[0], |ui| {
                                for (idx, entry) in panel.dxf_files.iter_mut().enumerate() {
                                    let key = format!("dxf:{}", entry.path);
                                    let is_sel = panel.selected_preview.as_deref() == Some(key.as_str());
                                    ui.group(|ui| {
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add(egui::Button::new(egui::RichText::new(&entry.name).strong().size(11.5)).selected(is_sel).truncate())
                                                .on_hover_text("Click to preview shape")
                                                .clicked()
                                            {
                                                panel.selected_preview = Some(key.clone());
                                                panel.show_part_preview = true;
                                            }
                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                if ui
                                                    .add_sized([44.0, 18.0], egui::Button::new(egui::RichText::new("Remove").color(t.error).size(10.5)))
                                                    .clicked()
                                                {
                                                    remove_idx = Some(idx);
                                                }
                                                if panel.set_multiplier > 1 {
                                                    ui.weak(format!("={}", entry.quantity.saturating_mul(panel.set_multiplier)));
                                                }
                                                ui.add(egui::DragValue::new(&mut entry.quantity).range(0..=10_000).prefix("×"));
                                                if let Some(dt) = entry.detected_thickness_mm {
                                                    let mismatch = (dt - panel.thickness_mm).abs() > 0.05 && !panel.group_by_thickness;
                                                    let color = if mismatch { Color32::from_rgb(245, 158, 11) } else { t.text_dim };
                                                    let tip = if mismatch {
                                                        "Thickness differs from sheet thickness!"
                                                    } else {
                                                        "Detected thickness (from filename/folder)"
                                                    };
                                                    ui.label(egui::RichText::new(format!("{dt:.1}mm")).size(10.0).color(color)).on_hover_text(tip);
                                                }
                                            });
                                        });
                                        egui::Grid::new(("dxf_layers_grid", idx))
                                            .num_columns(4)
                                            .spacing([3.0, 2.0])
                                            .show(ui, |ui| {
                                                for (layer, role) in entry.layers.iter_mut() {
                                                    ui.add_sized([76.0, 17.0], egui::Label::new(egui::RichText::new(layer).size(10.5)).truncate());
                                                    for (option, w) in [("cut", 30.0), ("attach", 38.0), ("ignore", 38.0)] {
                                                        let selected = role == option;
                                                        let btn = egui::Button::new(egui::RichText::new(option).size(10.0))
                                                            .selected(selected)
                                                            .min_size(vec2(w, 17.0));
                                                        if ui.add_sized([w, 17.0], btn).clicked() {
                                                            *role = option.to_string();
                                                            invalidate_preview_keys.push(key.clone());
                                                            panel.selected_preview = Some(key.clone());
                                                            panel.show_part_preview = true;
                                                        }
                                                    }
                                                    ui.end_row();
                                                }
                                            });
                                    });
                                }
                            });

                        // Right sub-panel: Unplaced Parts (own vertical scroll!)
                        egui::ScrollArea::vertical()
                            .id_salt("nesting_unplaced_list_scroll")
                            .max_height(list_h)
                            .auto_shrink([false, true])
                            .show(&mut sub[1], |ui| {
                                ui.group(|ui| {
                                    ui.set_min_width(ui.available_width());
                                    let unplaced_len = panel.last_nest.as_ref().map_or(0, |n| n.unplaced_reasons.len());
                                    if unplaced_len > 0 {
                                        ui.colored_label(t.error, egui::RichText::new(format!("UNPLACED PARTS ({unplaced_len})")).strong());
                                    } else {
                                        ui_kit::section_heading(ui, "Unplaced Parts");
                                    }
                                    if let Some(nest) = &panel.last_nest {
                                        if nest.unplaced_reasons.is_empty() {
                                            ui.colored_label(t.form_success, "All parts placed.");
                                        } else {
                                            let mut grouped: BTreeMap<(&str, &str), usize> = BTreeMap::new();
                                            for u in &nest.unplaced_reasons {
                                                *grouped.entry((u.id.as_str(), u.reason.as_str())).or_insert(0) += 1;
                                            }
                                            for ((id, reason), count) in grouped {
                                                let preview_key = panel
                                                    .dxf_files
                                                    .iter()
                                                    .find(|e| e.name == id)
                                                    .map(|e| format!("dxf:{}", e.path))
                                                    .or_else(|| Some(format!("body:{id}")));
                                                let is_sel = preview_key.is_some() && panel.selected_preview == preview_key;
                                                ui.group(|ui| {
                                                    if ui
                                                        .selectable_label(is_sel, egui::RichText::new(format!("{id} (×{count})")).strong().color(t.error))
                                                        .on_hover_text("Click to preview shape")
                                                        .clicked()
                                                        && let Some(pk) = preview_key
                                                    {
                                                        panel.selected_preview = Some(pk);
                                                        panel.show_part_preview = true;
                                                    }
                                                    ui.label(egui::RichText::new(reason).size(11.0).color(t.text_dim));
                                                });
                                            }
                                        }
                                    } else {
                                        ui.weak("Run nesting to check for unplaced parts.");
                                    }
                                });
                            });
                    });
                    for key in invalidate_preview_keys {
                        panel.preview_cache.remove(&key);
                    }
                    if let Some(idx) = remove_idx {
                        let removed = panel.dxf_files.remove(idx);
                        let key = format!("dxf:{}", removed.path);
                        panel.preview_cache.remove(&key);
                        if panel.selected_preview.as_deref() == Some(key.as_str()) {
                            panel.selected_preview = None;
                        }
                    }

                // Right column: shared Part Preview box (top) + live 2D sheet layout preview (bottom).
                let right = &mut cols[1];
                let has_sheets = panel
                    .last_result
                    .as_ref()
                    .and_then(|r| r["sheets"].as_array())
                    .is_some_and(|s| !s.is_empty());

                // Auto-select the first available part if nothing is selected yet.
                if panel.selected_preview.is_none() {
                    if let Some(first_dxf) = panel.dxf_files.first() {
                        panel.selected_preview = Some(format!("dxf:{}", first_dxf.path));
                    } else if let Some(first_body) = sheet_bodies.first() {
                        panel.selected_preview = Some(format!("body:{first_body}"));
                    }
                }

                // Shared Part Preview card.
                if let Some(sel_key) = panel.selected_preview.clone() {
                    let preview_height = if has_sheets { 165.0 } else { 290.0 };
                    right.horizontal(|ui| {
                        let display_name = sel_key.strip_prefix("body:").or_else(|| sel_key.strip_prefix("dxf:").and_then(|p| std::path::Path::new(p).file_stem().and_then(|s| s.to_str()))).unwrap_or(&sel_key);
                        ui.strong(format!("Part Preview: {display_name}"));
                        if ui.small_button(if panel.show_part_preview { "Hide" } else { "Show" }).clicked() {
                            panel.show_part_preview = !panel.show_part_preview;
                        }
                    });
                    if panel.show_part_preview {
                        ensure_part_preview(app, &mut panel, &sel_key);
                        match panel.preview_cache.get(&sel_key) {
                            Some(Ok(part)) => {
                                paint_part_preview(right, part, preview_height);
                            }
                            Some(Err(err)) => {
                                right.colored_label(t.error, err);
                            }
                            None => {
                                right.weak("No preview available.");
                            }
                        }
                    }
                    right.separator();
                }

                if let Some(res) = &panel.last_result
                    && let Some(sheets) = res["sheets"].as_array()
                    && !sheets.is_empty()
                {
                    // Collect `(thickness, material)` groups in sorted order for clean top-level tabs.
                    let mut group_stats: BTreeMap<(i64, String), (f64, String, usize, f64, f64)> = BTreeMap::new();
                    let mut distinct_mats: BTreeSet<String> = BTreeSet::new();
                    for (idx, sr) in sheets.iter().enumerate() {
                        let t_mm = panel.last_sheet_thicknesses.get(idx).copied().unwrap_or(panel.thickness_mm);
                        let mat = panel.last_sheet_materials.get(idx).cloned().unwrap_or_else(|| panel.material.clone());
                        distinct_mats.insert(mat.clone());
                        let key = ((t_mm * 100.0).round() as i64, mat.clone());
                        let util = sr["utilization_pct"].as_f64().unwrap_or(0.0);
                        let cut_m = sr["cut_length_mm"].as_f64().unwrap_or(0.0) / 1000.0;
                        let entry = group_stats.entry(key).or_insert((t_mm, mat, 0, 0.0, 0.0));
                        entry.2 += 1;
                        entry.3 += util;
                        entry.4 += cut_m;
                    }
                    let show_mat_in_tab = distinct_mats.len() > 1;
                    // If only one group exists, keep filter cleared; if current filter vanished, reset.
                    if group_stats.len() <= 1 {
                        panel.active_group_filter = None;
                    } else if let Some(ref fk) = panel.active_group_filter
                        && !group_stats.contains_key(fk)
                    {
                        panel.active_group_filter = None;
                    }

                    // Top bar: Thickness / Material Group Matrix (one clean row per material, framed thickness pills).
                    if group_stats.len() > 1 {
                        // Organize `(t_key, mat)` entries by material name so each material gets its own clear row.
                        let mut by_material: BTreeMap<String, Vec<((i64, String), f64, usize, f64, f64)>> = BTreeMap::new();
                        for (key, &(t_mm, ref mat, count, util_sum, cut_m_sum)) in &group_stats {
                            by_material.entry(mat.clone()).or_default().push((key.clone(), t_mm, count, util_sum, cut_m_sum));
                        }
                        let row_palette = |mat: &str| -> Color32 {
                            let up = mat.to_ascii_uppercase();
                            if up.contains("316") || up.contains("304") || up.contains("STAINLESS") || up.contains("INOX") {
                                Color32::from_rgb(56, 189, 248) // cyan-blue for stainless
                            } else if up.contains("GALV") || up.contains("DX51") {
                                Color32::from_rgb(129, 140, 248) // indigo for galvanized
                            } else if up.contains("S235") || up.contains("S355") || up.contains("MILD") {
                                Color32::from_rgb(52, 211, 153) // emerald for carbon steel
                            } else if up.contains("AL ") || up.contains("ALUMIN") || up.contains("5052") || up.contains("6061") {
                                Color32::from_rgb(251, 191, 36) // amber for aluminium
                            } else if up.contains("RUBBER") || up.contains("GLASS") || up.contains("PLASTIC") {
                                Color32::from_rgb(248, 113, 113) // soft red warning for non-metal
                            } else {
                                t.text_dim
                            }
                        };

                        egui::Frame::NONE
                            .fill(t.panel)
                            .stroke(Stroke::new(1.0, t.border))
                            .corner_radius(6.0)
                            .inner_margin(egui::Margin::symmetric(8, 6))
                            .show(right, |ui| {
                                ui.horizontal(|ui| {
                                    let all_sel = panel.active_group_filter.is_none();
                                    let all_btn = egui::Button::new(
                                        egui::RichText::new(format!("All ({} sheets)", sheets.len())).strong().size(11.0).color(if all_sel {
                                            Color32::WHITE
                                        } else {
                                            t.text
                                        }),
                                    )
                                    .fill(if all_sel { t.accent } else { Color32::TRANSPARENT })
                                    .stroke(Stroke::new(1.0, if all_sel { t.accent } else { t.border }))
                                    .corner_radius(4.0);
                                    if ui.add(all_btn).clicked() {
                                        panel.active_group_filter = None;
                                    }
                                    ui.label(
                                        egui::RichText::new(format!("· {} material(s) · {} group(s)", by_material.len(), group_stats.len()))
                                            .size(11.0)
                                            .color(t.text_dim),
                                    );
                                });
                                ui.add_space(4.0);

                                let mat_label_w = if show_mat_in_tab { 155.0_f32 } else { 0.0_f32 };
                                egui::ScrollArea::vertical()
                                    .id_salt("nesting_group_matrix_scroll")
                                    .max_height(145.0)
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| {
                                        for (mat_name, items) in &by_material {
                                            let accent = row_palette(mat_name);
                                            let mat_total_sheets: usize = items.iter().map(|i| i.2).sum();
                                            ui.horizontal_top(|ui| {
                                                if show_mat_in_tab {
                                                    ui.add_sized(
                                                        [mat_label_w, 22.0],
                                                        egui::Label::new(
                                                            egui::RichText::new(format!("● {mat_name} ({mat_total_sheets})"))
                                                                .strong()
                                                                .size(11.0)
                                                                .color(accent),
                                                        )
                                                        .truncate(),
                                                    )
                                                    .on_hover_text(format!("{mat_name} — {mat_total_sheets} sheet(s) total"));
                                                }
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.spacing_mut().item_spacing = vec2(4.0, 3.0);
                                                    for (key, t_mm, count, util_sum, cut_m_sum) in items {
                                                        let is_sel = panel.active_group_filter.as_ref() == Some(key);
                                                        let avg_util = if *count > 0 { util_sum / *count as f64 } else { 0.0 };
                                                        let pill_label = format!("{t_mm:.1}mm ({count})");
                                                        let tip = format!(
                                                            "{mat_name} · {t_mm:.2} mm — {count} sheet(s) — avg {avg_util:.1}% util — {cut_m_sum:.1} m cut"
                                                        );
                                                        let btn = egui::Button::new(
                                                            egui::RichText::new(pill_label).size(11.0).strong().color(if is_sel {
                                                                Color32::WHITE
                                                            } else {
                                                                t.text
                                                            }),
                                                        )
                                                        .fill(if is_sel { accent } else { Color32::TRANSPARENT })
                                                        .stroke(Stroke::new(1.0, if is_sel { accent } else { t.border }))
                                                        .corner_radius(4.0);
                                                        if ui.add(btn).on_hover_text(tip).clicked() {
                                                            panel.active_group_filter = Some(key.clone());
                                                            if let Some(first_idx) = (0..sheets.len()).find(|&i| {
                                                                let st = panel.last_sheet_thicknesses.get(i).copied().unwrap_or(panel.thickness_mm);
                                                                let sm = panel
                                                                    .last_sheet_materials
                                                                    .get(i)
                                                                    .cloned()
                                                                    .unwrap_or_else(|| panel.material.clone());
                                                                ((st * 100.0).round() as i64, sm) == *key
                                                            }) {
                                                                panel.active_sheet = first_idx;
                                                            }
                                                        }
                                                    }
                                                });
                                            });
                                            ui.add_space(2.0);
                                        }
                                    });
                            });
                        right.add_space(3.0);
                    }

                    // Filter sheet chips to the active group tab and keep them in a compact scrollable band
                    // so 100+ sheet assemblies never crush the 2D layout preview canvas.
                    let visible_indices: Vec<usize> = (0..sheets.len())
                        .filter(|&idx| {
                            let Some(ref fk) = panel.active_group_filter else { return true };
                            let st = panel.last_sheet_thicknesses.get(idx).copied().unwrap_or(panel.thickness_mm);
                            let sm = panel.last_sheet_materials.get(idx).cloned().unwrap_or_else(|| panel.material.clone());
                            ((st * 100.0).round() as i64, sm) == *fk
                        })
                        .collect();

                    egui::ScrollArea::vertical()
                        .id_salt("nesting_sheet_tabs_scroll")
                        .max_height(88.0)
                        .auto_shrink([false, true])
                        .show(right, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(4.0, 2.0);
                                for (local_num, &idx) in visible_indices.iter().enumerate() {
                                    let sr = &sheets[idx];
                                    let util = sr["utilization_pct"].as_f64().unwrap_or(0.0);
                                    let cut_m = sr["cut_length_mm"].as_f64().unwrap_or(0.0) / 1000.0;
                                    let t_mm = panel.last_sheet_thicknesses.get(idx).copied().unwrap_or(panel.thickness_mm);
                                    let mat = panel.last_sheet_materials.get(idx).cloned().unwrap_or_else(|| panel.material.clone());
                                    let label = if panel.active_group_filter.is_some() {
                                        format!("S{} ({util:.0}%)", local_num + 1)
                                    } else if group_stats.len() > 1 {
                                        format!("S{}·{t_mm:.1} ({util:.0}%)", idx + 1)
                                    } else {
                                        format!("S{} ({util:.0}%)", idx + 1)
                                    };
                                    let tip = format!("Sheet {} — {mat} · t={t_mm:.2} mm — {:.1}% utilization — {:.2} m cut", idx + 1, util, cut_m);
                                    if ui.selectable_label(panel.active_sheet == idx, label).on_hover_text(tip).clicked() {
                                        panel.active_sheet = idx;
                                    }
                                }
                            });
                        });
                    right.add_space(2.0);
                    if panel.active_sheet >= sheets.len() {
                        panel.active_sheet = 0;
                    }
                    let active_dims = panel
                        .last_sheet_dims
                        .get(panel.active_sheet)
                        .copied()
                        .or_else(|| panel.last_sheet_spec.as_ref().map(|s| (s.width, s.height)))
                        .unwrap_or((panel.sheet_width, panel.sheet_height));
                    paint_sheet_preview(right, &panel, &sheets[panel.active_sheet], active_dims);
                } else {
                    right.centered_and_justified(|ui| {
                        ui.weak("Click \"Run Nesting\" to preview sheet layouts.");
                    });
                }
            });
        });

    panel.open = open;

    if cancel_now && let Some(job) = &panel.job {
        job.cancel.store(true, Ordering::Relaxed);
    }

    if sync_qty_now {
        let mut updated_pcs = 0usize;
        let mut changed = 0usize;
        for body in &sheet_bodies {
            let auto_qty = instance_counts.get(body).copied().unwrap_or(1).max(1);
            updated_pcs += auto_qty;
            if panel.body_quantities.get(body).copied() != Some(auto_qty) {
                panel.body_quantities.insert(body.clone(), auto_qty);
                changed += 1;
            }
        }
        panel.status = Some(format!(
            "Synced quantities from assembly: {updated_pcs} total pcs across {} part(s) ({changed} updated; {total_frames} body frame(s), {total_occurrences} occurrence(s)).",
            sheet_bodies.len()
        ));
    }

    if recognize_sheet_now && panel.job.is_none() {
        let already_sheet: BTreeSet<String> = app.session.model.state().surface_sheets.iter().map(|s| s.body.clone()).collect();
        let candidates: Vec<String> =
            app.session.model.state().bodies.iter().map(|b| b.name.clone()).filter(|name| !already_sheet.contains(name)).collect();
        let mut recognized = 0usize;
        let mut recognized_pcs = 0usize;
        let mut skipped_profiles = 0usize;
        let mut skipped = 0usize;
        let mut thickness_groups: BTreeSet<i64> = BTreeSet::new();
        let mut material_groups: BTreeSet<String> = BTreeSet::new();
        let mut last_t = panel.thickness_mm;

        for body_name in &candidates {
            if looks_like_profile_name(body_name) {
                skipped_profiles += 1;
                continue;
            }
            let Ok(measured) = app.session.execute("sheet.measure_body", &json!({ "body": body_name })) else {
                skipped += 1;
                continue;
            };
            let Some(raw_t) = measured.get("thickness_mm").and_then(Value::as_f64).filter(|t| t.is_finite() && (0.1..=200.0).contains(t)) else {
                skipped += 1;
                continue;
            };
            let rounded_t = (raw_t * 100.0).round() / 100.0;
            let rule_name = format!("Auto {rounded_t:.2}mm");
            let rule_exists = app.session.doc.sheet.rules.iter().any(|r| r.name == rule_name);
            let params =
                if rule_exists { json!({ "body": body_name, "rule": rule_name }) } else { json!({ "body": body_name, "new_rule": rule_name }) };
            if app.session.execute("sheet.recognize", &params).is_ok() {
                let auto_qty = instance_counts.get(body_name).copied().unwrap_or(1).max(1);
                let detected_mat = app
                    .session
                    .doc
                    .materials
                    .get(body_name)
                    .cloned()
                    .filter(|m| !m.trim().is_empty())
                    .or_else(|| parse_material_from_text(body_name))
                    .unwrap_or_else(|| panel.material.clone());
                recognized += 1;
                recognized_pcs += auto_qty;
                last_t = rounded_t;
                thickness_groups.insert((rounded_t * 100.0).round() as i64);
                material_groups.insert(detected_mat.clone());
                panel.body_thicknesses.insert(body_name.clone(), rounded_t);
                panel.body_materials.insert(body_name.clone(), detected_mat);
                panel.body_quantities.insert(body_name.clone(), auto_qty);
                panel.removed_bodies.remove(body_name);
                panel.preview_cache.remove(&format!("body:{body_name}"));
            } else {
                skipped += 1;
            }
        }

        if recognized > 0 {
            if thickness_groups.len() > 1 {
                panel.group_by_thickness = true;
            } else {
                panel.thickness_mm = last_t;
            }
            if material_groups.len() > 1 {
                panel.group_by_material = true;
            }
            panel.error = None;
            panel.status = Some(format!(
                "Recognized {recognized} sheet-metal body(s) ({recognized_pcs} total pcs) across {} thickness / {} material group(s) (skipped {skipped_profiles} profile(s), {skipped} other solid(s)).",
                thickness_groups.len(),
                material_groups.len()
            ));
        } else if candidates.is_empty() {
            panel.error = None;
            panel.status = Some("All solid bodies in this design are already recognized as sheet metal.".into());
        } else {
            panel.error = None;
            panel.status = Some(format!("No uniform-thickness sheet-metal solids found (checked {} body(s)).", candidates.len()));
        }
    }

    if run_now && panel.job.is_none() {
        let enabled_stock: Vec<SheetStockRow> = panel.stock_sheets.iter().filter(|r| r.enabled).cloned().collect();
        let primary = enabled_stock.first().map_or((panel.sheet_width, panel.sheet_height), |r| (r.width, r.height));
        let sheet = SheetSpec {
            width: primary.0,
            height: primary.1,
            margin_x: panel.margin_x,
            margin_y: panel.margin_y,
            spacing: panel.spacing,
            max_sheets: (panel.max_sheets > 0).then_some(panel.max_sheets),
        };
        let rotation_choice = preset_rotations(panel.rotation_preset);
        if enabled_stock.is_empty() {
            panel.error = Some("Check at least one sheet stock size before running nesting.".into());
            panel.status = None;
        } else {
            match collect_parts(app, &panel, rotation_choice) {
                Err(err) => {
                    panel.error = Some(err);
                    panel.status = None;
                }
                Ok(parts) if parts.is_empty() => {
                    panel.error = Some("No sheet-metal bodies or DXF parts to nest.".into());
                    panel.status = None;
                }
                Ok(parts) => {
                    let mut requested = BTreeMap::new();
                    for p in &parts {
                        *requested.entry(p.id.clone()).or_insert(0) += p.quantity;
                    }
                    panel.last_requested = requested;
                    panel.last_sheet_spec = Some(sheet.clone());
                    panel.last_sheet_dims.clear();
                    panel.last_nest = None;

                    let total: usize = parts.iter().map(|p| p.quantity).sum();
                    let progress = Arc::new(Mutex::new((0, total)));
                    let snapshot = Arc::new(Mutex::new(None));
                    let cancel = Arc::new(AtomicBool::new(false));
                    let (tx, rx) = std::sync::mpsc::channel();
                    let progress_bg = progress.clone();
                    let snapshot_bg = snapshot.clone();
                    let cancel_bg = cancel.clone();
                    let margin_x = panel.margin_x;
                    let margin_y = panel.margin_y;
                    let fallback_spacing = panel.spacing;
                    let gap_map = panel.gap_by_thickness.clone();
                    let global_max_sheets = (panel.max_sheets > 0).then_some(panel.max_sheets);
                    let group_by_t = panel.group_by_thickness;
                    let group_by_m = panel.group_by_material;
                    let default_t = panel.thickness_mm;
                    let default_mat = panel.material.clone();

                    // Map each part id -> (thickness mm, material).
                    let mut id_thickness: BTreeMap<String, f64> = BTreeMap::new();
                    let mut id_material: BTreeMap<String, String> = BTreeMap::new();
                    for b_name in &sheet_bodies {
                        let t_val = panel.body_thicknesses.get(b_name).copied().unwrap_or(default_t);
                        let m_val = panel.body_materials.get(b_name).cloned().unwrap_or_else(|| default_mat.clone());
                        id_thickness.insert(b_name.clone(), t_val);
                        id_material.insert(b_name.clone(), m_val);
                    }
                    for entry in &panel.dxf_files {
                        id_thickness.insert(entry.name.clone(), entry.detected_thickness_mm.unwrap_or(default_t));
                        id_material.insert(entry.name.clone(), entry.detected_material.clone().unwrap_or_else(|| default_mat.clone()));
                    }

                    // Partition parts by `(thickness, material)` when grouping is enabled.
                    let groups: Vec<(f64, String, Vec<NestPart>)> = if group_by_t || group_by_m {
                        let mut by_key: BTreeMap<(i64, String), (f64, String, Vec<NestPart>)> = BTreeMap::new();
                        for p in parts {
                            let t_val = if group_by_t { id_thickness.get(&p.id).copied().unwrap_or(default_t) } else { default_t };
                            let m_val =
                                if group_by_m { id_material.get(&p.id).cloned().unwrap_or_else(|| default_mat.clone()) } else { default_mat.clone() };
                            let key = (if group_by_t { (t_val * 100.0).round() as i64 } else { 0 }, m_val.clone());
                            let entry = by_key.entry(key).or_insert_with(|| (t_val, m_val, Vec::new()));
                            entry.2.push(p);
                        }
                        by_key.into_values().collect()
                    } else {
                        vec![(default_t, default_mat, parts)]
                    };

                    std::thread::spawn(move || {
                        let single_stock = enabled_stock.len() == 1;
                        let run_group =
                            |group_t: f64,
                             group_mat: String,
                             group_parts: Vec<NestPart>,
                             progress_done: &std::sync::atomic::AtomicUsize,
                             stream_preview: bool|
                             -> Result<(Vec<SheetResult>, Vec<(f64, f64)>, Vec<f64>, Vec<String>, Vec<String>, Vec<_>), String> {
                                let mut last_push = std::time::Instant::now() - std::time::Duration::from_secs(1);
                                let mut g_sheets: Vec<SheetResult> = Vec::new();
                                let mut g_dims: Vec<(f64, f64)> = Vec::new();
                                let mut g_thicknesses: Vec<f64> = Vec::new();
                                let mut g_materials: Vec<String> = Vec::new();
                                let mut g_area = 0.0_f64;
                                let mut remaining_parts = group_parts;
                                let mut last_unplaced: Vec<String> = Vec::new();
                                let mut last_unplaced_reasons = Vec::new();
                                let mut prev_done = 0usize;

                                for row in &enabled_stock {
                                    if remaining_parts.is_empty() || cancel_bg.load(Ordering::Relaxed) {
                                        break;
                                    }
                                    let cap = if row.quantity > 0 {
                                        Some(row.quantity)
                                    } else if single_stock {
                                        global_max_sheets
                                    } else {
                                        None
                                    };
                                    let t_key = (group_t * 100.0).round() as i64;
                                    let spacing = if group_by_t {
                                        gap_map.get(&t_key).copied().unwrap_or_else(|| default_gap_for_thickness_mm(group_t))
                                    } else {
                                        fallback_spacing
                                    };
                                    let spec = SheetSpec { width: row.width, height: row.height, margin_x, margin_y, spacing, max_sheets: cap };
                                    let step_res = nest_parts_live(&spec, &remaining_parts, |done, _tot, sheets| {
                                        let delta = done.saturating_sub(prev_done);
                                        prev_done = done;
                                        let global_done = progress_done.fetch_add(delta, Ordering::Relaxed) + delta;
                                        if let Ok(mut g) = progress_bg.lock() {
                                            *g = (global_done.min(total), total);
                                        }
                                        // Adaptive preview throttling: keep small jobs snappy while avoiding
                                        // costly full-sheet JSON clones every 60ms on 40–100+ sheet runs.
                                        let total_sheets_now = g_sheets.len() + sheets.len();
                                        let interval_ms = if total_sheets_now >= 40 {
                                            450
                                        } else if total_sheets_now >= 10 {
                                            200
                                        } else {
                                            60
                                        };
                                        if stream_preview
                                            && (last_push.elapsed() >= std::time::Duration::from_millis(interval_ms) || global_done >= total)
                                        {
                                            last_push = std::time::Instant::now();
                                            let mut preview_sheets = g_sheets.clone();
                                            let base_idx = preview_sheets.len();
                                            let mut denom = g_area;
                                            for s in sheets {
                                                let mut sc = s.clone();
                                                sc.index = base_idx + sc.index;
                                                denom += spec.width * spec.height;
                                                preview_sheets.push(sc);
                                            }
                                            let used: f64 = preview_sheets.iter().map(|s| s.used_area).sum();
                                            let util = if denom > 0.0 { (used / denom) * 100.0 } else { 0.0 };
                                            let partial = sheets_to_json(&preview_sheets, util, &[]);
                                            if let Ok(mut s) = snapshot_bg.try_lock() {
                                                *s = Some(partial);
                                            }
                                        }
                                        !cancel_bg.load(Ordering::Relaxed)
                                    });
                                    match step_res {
                                        Err(e) => return Err(e.to_string()),
                                        Ok(res) => {
                                            prev_done = 0;
                                            let base_idx = g_sheets.len();
                                            for mut s in res.sheets {
                                                s.index = base_idx + s.index;
                                                g_dims.push((spec.width, spec.height));
                                                g_thicknesses.push(group_t);
                                                g_materials.push(group_mat.clone());
                                                g_area += spec.width * spec.height;
                                                g_sheets.push(s);
                                            }
                                            let mut unplaced_counts: BTreeMap<String, usize> = BTreeMap::new();
                                            for id in &res.unplaced {
                                                *unplaced_counts.entry(id.clone()).or_insert(0) += 1;
                                            }
                                            last_unplaced = res.unplaced;
                                            last_unplaced_reasons = res.unplaced_reasons;
                                            remaining_parts = remaining_parts
                                                .into_iter()
                                                .filter_map(|mut p| {
                                                    let rem = unplaced_counts.get(&p.id).copied().unwrap_or(0);
                                                    if rem > 0 {
                                                        p.quantity = rem;
                                                        Some(p)
                                                    } else {
                                                        None
                                                    }
                                                })
                                                .collect();
                                        }
                                    }
                                }
                                Ok((g_sheets, g_dims, g_thicknesses, g_materials, last_unplaced, last_unplaced_reasons))
                            };

                        let progress_done = std::sync::atomic::AtomicUsize::new(0);
                        let group_outcomes: Vec<Result<_, String>> = if groups.len() > 1 {
                            // Run thickness/material groups in parallel across CPU cores!
                            std::thread::scope(|scope| {
                                let handles: Vec<_> = groups
                                    .into_iter()
                                    .enumerate()
                                    .map(|(gi, (gt, gm, gp))| {
                                        let pd = &progress_done;
                                        let stream = gi == 0;
                                        scope.spawn(move || run_group(gt, gm, gp, pd, stream))
                                    })
                                    .collect();
                                handles.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("Nesting worker thread panicked.".into()))).collect()
                            })
                        } else {
                            groups.into_iter().map(|(gt, gm, gp)| run_group(gt, gm, gp, &progress_done, true)).collect()
                        };

                        let mut all_sheets: Vec<SheetResult> = Vec::new();
                        let mut all_dims: Vec<(f64, f64)> = Vec::new();
                        let mut all_thicknesses: Vec<f64> = Vec::new();
                        let mut all_materials: Vec<String> = Vec::new();
                        let mut total_sheet_area = 0.0_f64;
                        let mut all_unplaced: Vec<String> = Vec::new();
                        let mut all_unplaced_reasons = Vec::new();

                        for outcome in group_outcomes {
                            match outcome {
                                Err(e) => {
                                    let _ = tx.send(Err(e));
                                    return;
                                }
                                Ok((g_sheets, g_dims, g_t, g_m, g_unplaced, g_reasons)) => {
                                    let base_idx = all_sheets.len();
                                    for (mut s, d) in g_sheets.into_iter().zip(g_dims.into_iter()) {
                                        s.index = base_idx + s.index;
                                        total_sheet_area += d.0 * d.1;
                                        all_dims.push(d);
                                        all_sheets.push(s);
                                    }
                                    all_thicknesses.extend(g_t);
                                    all_materials.extend(g_m);
                                    all_unplaced.extend(g_unplaced);
                                    all_unplaced_reasons.extend(g_reasons);
                                }
                            }
                        }

                        let total_used: f64 = all_sheets.iter().map(|s| s.used_area).sum();
                        let total_utilization_pct = if total_sheet_area > 0.0 { (total_used / total_sheet_area) * 100.0 } else { 0.0 };
                        let final_res =
                            NestResult { sheets: all_sheets, unplaced: all_unplaced, unplaced_reasons: all_unplaced_reasons, total_utilization_pct };
                        let _ = tx.send(Ok((final_res, all_dims, all_thicknesses, all_materials)));
                    });
                    panel.error = None;
                    panel.status = None;
                    panel.active_sheet = 0;
                    panel.job = Some(RunningJob { progress, snapshot, cancel, rx, started: std::time::Instant::now() });
                }
            }
        }
    }

    if panel.open {
        app.nesting_panel = Some(panel);
    }

    if browse_dxf_now {
        app.pick_open_many_for(&["dxf"], move |app, paths| {
            if paths.is_empty() {
                return;
            }
            if let Some(p) = app.nesting_panel.as_mut() {
                let mut added = 0usize;
                for path in &paths {
                    added += add_dxf_path(p, path);
                }
                if added > 0 {
                    p.status = Some(format!("Added {added} DXF file(s)."));
                }
            }
        });
    }

    if browse_folder_now {
        app.pick_folder("", move |app, dir| {
            let Some(dir) = dir else { return };
            if let Some(p) = app.nesting_panel.as_mut() {
                let added = add_dxf_path(p, &dir);
                if added > 0 {
                    p.status = Some(format!("Added {added} DXF file(s) from {dir}."));
                }
            }
        });
    }

    if export_dxf_now {
        app.pick_folder("", move |app, dir| {
            let Some(dir) = dir else { return };
            let Some(p) = app.nesting_panel.as_ref() else { return };
            let params = build_params(p, Some(&dir));
            let outcome = app.session.execute("sheet.nest", &params);
            if let Some(p) = app.nesting_panel.as_mut() {
                match outcome {
                    Ok(res) => {
                        let count = res["exported_files"].as_array().map_or(0, Vec::len);
                        p.error = None;
                        p.status = Some(format!("Exported {count} DXF file(s) to {dir}"));
                        p.last_result = Some(res);
                    }
                    Err(err) => {
                        p.error = Some(err.to_string());
                        p.status = None;
                    }
                }
            }
        });
    }

    if export_pdf_now {
        app.pick_save("nesting-report.pdf", &["pdf"], move |app, path| {
            let Some(path) = path else { return };
            let Some(p) = app.nesting_panel.as_ref() else { return };
            let Some(res) = p.last_nest.as_ref() else { return };
            let sheet = p.last_sheet_spec.clone().unwrap_or(SheetSpec {
                width: p.sheet_width,
                height: p.sheet_height,
                margin_x: p.margin_x,
                margin_y: p.margin_y,
                spacing: p.spacing,
                max_sheets: (p.max_sheets > 0).then_some(p.max_sheets),
            });
            let rot_label = ROTATION_LABELS.get(p.rotation_preset).copied().unwrap_or("Auto (optimize)");
            let cur = CURRENCIES.get(p.currency_idx).copied().unwrap_or("€");
            let pdf_bytes = generate_pdf_report(
                &sheet,
                p.thickness_mm,
                &p.material,
                rot_label,
                p.feed_rate_m_per_min,
                p.pierce_time_sec,
                p.machine_rate_per_hour,
                p.gas_cost_per_hour,
                p.load_cost_per_sheet,
                p.use_sheet_price,
                p.sheet_price,
                p.material_price_per_kg,
                cur,
                &p.last_requested,
                res,
            );
            let write_res = std::fs::write(&path, pdf_bytes).map_err(|e| format!("Could not write PDF `{path}`: {e}"));
            if let Some(p) = app.nesting_panel.as_mut() {
                match write_res {
                    Ok(()) => {
                        p.error = None;
                        p.status = Some(format!("Exported PDF report to {path}"));
                    }
                    Err(err) => {
                        p.error = Some(err);
                        p.status = None;
                    }
                }
            }
        });
    }
}

fn collect_parts(app: &SolveApp, panel: &NestingPanel, rotations: Option<&[f64]>) -> Result<Vec<NestPart>, String> {
    use solidcraft_engine::geom::prelude::*;
    let mult = panel.set_multiplier.max(1);
    let mut parts = Vec::new();
    let state = app.session.model.state();
    for sk in &state.surface_sheets {
        if panel.removed_bodies.contains(&sk.body) || panel.disabled_bodies.contains(&sk.body) {
            continue;
        }
        let qty = panel.body_quantities.get(&sk.body).copied().unwrap_or(1).saturating_mul(mult);
        if qty == 0 {
            continue;
        }
        let shown = sk.shown();
        let bends = shown.bend_infos();
        for (region_idx, region) in shown.regions.iter().enumerate() {
            let mut contour: Vec<[f64; 2]> = region.outer.polyline(0.25).iter().map(|pt| [pt.x, pt.y]).collect();
            if contour.len() >= 2 && contour.first() == contour.last() {
                contour.pop();
            }
            if contour.len() < 3 {
                continue;
            }
            let mut attached = Vec::new();
            for hole in &region.holes {
                let mut pts: Vec<[f64; 2]> = hole.polyline(0.25).iter().map(|pt| [pt.x, pt.y]).collect();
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
            let rots = rotations.map_or_else(|| auto_rotations_for(&contour), |r| r.to_vec());
            parts.push(NestPart { id, contour, outer_is_envelope: false, quantity: qty, rotations_deg: rots, attached });
        }
    }

    for entry in &panel.dxf_files {
        let qty = entry.quantity.saturating_mul(mult);
        if qty == 0 {
            continue;
        }
        let mut overrides = BTreeMap::new();
        for (layer, role_name) in &entry.layers {
            if let Some(role) = LayerRole::parse(role_name) {
                overrides.insert(layer.to_ascii_uppercase(), role);
            }
        }
        let mut part = load_dxf_part(&entry.path, entry.name.clone(), qty, rotations.unwrap_or(&[]), &overrides).map_err(|e| e.to_string())?;
        if rotations.is_none() {
            part.rotations_deg = auto_rotations_for(&part.contour);
        }
        parts.push(part);
    }

    Ok(parts)
}

fn result_to_json(result: &NestResult) -> Value {
    sheets_to_json(&result.sheets, result.total_utilization_pct, &result.unplaced)
}

fn sheets_to_json(sheets_slice: &[SheetResult], total_utilization_pct: f64, unplaced: &[String]) -> Value {
    let total_cut_length_mm: f64 = sheets_slice.iter().map(SheetResult::cut_length_mm).sum();
    let sheets: Vec<Value> = sheets_slice
        .iter()
        .map(|sr| {
            let placements: Vec<Value> = sr
                .placements
                .iter()
                .map(|pl| {
                    let attached: Vec<Value> = pl
                        .attached
                        .iter()
                        .map(|a| json!({"layer": a.layer, "role": a.role.name(), "closed": a.closed, "points": a.points}))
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
    json!({
        "sheet_count": sheets_slice.len(),
        "total_utilization_pct": total_utilization_pct,
        "total_cut_length_mm": total_cut_length_mm,
        "sheets": sheets,
        "unplaced": unplaced,
    })
}

fn ensure_part_preview(app: &SolveApp, panel: &mut NestingPanel, key: &str) {
    if panel.preview_cache.contains_key(key) {
        return;
    }
    if let Some(body_name) = key.strip_prefix("body:") {
        use solidcraft_engine::geom::prelude::*;
        let state = app.session.model.state();
        if let Some(sk) = state.surface_sheets.iter().find(|s| s.body == body_name) {
            let shown = sk.shown();
            let bends = shown.bend_infos();
            if let Some(region) = shown.regions.first() {
                let mut contour: Vec<[f64; 2]> = region.outer.polyline(0.25).iter().map(|pt| [pt.x, pt.y]).collect();
                if contour.len() >= 2 && contour.first() == contour.last() {
                    contour.pop();
                }
                let mut attached = Vec::new();
                for hole in &region.holes {
                    let mut pts: Vec<[f64; 2]> = hole.polyline(0.25).iter().map(|pt| [pt.x, pt.y]).collect();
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
                panel.preview_cache.insert(
                    key.to_string(),
                    Ok(NestPart { id: body_name.to_string(), contour, outer_is_envelope: false, quantity: 1, rotations_deg: vec![0.0], attached }),
                );
                return;
            }
        }
        panel.preview_cache.insert(key.to_string(), Err(format!("No flat pattern geometry for `{body_name}`.")));
    } else if let Some(path) = key.strip_prefix("dxf:") {
        if let Some(entry) = panel.dxf_files.iter().find(|e| e.path == path) {
            let mut overrides = BTreeMap::new();
            for (layer, role_name) in &entry.layers {
                if let Some(role) = LayerRole::parse(role_name) {
                    overrides.insert(layer.to_ascii_uppercase(), role);
                }
            }
            let res = load_dxf_part(&entry.path, entry.name.clone(), 1, &[0.0], &overrides);
            panel.preview_cache.insert(key.to_string(), res);
        }
    }
}

fn paint_part_preview(ui: &mut egui::Ui, part: &NestPart, height: f32) {
    let width = ui.available_width().max(220.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let t = Tokens::get();
    painter.rect_filled(rect, 4.0, t.viewport_middle.unwrap_or(t.panel));
    painter.rect_stroke(rect, 4.0, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in part.contour.iter().chain(part.attached.iter().flat_map(|a| a.points.iter())) {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    if !min_x.is_finite() || max_x <= min_x || max_y <= min_y {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, "No geometry", egui::FontId::proportional(11.0), t.text_dim);
        return;
    }

    let pw = (max_x - min_x).max(1e-3);
    let ph = (max_y - min_y).max(1e-3);
    let pad = 20.0;
    let scale = (((rect.width() - 2.0 * pad) as f64) / pw).min(((rect.height() - 2.0 * pad - 14.0) as f64) / ph).max(1e-6);
    let cx = rect.center().x;
    let cy = rect.center().y - 6.0;
    let mid_x = (min_x + max_x) * 0.5;
    let mid_y = (min_y + max_y) * 0.5;
    let to_screen = |x: f64, y: f64| -> Pos2 { pos2(cx + ((x - mid_x) * scale) as f32, cy - ((y - mid_y) * scale) as f32) };

    // Outer contour (blue).
    if part.contour.len() >= 3 {
        let mut pts: Vec<Pos2> = part.contour.iter().map(|p| to_screen(p[0], p[1])).collect();
        pts.push(pts[0]);
        painter.add(egui::Shape::line(pts, Stroke::new(1.8, Color32::from_rgb(56, 132, 244))));
    }

    // Attached geometry: CUT holes/lines (teal), BEND/ETCH/MARK lines (red).
    for a in &part.attached {
        if a.points.len() < 2 {
            continue;
        }
        let mut pts: Vec<Pos2> = a.points.iter().map(|p| to_screen(p[0], p[1])).collect();
        if a.closed {
            pts.push(pts[0]);
        }
        let stroke = if a.role == LayerRole::Attach {
            Stroke::new(1.2, Color32::from_rgb(239, 68, 68))
        } else {
            Stroke::new(1.2, Color32::from_rgb(20, 184, 166))
        };
        painter.add(egui::Shape::line(pts, stroke));
    }

    // Compute unit cut length (outer + inner CUT paths).
    let cut_mm: f64 = solidcraft_feature_fabrication::nest::polyline_length_mm(&part.contour, true)
        + part
            .attached
            .iter()
            .filter(|a| a.role == LayerRole::Cut)
            .map(|a| solidcraft_feature_fabrication::nest::polyline_length_mm(&a.points, a.closed))
            .sum::<f64>();
    let info = format!("{pw:.1} × {ph:.1} mm  |  Cut: {:.2} m  |  Holes/Lines: {}", cut_mm / 1000.0, part.attached.len());
    painter.text(pos2(rect.center().x, rect.bottom() - 10.0), egui::Align2::CENTER_CENTER, info, egui::FontId::proportional(10.0), t.text_dim);
}

fn paint_sheet_preview(ui: &mut egui::Ui, panel: &NestingPanel, sheet_json: &Value, dims: (f64, f64)) {
    let available = ui.available_size().max(vec2(260.0, 260.0));
    let (rect, _) = ui.allocate_exact_size(available, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let t = Tokens::get();
    painter.rect_filled(rect, 4.0, t.viewport_middle.unwrap_or(t.panel));

    let pad = 20.0;
    let (sheet_w, sheet_h) = (dims.0.max(1.0), dims.1.max(1.0));
    let sw = sheet_w as f32;
    let sh = sheet_h as f32;
    let scale = ((rect.width() - 2.0 * pad) / sw).min((rect.height() - 2.0 * pad) / sh).max(1e-4);
    let origin = pos2(rect.center().x - (sw * scale) * 0.5, rect.center().y + (sh * scale) * 0.5);
    let to_screen = |x: f64, y: f64| -> Pos2 { pos2(origin.x + (x as f32) * scale, origin.y - (y as f32) * scale) };

    // Raw sheet border and usable margin border.
    let sheet_rect = Rect::from_two_pos(to_screen(0.0, 0.0), to_screen(sheet_w, sheet_h));
    painter.rect_filled(sheet_rect, 0.0, Color32::from_gray(245));
    painter.rect_stroke(sheet_rect, 0.0, Stroke::new(1.5, Color32::from_gray(90)), egui::StrokeKind::Outside);
    if panel.margin_x > 0.0 || panel.margin_y > 0.0 {
        let mx = panel.margin_x;
        let my = panel.margin_y;
        let inner = Rect::from_two_pos(to_screen(mx, my), to_screen(sheet_w - mx, sheet_h - my));
        painter.rect_stroke(inner, 0.0, Stroke::new(0.8, Color32::from_gray(180)), egui::StrokeKind::Inside);
    }

    let palette = [
        Color32::from_rgb(56, 132, 244),
        Color32::from_rgb(46, 160, 67),
        Color32::from_rgb(217, 119, 6),
        Color32::from_rgb(139, 92, 246),
        Color32::from_rgb(220, 68, 55),
        Color32::from_rgb(20, 184, 166),
    ];

    let Some(placements) = sheet_json["placements"].as_array() else { return };
    for (i, pl) in placements.iter().enumerate() {
        let color = palette[i % palette.len()];
        let pts: Vec<Pos2> = pl["contour"].as_array().into_iter().flatten().filter_map(|p| Some(to_screen(p[0].as_f64()?, p[1].as_f64()?))).collect();
        if pts.len() >= 3 {
            let mut closed = pts.clone();
            closed.push(pts[0]);
            painter.add(egui::Shape::line(closed, Stroke::new(1.5, color)));
        }

        // Attached inner holes (solid) and bend/mark lines (accented).
        for a in pl["attached"].as_array().into_iter().flatten() {
            let role = a["role"].as_str().unwrap_or("cut");
            let closed = a["closed"].as_bool().unwrap_or(false);
            let a_pts: Vec<Pos2> =
                a["points"].as_array().into_iter().flatten().filter_map(|p| Some(to_screen(p[0].as_f64()?, p[1].as_f64()?))).collect();
            if a_pts.len() >= 2 {
                let mut draw_pts = a_pts;
                if closed {
                    draw_pts.push(draw_pts[0]);
                }
                let stroke =
                    if role == "attach" { Stroke::new(1.0, Color32::from_rgb(220, 38, 38)) } else { Stroke::new(1.0, color.gamma_multiply(0.85)) };
                painter.add(egui::Shape::line(draw_pts, stroke));
            }
        }

        // Label at part centroid, clipped/shortened to fit inside the part's screen width.
        if !pts.is_empty() {
            let (mut min_x, mut min_y, mut max_x, mut max_y) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
            let mut sum = vec2(0.0, 0.0);
            for p in &pts {
                min_x = min_x.min(p.x);
                min_y = min_y.min(p.y);
                max_x = max_x.max(p.x);
                max_y = max_y.max(p.y);
                sum += p.to_vec2();
            }
            let part_w = max_x - min_x;
            let part_h = max_y - min_y;
            if part_w >= 26.0 && part_h >= 12.0 {
                let centre = (sum / pts.len() as f32).to_pos2();
                let id = pl["part_id"].as_str().unwrap_or("?");
                let max_chars = ((part_w / 5.8).floor() as usize).max(3);
                let label = if id.chars().count() > max_chars {
                    let mut short: String = id.chars().take(max_chars.saturating_sub(1)).collect();
                    short.push('…');
                    short
                } else {
                    id.to_string()
                };
                painter.text(centre, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(9.5), Color32::from_gray(25));
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Pure-Rust Vector PDF 1.4 Report Generator (zero extra dependencies, A4 Landscape 842 x 595 pt)
// ------------------------------------------------------------------------------------------------

fn pdf_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        let ascii = match ch {
            '(' => {
                out.push_str("\\(");
                continue;
            }
            ')' => {
                out.push_str("\\)");
                continue;
            }
            '\\' => {
                out.push_str("\\\\");
                continue;
            }
            '×' => 'x',
            '°' => ' ',
            '·' => '|',
            '—' | '–' => '-',
            '²' => '2',
            c if c.is_ascii() => c,
            _ => '?',
        };
        out.push(ascii);
    }
    out
}

fn pdf_text(buf: &mut String, font: &str, size: f64, x: f64, y: f64, r: f64, g: f64, b: f64, text: &str) {
    let _ = writeln!(buf, "BT /{font} {size:.1} Tf {r:.3} {g:.3} {b:.3} rg {x:.2} {y:.2} Td ({}) Tj ET", pdf_escape(text));
}

fn generate_pdf_report(
    sheet: &SheetSpec,
    thickness_mm: f64,
    material: &str,
    rotation_label: &str,
    feed_rate_m_per_min: f64,
    pierce_time_sec: f64,
    machine_rate_per_hour: f64,
    gas_cost_per_hour: f64,
    load_cost_per_sheet: f64,
    use_sheet_price: bool,
    sheet_price: f64,
    material_price_per_kg: f64,
    currency: &str,
    requested: &BTreeMap<String, usize>,
    result: &NestResult,
) -> Vec<u8> {
    const PAGE_W: f64 = 842.0;
    const PAGE_H: f64 = 595.0;
    let margin = 36.0;

    let mut page_streams: Vec<String> = Vec::new();

    // --- Page 1: Summary ---
    let mut s = String::new();
    pdf_text(&mut s, "F2", 18.0, margin, PAGE_H - 46.0, 0.10, 0.13, 0.20, "SolidCraft - 2D Nesting Report");
    let _ = writeln!(s, "0.22 0.52 0.96 rg {margin:.2} {:.2} {:.2} 2.0 re f", PAGE_H - 54.0, PAGE_W - 2.0 * margin);

    let total_cut_m = result.total_cut_length_mm() / 1000.0;
    let total_sheet_area_m2 = (sheet.area() * result.sheets.len() as f64) / 1_000_000.0;
    let total_placed: usize = result.sheets.iter().map(|sr| sr.placements.len()).sum();

    // KPI Cards
    let cards = [
        ("SHEETS NEEDED", format!("{}", result.sheets.len())),
        ("UTILIZATION", format!("{:.1}%", result.total_utilization_pct)),
        ("TOTAL CUT LENGTH", format!("{total_cut_m:.2} m")),
        ("THICKNESS", format!("{thickness_mm:.2} mm")),
    ];
    let card_gap = 12.0;
    let card_w = (PAGE_W - 2.0 * margin - card_gap * 3.0) / 4.0;
    let card_y = PAGE_H - 122.0;
    for (i, (label, val)) in cards.iter().enumerate() {
        let cx = margin + (i as f64) * (card_w + card_gap);
        let _ = writeln!(s, "0.95 0.96 0.98 rg {cx:.2} {card_y:.2} {card_w:.2} 54.0 re f");
        let _ = writeln!(s, "0.82 0.85 0.90 RG 0.7 w {cx:.2} {card_y:.2} {card_w:.2} 54.0 re S");
        pdf_text(&mut s, "F1", 8.0, cx + 10.0, card_y + 38.0, 0.40, 0.44, 0.52, label);
        pdf_text(&mut s, "F2", 16.0, cx + 10.0, card_y + 15.0, 0.08, 0.12, 0.20, val);
    }

    // Spec & Cost lines
    let mut y = card_y - 22.0;
    pdf_text(
        &mut s,
        "F1",
        9.0,
        margin,
        y,
        0.20,
        0.23,
        0.30,
        &format!(
            "Material: {material}   |   Sheet: {:.0} x {:.0} mm   |   Margin W/H: {:.1}/{:.1} mm   |   Kerf: {:.1} mm   |   Rotation: {rotation_label}   |   Area: {total_sheet_area_m2:.2} m2   |   Placed: {total_placed}   |   Unplaced: {}",
            sheet.width,
            sheet.height,
            sheet.margin_x,
            sheet.margin_y,
            sheet.spacing,
            result.unplaced.len()
        ),
    );
    let pierces = result.total_pierce_count();
    let sheet_count = result.sheets.len() as f64;
    let time_min = (total_cut_m / feed_rate_m_per_min.max(0.01)) + (pierces as f64 * pierce_time_sec / 60.0);
    let time_hr = time_min / 60.0;
    let density = material_density_kg_m3(material);
    let weight_kg = sheet_count * (sheet.width / 1000.0) * (sheet.height / 1000.0) * (thickness_mm / 1000.0) * density;
    let cut_cost = time_hr * machine_rate_per_hour;
    let gas_cost = time_hr * gas_cost_per_hour;
    let load_cost = sheet_count * load_cost_per_sheet;
    let mat_cost = if use_sheet_price { sheet_count * sheet_price } else { weight_kg * material_price_per_kg };
    let cur_ascii = match currency {
        "€" => "EUR",
        "$" => "USD",
        "₺" => "TRY",
        other => other,
    };
    y -= 14.0;
    pdf_text(
        &mut s,
        "F2",
        8.5,
        margin,
        y,
        0.10,
        0.16,
        0.28,
        &format!(
            "Time: {time_min:.1} min | Pierces: {pierces} | Weight: {weight_kg:.1} kg | Cut: {cut_cost:.2} | Gas: {gas_cost:.2} | Load: {load_cost:.2} | Mat: {mat_cost:.2} | TOTAL: {:.2} {cur_ascii}",
            cut_cost + gas_cost + load_cost + mat_cost
        ),
    );

    // Part summary table
    y -= 28.0;
    pdf_text(&mut s, "F2", 11.5, margin, y, 0.10, 0.13, 0.20, "Parts Summary");
    y -= 16.0;
    let _ = writeln!(s, "0.91 0.93 0.96 rg {margin:.2} {:.2} {:.2} 18.0 re f", y - 5.0, PAGE_W - 2.0 * margin);
    pdf_text(&mut s, "F2", 8.5, margin + 6.0, y, 0.15, 0.18, 0.25, "Part Name");
    pdf_text(&mut s, "F2", 8.5, margin + 290.0, y, 0.15, 0.18, 0.25, "Requested");
    pdf_text(&mut s, "F2", 8.5, margin + 370.0, y, 0.15, 0.18, 0.25, "Placed");
    pdf_text(&mut s, "F2", 8.5, margin + 450.0, y, 0.15, 0.18, 0.25, "Unit Cut (m)");
    pdf_text(&mut s, "F2", 8.5, margin + 560.0, y, 0.15, 0.18, 0.25, "Total Cut (m)");

    let mut placed_stats: BTreeMap<String, (usize, f64)> = BTreeMap::new();
    for sr in &result.sheets {
        for pl in &sr.placements {
            let entry = placed_stats.entry(pl.part_id.clone()).or_insert((0, 0.0));
            entry.0 += 1;
            entry.1 += pl.cut_length_mm();
        }
    }
    let mut part_names: Vec<String> = requested.keys().chain(placed_stats.keys()).cloned().collect();
    part_names.sort();
    part_names.dedup();
    for name in part_names.iter().take(12) {
        y -= 16.0;
        let req = requested.get(name).copied().unwrap_or(0);
        let (cnt, sum_mm) = placed_stats.get(name).copied().unwrap_or((0, 0.0));
        let unit_m = if cnt > 0 { (sum_mm / cnt as f64) / 1000.0 } else { 0.0 };
        let sum_m = sum_mm / 1000.0;
        pdf_text(&mut s, "F1", 8.5, margin + 6.0, y, 0.15, 0.18, 0.25, name);
        pdf_text(&mut s, "F1", 8.5, margin + 290.0, y, 0.15, 0.18, 0.25, &req.to_string());
        pdf_text(&mut s, "F1", 8.5, margin + 370.0, y, 0.15, 0.18, 0.25, &cnt.to_string());
        pdf_text(&mut s, "F1", 8.5, margin + 450.0, y, 0.15, 0.18, 0.25, &format!("{unit_m:.3}"));
        pdf_text(&mut s, "F1", 8.5, margin + 560.0, y, 0.15, 0.18, 0.25, &format!("{sum_m:.3}"));
    }

    // Sheet breakdown table
    y -= 28.0;
    pdf_text(&mut s, "F2", 11.5, margin, y, 0.10, 0.13, 0.20, "Sheet Breakdown");
    y -= 16.0;
    let _ = writeln!(s, "0.91 0.93 0.96 rg {margin:.2} {:.2} {:.2} 18.0 re f", y - 5.0, PAGE_W - 2.0 * margin);
    pdf_text(&mut s, "F2", 8.5, margin + 6.0, y, 0.15, 0.18, 0.25, "Sheet");
    pdf_text(&mut s, "F2", 8.5, margin + 120.0, y, 0.15, 0.18, 0.25, "Parts");
    pdf_text(&mut s, "F2", 8.5, margin + 220.0, y, 0.15, 0.18, 0.25, "Utilization");
    pdf_text(&mut s, "F2", 8.5, margin + 340.0, y, 0.15, 0.18, 0.25, "Used Area (m2)");
    pdf_text(&mut s, "F2", 8.5, margin + 480.0, y, 0.15, 0.18, 0.25, "Cut Length (m)");
    for sr in result.sheets.iter().take(12) {
        y -= 16.0;
        if y < 48.0 {
            break;
        }
        let used_m2 = sr.used_area / 1_000_000.0;
        let cut_m = sr.cut_length_mm() / 1000.0;
        pdf_text(&mut s, "F1", 8.5, margin + 6.0, y, 0.15, 0.18, 0.25, &format!("Sheet {}", sr.index + 1));
        pdf_text(&mut s, "F1", 8.5, margin + 120.0, y, 0.15, 0.18, 0.25, &sr.placements.len().to_string());
        pdf_text(&mut s, "F1", 8.5, margin + 220.0, y, 0.15, 0.18, 0.25, &format!("{:.1}%", sr.utilization_pct));
        pdf_text(&mut s, "F1", 8.5, margin + 340.0, y, 0.15, 0.18, 0.25, &format!("{used_m2:.3}"));
        pdf_text(&mut s, "F1", 8.5, margin + 480.0, y, 0.15, 0.18, 0.25, &format!("{cut_m:.2}"));
    }

    if !result.unplaced.is_empty() && y > 64.0 {
        y -= 24.0;
        pdf_text(&mut s, "F2", 9.5, margin, y, 0.80, 0.15, 0.15, &format!("Warning: {} part(s) could not be placed.", result.unplaced.len()));
    }
    page_streams.push(s);

    // --- Pages 2..N+1: One vector layout page per sheet ---
    let palette = [(0.22, 0.52, 0.96), (0.18, 0.63, 0.26), (0.85, 0.47, 0.02), (0.55, 0.36, 0.96), (0.86, 0.27, 0.22), (0.08, 0.72, 0.65)];
    for sr in &result.sheets {
        let mut p = String::new();
        let header = format!(
            "Sheet {} of {}   |   {:.0} x {:.0} mm   |   t = {thickness_mm:.2} mm   |   Util: {:.1}%   |   Cut: {:.2} m   |   Parts: {}",
            sr.index + 1,
            result.sheets.len(),
            sheet.width,
            sheet.height,
            sr.utilization_pct,
            sr.cut_length_mm() / 1000.0,
            sr.placements.len()
        );
        pdf_text(&mut p, "F2", 12.0, margin, PAGE_H - 36.0, 0.10, 0.13, 0.20, &header);

        let area_x = margin;
        let area_y = margin;
        let area_w = PAGE_W - 2.0 * margin;
        let area_h = PAGE_H - margin - 52.0;
        let scale = (area_w / sheet.width.max(1.0)).min(area_h / sheet.height.max(1.0));
        let draw_w = sheet.width * scale;
        let draw_h = sheet.height * scale;
        let ox = area_x + (area_w - draw_w) * 0.5;
        let oy = area_y + (area_h - draw_h) * 0.5;

        let _ = writeln!(p, "0.97 0.97 0.98 rg {ox:.2} {oy:.2} {draw_w:.2} {draw_h:.2} re f");
        let _ = writeln!(p, "0.25 0.28 0.33 RG 1.0 w {ox:.2} {oy:.2} {draw_w:.2} {draw_h:.2} re S");
        if sheet.margin_x > 0.0 || sheet.margin_y > 0.0 {
            let mx = sheet.margin_x * scale;
            let my = sheet.margin_y * scale;
            let _ = writeln!(
                p,
                "0.70 0.72 0.76 RG 0.5 w [3 3] 0 d {:.2} {:.2} {:.2} {:.2} re S [] 0 d",
                ox + mx,
                oy + my,
                draw_w - 2.0 * mx,
                draw_h - 2.0 * my
            );
        }

        for (i, pl) in sr.placements.iter().enumerate() {
            let (r, g, b) = palette[i % palette.len()];
            if let Some(first) = pl.contour.first() {
                let _ = write!(p, "{r:.3} {g:.3} {b:.3} RG 0.8 w {:.2} {:.2} m", ox + first[0] * scale, oy + first[1] * scale);
                for pt in pl.contour.iter().skip(1) {
                    let _ = write!(p, " {:.2} {:.2} l", ox + pt[0] * scale, oy + pt[1] * scale);
                }
                let _ = writeln!(p, " h S");
            }
            for a in &pl.attached {
                if let Some(first) = a.points.first() {
                    if a.role == LayerRole::Attach {
                        let _ = write!(p, "0.86 0.15 0.15 RG 0.5 w");
                    } else {
                        let _ = write!(p, "{r:.3} {g:.3} {b:.3} RG 0.5 w");
                    }
                    let _ = write!(p, " {:.2} {:.2} m", ox + first[0] * scale, oy + first[1] * scale);
                    for pt in a.points.iter().skip(1) {
                        let _ = write!(p, " {:.2} {:.2} l", ox + pt[0] * scale, oy + pt[1] * scale);
                    }
                    if a.closed {
                        let _ = writeln!(p, " h S");
                    } else {
                        let _ = writeln!(p, " S");
                    }
                }
            }
            if !pl.contour.is_empty() {
                let (mut sx, mut sy) = (0.0, 0.0);
                for pt in &pl.contour {
                    sx += pt[0];
                    sy += pt[1];
                }
                let cx = ox + (sx / pl.contour.len() as f64) * scale;
                let cy = oy + (sy / pl.contour.len() as f64) * scale;
                pdf_text(&mut p, "F1", 6.0, cx - 10.0, cy - 2.0, 0.12, 0.12, 0.15, &pl.part_id);
            }
        }
        page_streams.push(p);
    }

    // Assemble PDF 1.4 object table with accurate byte offsets.
    // Objects: 1=Catalog, 2=Pages, 3=Helvetica(F1), 4=Helvetica-Bold(F2), then per page: (page_obj, stream_obj).
    let mut pdf = Vec::<u8>::new();
    pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
    let mut offsets: Vec<usize> = vec![0];
    let push_obj = |buf: &mut Vec<u8>, offs: &mut Vec<usize>, id: usize, body: &[u8]| {
        offs.push(buf.len());
        let header = format!("{id} 0 obj\n");
        buf.extend_from_slice(header.as_bytes());
        buf.extend_from_slice(body);
        buf.extend_from_slice(b"\nendobj\n");
    };

    let page_count = page_streams.len();
    let kids: String = (0..page_count).map(|i| format!("{} 0 R", 5 + i * 2)).collect::<Vec<_>>().join(" ");
    push_obj(&mut pdf, &mut offsets, 1, b"<< /Type /Catalog /Pages 2 0 R >>");
    push_obj(&mut pdf, &mut offsets, 2, format!("<< /Type /Pages /Kids [{kids}] /Count {page_count} >>").as_bytes());
    push_obj(&mut pdf, &mut offsets, 3, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    push_obj(&mut pdf, &mut offsets, 4, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold >>");

    for (i, stream) in page_streams.iter().enumerate() {
        let page_id = 5 + i * 2;
        let content_id = page_id + 1;
        let page_dict = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W:.0} {PAGE_H:.0}] \
             /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content_id} 0 R >>"
        );
        push_obj(&mut pdf, &mut offsets, page_id, page_dict.as_bytes());
        let content_body = format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len());
        push_obj(&mut pdf, &mut offsets, content_id, content_body.as_bytes());
    }

    let xref_offset = pdf.len();
    let total_objs = offsets.len();
    let _ = writeln!(pdf_string_writer(&mut pdf), "xref\n0 {total_objs}\n0000000000 65535 f ");
    for off in offsets.iter().skip(1) {
        pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(format!("trailer\n<< /Size {total_objs} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes());
    pdf
}

struct PdfByteWriter<'a>(&'a mut Vec<u8>);

impl std::fmt::Write for PdfByteWriter<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.extend_from_slice(s.as_bytes());
        Ok(())
    }
}

fn pdf_string_writer(buf: &mut Vec<u8>) -> PdfByteWriter<'_> {
    PdfByteWriter(buf)
}

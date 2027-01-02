//! Inspect external DXF drawings and SolidCraft design/part files (`.sc`, `.scprt`, `.scasm`,
//! `.solidcraft`, `.json`) to extract selectable enclosed 2D section areas for Frame Member,
//! plus inspect the active design's own sketches in the same representation.

use std::path::Path;

use cad_values::{Region2, Seg2, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_doc::frame::{self, MemberProfile, ProfileSource};
use solidcraft_doc::{Document, FeatureKind, ModelState};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, Ring};
use solidcraft_sketch::{DrivingValues, Profile, Sketch};

use crate::params::bad;
use crate::{EngineError, Result, Session};

/// Maximum number of sketches returned from one external design/part file.
const MAX_FILE_SKETCHES: usize = 256;
/// Maximum number of enclosed profiles extracted from one sketch or DXF.
const MAX_SECTION_PROFILES: usize = 256;
/// Maximum total segments allowed across a custom profile's regions.
const MAX_CUSTOM_SEGMENTS: usize = 16_384;
/// Endpoint join tolerance when converting DXF entities into a sketch (mm).
const DXF_JOIN_TOLERANCE_MM: f64 = 1e-4;
/// Polyline sampling chord tolerance for bounds and nesting checks (mm).
const SAMPLE_TOL_MM: f64 = 0.05;

/// External file format for Frame Member custom sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileSectionFormat {
    Dxf,
    Solidcraft,
}

impl FileSectionFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dxf => "dxf",
            Self::Solidcraft => "solidcraft",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        if lower.ends_with(".dxf") || lower == "dxf" {
            Some(Self::Dxf)
        } else if lower.ends_with(".sc")
            || lower.ends_with(".scprt")
            || lower.ends_with(".scasm")
            || lower.ends_with(".solidcraft")
            || lower.ends_with(".json")
            || lower == "solidcraft"
        {
            Some(Self::Solidcraft)
        } else {
            None
        }
    }
}

/// Unit interpretation when reading a DXF file for a Frame Member section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DxfUnitMode {
    /// Use the DXF file's `$INSUNITS` header (defaults to mm when unset).
    #[default]
    File,
    Mm,
    In,
    Cm,
}

impl DxfUnitMode {
    pub const ALL: [Self; 4] = [Self::File, Self::Mm, Self::In, Self::Cm];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Mm => "mm",
            Self::In => "in",
            Self::Cm => "cm",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "file" | "" => Some(Self::File),
            "mm" | "millimetres" | "millimeters" => Some(Self::Mm),
            "in" | "inch" | "inches" => Some(Self::In),
            "cm" | "centimetres" | "centimeters" => Some(Self::Cm),
            _ => None,
        }
    }

    pub fn override_mm(self) -> Option<f64> {
        match self {
            Self::File => None,
            Self::Mm => Some(1.0),
            Self::In => Some(25.4),
            Self::Cm => Some(10.0),
        }
    }
}

/// One sketch (or DXF Model Space) with its detected enclosed areas.
#[derive(Clone, Debug)]
pub struct FileSectionSketch {
    /// Feature id in a SolidCraft document, or `0` for DXF Model Space.
    pub id: u64,
    pub name: String,
    pub component: String,
    pub profiles: Vec<Profile>,
    /// Nesting depth of each profile (`0`, `2`, ... = outer/material; `1`, `3`, ... = inner cavity).
    pub depths: Vec<usize>,
    /// True when this sketch cannot be picked (for example, the active path sketch or no closed areas).
    pub disabled_reason: Option<String>,
}

/// Full inspection result for a DXF drawing or SolidCraft design/part file.
#[derive(Clone, Debug)]
pub struct InspectedSectionFile {
    pub file_name: String,
    pub format: FileSectionFormat,
    /// Detected `$INSUNITS` scale in mm per DXF unit (`None` for SolidCraft files).
    pub detected_unit_mm: Option<f64>,
    /// Top-level DXF layer names with entity counts (empty for SolidCraft files).
    pub layers: Vec<(String, usize)>,
    pub sketches: Vec<FileSectionSketch>,
}

/// Compute the combined 2D bounding box of one or more regions, using sampled outer loops.
pub fn combined_bounds(regions: &[Region2]) -> Option<Aabb2> {
    let mut box_all = Aabb2::EMPTY;
    for r in regions {
        let bb = r.outer.polyline(SAMPLE_TOL_MM).bounds();
        if !bb.is_empty() {
            box_all = box_all.union(&bb);
        }
    }
    (!box_all.is_empty()).then_some(box_all)
}

/// Compute nesting depths of profiles: even depth = material/outer face, odd depth = inner cavity.
pub fn profile_depths(profiles: &[Profile]) -> Vec<usize> {
    let polys: Vec<Ring<Vec2>> = profiles.iter().map(|p| p.region.outer.polyline(SAMPLE_TOL_MM)).collect();
    let boxes: Vec<Aabb2> = polys.iter().map(Ring::bounds).collect();
    profiles
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let at = p.region.interior_point();
            polys.iter().zip(&boxes).enumerate().filter(|(j, (poly, bb))| *j != i && bb.contains(at) && poly.contains(at)).count()
        })
        .collect()
}

/// Inspect the current open design's sketches in the same representation used for external files.
pub fn inspect_session_sketches(doc: &Document, st: &ModelState, exclude_sketch: Option<u64>) -> Vec<FileSectionSketch> {
    let mut out = Vec::new();
    for f in &doc.features {
        if !matches!(f.kind, FeatureKind::Sketch { .. }) {
            continue;
        }
        let component = component_label(doc, f.component);
        let profiles = st.sketch(f.id).map(|ss| ss.profiles.clone()).unwrap_or_default();
        let depths = profile_depths(&profiles);
        let disabled_reason = if Some(f.id) == exclude_sketch {
            Some("path".to_string())
        } else if profiles.is_empty() {
            Some("empty".to_string())
        } else {
            None
        };
        out.push(FileSectionSketch { id: f.id, name: f.name.clone(), component, profiles, depths, disabled_reason });
    }
    out
}

/// Inspect raw bytes of an external DXF or SolidCraft design/part file.
pub fn inspect_bytes(
    bytes: &[u8],
    file_name: &str,
    format: Option<FileSectionFormat>,
    units: DxfUnitMode,
    layers: Option<&[String]>,
) -> Result<InspectedSectionFile> {
    if bytes.is_empty() {
        return Err(EngineError::Other(format!("{file_name}: the file is empty")));
    }
    let fmt = format
        .or_else(|| FileSectionFormat::from_name(file_name))
        .or_else(|| sniff_format(bytes))
        .ok_or_else(|| EngineError::Other(format!("{file_name}: unsupported file type (expected a DXF or SolidCraft design/part file)")))?;
    match fmt {
        FileSectionFormat::Dxf => inspect_dxf_bytes(bytes, file_name, units, layers),
        FileSectionFormat::Solidcraft => inspect_solidcraft_bytes(bytes, file_name),
    }
}

/// Inspect a DXF or SolidCraft file at `path` on disk (scoped and size-capped).
pub fn inspect_path(path: &str, format: Option<FileSectionFormat>, units: DxfUnitMode, layers: Option<&[String]>) -> Result<InspectedSectionFile> {
    let file_name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.to_string());
    let fmt = format.or_else(|| FileSectionFormat::from_name(path));
    let bytes = match fmt {
        Some(FileSectionFormat::Dxf) => solidcraft_io::limits::read_drawing(path).map_err(|e| EngineError::Other(format!("{path}: {e}")))?,
        _ => solidcraft_io::vfs::read(path, solidcraft_io::limits::max_design_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?,
    };
    inspect_bytes(&bytes, &file_name, fmt, units, layers)
}

fn sniff_format(bytes: &[u8]) -> Option<FileSectionFormat> {
    // ZIP container (.sc / .scprt / .scasm / .solidcraft)
    if bytes.starts_with(b"PK\x03\x04") {
        return Some(FileSectionFormat::Solidcraft);
    }
    // Binary DXF sentinel
    if bytes.starts_with(b"AutoCAD Binary DXF") {
        return Some(FileSectionFormat::Dxf);
    }
    let trimmed = bytes.iter().position(|b| !b.is_ascii_whitespace()).map(|i| &bytes[i..]).unwrap_or_default();
    if trimmed.starts_with(b"{") {
        return Some(FileSectionFormat::Solidcraft);
    }
    if std::str::from_utf8(trimmed).is_ok_and(|t| t.contains("ENTITIES")) {
        return Some(FileSectionFormat::Dxf);
    }
    None
}

fn inspect_dxf_bytes(bytes: &[u8], file_name: &str, units: DxfUnitMode, layers: Option<&[String]>) -> Result<InspectedSectionFile> {
    let text = solidcraft_io::dxf_text_from_bytes(bytes).map_err(|e| EngineError::Other(format!("{file_name}: {e}")))?;
    let (dxf_file, detected_unit_mm) =
        solidcraft_io::read_dxf_sketch_file(&text, units.override_mm()).map_err(|e| EngineError::Other(format!("{file_name}: {e}")))?;
    let layer_counts = dxf_file.source_layer_counts();
    let geom = dxf_file.sketch_geometry_for_layers(layers).map_err(|e| EngineError::Other(format!("{file_name}: {e}")))?;

    let mut sk = Sketch::new();
    if !geom.is_empty() {
        super::sketch_import::add_geometry(&mut sk, &geom, &|q| q, 1.0, DXF_JOIN_TOLERANCE_MM)?;
    }
    let mut profiles = solidcraft_sketch::find_profiles(&sk);
    if profiles.len() > MAX_SECTION_PROFILES {
        profiles.truncate(MAX_SECTION_PROFILES);
    }
    let depths = profile_depths(&profiles);
    let disabled_reason = profiles.is_empty().then(|| "empty".to_string());
    let sketch = FileSectionSketch { id: 0, name: "Model Space".to_string(), component: "DXF".to_string(), profiles, depths, disabled_reason };
    Ok(InspectedSectionFile {
        file_name: file_name.to_string(),
        format: FileSectionFormat::Dxf,
        detected_unit_mm: Some(detected_unit_mm),
        layers: layer_counts,
        sketches: vec![sketch],
    })
}

fn inspect_solidcraft_bytes(bytes: &[u8], file_name: &str) -> Result<InspectedSectionFile> {
    let doc = solidcraft_io::read_design(bytes).map_err(|e| EngineError::Other(format!("{file_name}: {e}")))?;
    inspect_document(&doc, file_name)
}

/// Extract all 2D sketches and their enclosed profiles from a loaded SolidCraft [`Document`].
pub fn inspect_document(doc: &Document, file_name: &str) -> Result<InspectedSectionFile> {
    let vals = doc.evaluation_values();
    let stored = DrivingValues::default();
    let mut sketches = Vec::new();
    for f in &doc.features {
        if sketches.len() >= MAX_FILE_SKETCHES {
            break;
        }
        let FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
        let mut sk = sketch.clone();
        // Best-effort solve with the external document's parameters; fall back to stored points if
        // an external link or reference isn't present in this standalone read.
        let _ = doc.solve_sketch(&vals, &mut sk, &stored, None);
        let mut profiles = solidcraft_sketch::find_profiles(&sk);
        if profiles.len() > MAX_SECTION_PROFILES {
            profiles.truncate(MAX_SECTION_PROFILES);
        }
        let depths = profile_depths(&profiles);
        let disabled_reason = profiles.is_empty().then(|| "empty".to_string());
        sketches.push(FileSectionSketch {
            id: f.id,
            name: f.name.clone(),
            component: component_label(doc, f.component),
            profiles,
            depths,
            disabled_reason,
        });
    }
    Ok(InspectedSectionFile {
        file_name: file_name.to_string(),
        format: FileSectionFormat::Solidcraft,
        detected_unit_mm: None,
        layers: Vec::new(),
        sketches,
    })
}

fn component_label(doc: &Document, comp: u64) -> String {
    match doc.components.iter().find(|c| c.id == comp) {
        Some(c) => c.name.clone(),
        None => doc.name.clone(),
    }
}

/// Validate custom section regions (non-empty, finite coordinates within profile bounds, capped size).
pub fn validate_custom_regions(cmd: &str, regions: &[Region2]) -> Result<()> {
    if regions.is_empty() {
        return Err(bad(cmd, "select at least one enclosed area for the section"));
    }
    if regions.len() > MAX_SECTION_PROFILES {
        return Err(bad(cmd, format!("custom section has more than {MAX_SECTION_PROFILES} regions")));
    }
    let mut total_segs = 0usize;
    for r in regions {
        for (loop_idx, lp) in r.loops().enumerate() {
            if lp.segs.is_empty() {
                return Err(bad(cmd, "custom section contains an empty loop"));
            }
            total_segs = total_segs.saturating_add(lp.segs.len());
            if total_segs > MAX_CUSTOM_SEGMENTS {
                return Err(bad(cmd, format!("custom section exceeds {MAX_CUSTOM_SEGMENTS} segments")));
            }
            for seg in &lp.segs {
                let valid = match *seg {
                    Seg2::Line { a, b } => point_ok(a) && point_ok(b),
                    Seg2::Arc { center, radius, start, sweep } => {
                        point_ok(center)
                            && radius.is_finite()
                            && radius > 0.0
                            && frame::within_profile_size(radius)
                            && start.is_finite()
                            && sweep.is_finite()
                    }
                    Seg2::Cubic { p0, p1, p2, p3 } => point_ok(p0) && point_ok(p1) && point_ok(p2) && point_ok(p3),
                    Seg2::Conic { a, apex, b, w } => point_ok(a) && point_ok(apex) && point_ok(b) && w.is_finite() && w > 0.0,
                    Seg2::Bezier { n, p } => {
                        let count = usize::from(n).saturating_add(1);
                        count <= p.len() && p.iter().take(count).all(|pt| point_ok(*pt))
                    }
                    Seg2::Rational { n, p, w } => {
                        let count = usize::from(n).saturating_add(1);
                        count <= p.len()
                            && p.iter().take(count).all(|pt| point_ok(*pt))
                            && w.iter().take(count).all(|weight| weight.is_finite() && *weight > 0.0)
                    }
                };
                if !valid {
                    return Err(bad(cmd, "custom section contains non-finite or out-of-range coordinates"));
                }
            }
            let n = lp.segs.len();
            for i in 0..n {
                let end = lp.segs[i].end();
                let next_start = lp.segs[(i + 1) % n].start();
                if end.dist(next_start) > 1e-3 {
                    return Err(bad(cmd, format!("`profile_custom` loop {loop_idx} is open between segment {i} and the next segment")));
                }
            }
        }
    }
    Ok(())
}

fn point_ok(p: Vec2) -> bool {
    frame::within_profile_size(p.x) && frame::within_profile_size(p.y)
}

/// Derive a clean default member body name from a file name and optional sketch name.
pub fn default_section_label(file_name: &str, sketch_name: Option<&str>) -> String {
    if let Some(sk) = sketch_name.map(str::trim).filter(|s| !s.is_empty() && *s != "Model Space") {
        return sk.to_string();
    }
    let stem = Path::new(file_name).file_stem().and_then(|s| s.to_str()).unwrap_or(file_name).trim();
    if stem.is_empty() { "Custom Profile".to_string() } else { stem.to_string() }
}

/// Parse and resolve `profile_file` on `frame.member`.
pub(super) fn profile_from_file_param(cmd: &str, v: &Value) -> Result<(MemberProfile, String)> {
    let obj = v.as_object().ok_or_else(|| bad(cmd, "`profile_file` must be an object"))?;
    let format = match obj.get("format").and_then(Value::as_str) {
        None => None,
        Some(f) => Some(FileSectionFormat::from_name(f).ok_or_else(|| bad(cmd, "`profile_file.format` must be `dxf` or `solidcraft`"))?),
    };
    let units = match obj.get("units").and_then(Value::as_str) {
        None => DxfUnitMode::File,
        Some(u) => DxfUnitMode::parse(u).ok_or_else(|| bad(cmd, "`profile_file.units` must be `file`, `mm`, `in` or `cm`"))?,
    };
    let layers: Option<Vec<String>> = match obj.get("layers") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => {
            let mut list = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| bad(cmd, "`profile_file.layers` must be strings"))?;
                list.push(s.to_string());
            }
            Some(list)
        }
        Some(_) => return Err(bad(cmd, "`profile_file.layers` must be a list of layer names")),
    };
    let inspected = read_source_from_obj(cmd, obj, format, units, layers.as_deref())?;
    let sketch = match obj.get("sketch") {
        None | Some(Value::Null) => inspected
            .sketches
            .iter()
            .find(|s| !s.profiles.is_empty())
            .or_else(|| inspected.sketches.first())
            .ok_or_else(|| bad(cmd, format!("{}: no sketches found in file", inspected.file_name)))?,
        Some(Value::Number(n)) => {
            let id = n.as_u64().ok_or_else(|| bad(cmd, "`profile_file.sketch` must be a sketch id or name"))?;
            inspected.sketches.iter().find(|s| s.id == id).ok_or_else(|| bad(cmd, format!("sketch id {id} not found in {}", inspected.file_name)))?
        }
        Some(Value::String(name)) => inspected
            .sketches
            .iter()
            .find(|s| s.name == *name)
            .ok_or_else(|| bad(cmd, format!("sketch `{name}` not found in {}", inspected.file_name)))?,
        Some(_) => return Err(bad(cmd, "`profile_file.sketch` must be a sketch id or name")),
    };
    if sketch.profiles.is_empty() {
        return Err(bad(cmd, format!("{}: `{}` has no closed enclosed areas", inspected.file_name, sketch.name)));
    }
    let indices: Vec<usize> = match obj.get("regions") {
        None | Some(Value::Null) => {
            // Default: all material faces (even nesting depth), matching Sketch ProfileSel::All.
            sketch.depths.iter().enumerate().filter(|(_, d)| *d % 2 == 0).map(|(i, _)| i).collect()
        }
        Some(Value::Array(arr)) if !arr.is_empty() && arr.len() <= MAX_SECTION_PROFILES => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let idx = item
                    .as_u64()
                    .and_then(|u| usize::try_from(u).ok())
                    .filter(|i| *i < sketch.profiles.len())
                    .ok_or_else(|| bad(cmd, format!("`profile_file.regions` index out of range (0..{})", sketch.profiles.len())))?;
                if !out.contains(&idx) {
                    out.push(idx);
                }
            }
            out
        }
        Some(_) => return Err(bad(cmd, "`profile_file.regions` must be a non-empty list of enclosed area indices")),
    };
    let picked: Vec<Region2> = indices.iter().filter_map(|&i| sketch.profiles.get(i).map(|p| p.region.clone())).collect();
    validate_custom_regions(cmd, &picked)?;
    let merged = solidcraft_sketch::merge_regions(&picked);
    if merged.len() != 1 {
        return Err(bad(
            cmd,
            format!("the selected enclosed areas form {} separate pieces (select areas that form one connected section)", merged.len()),
        ));
    }
    let sketch_name = (inspected.format == FileSectionFormat::Solidcraft).then(|| sketch.name.clone());
    let label = default_section_label(&inspected.file_name, sketch_name.as_deref());
    let file_path = obj
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() < 4096 && !s.chars().any(char::is_control))
        .map(str::to_string);
    let origin = ProfileSource {
        file_name: inspected.file_name,
        file_path,
        sketch_name,
        units: (inspected.format == FileSectionFormat::Dxf).then(|| units.as_str().to_string()),
        layers: (inspected.format == FileSectionFormat::Dxf).then_some(layers).flatten(),
        regions: indices,
    };
    Ok((MemberProfile::Custom { regions: merged, label: label.clone(), origin: Some(origin) }, label))
}

/// Parse `profile_custom` on `frame.member` (embedded regions from the UI Section Picker or Edit Feature).
pub(super) fn profile_from_custom_param(cmd: &str, v: &Value) -> Result<(MemberProfile, String)> {
    #[derive(Deserialize)]
    struct RawCustom {
        regions: Vec<Region2>,
        #[serde(default)]
        label: String,
        #[serde(default)]
        origin: Option<ProfileSource>,
    }
    let mut raw: RawCustom = serde_json::from_value(v.clone()).map_err(|e| bad(cmd, format!("`profile_custom`: {e}")))?;
    if let Some(origin) = &mut raw.origin {
        origin.file_path = origin.file_path.take().filter(|s| !s.trim().is_empty() && s.len() < 4096 && !s.chars().any(char::is_control));
    }
    validate_custom_regions(cmd, &raw.regions)?;
    let merged = solidcraft_sketch::merge_regions(&raw.regions);
    if merged.len() != 1 {
        return Err(bad(
            cmd,
            format!("the selected enclosed areas form {} separate pieces (select areas that form one connected section)", merged.len()),
        ));
    }
    let label = if raw.label.trim().is_empty() {
        raw.origin.as_ref().map(|s| default_section_label(&s.file_name, s.sketch_name.as_deref())).unwrap_or_else(|| "Custom Profile".to_string())
    } else {
        raw.label.trim().to_string()
    };
    Ok((MemberProfile::Custom { regions: merged, label: label.clone(), origin: raw.origin }, label))
}

fn read_source_from_obj(
    cmd: &str,
    obj: &serde_json::Map<String, Value>,
    format: Option<FileSectionFormat>,
    units: DxfUnitMode,
    layers: Option<&[String]>,
) -> Result<InspectedSectionFile> {
    let has_text = obj.get("text").is_some_and(|v| !v.is_null());
    let has_path = obj.get("path").is_some_and(|v| !v.is_null());
    if has_text && has_path {
        return Err(bad(cmd, "give either `path` or `text`, not both"));
    }
    if let Some(text) = obj.get("text").and_then(Value::as_str) {
        if text.len() > solidcraft_io::limits::max_design_bytes() {
            return Err(bad(cmd, "the file text is too large"));
        }
        let default_name = match format {
            Some(FileSectionFormat::Solidcraft) => "section.sc",
            Some(FileSectionFormat::Dxf) => "section.dxf",
            None if text.trim_start().starts_with('{') => "section.sc",
            None => "section.dxf",
        };
        let file_name = obj.get("file_name").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).unwrap_or(default_name);
        return inspect_bytes(text.as_bytes(), file_name, format, units, layers);
    }
    if let Some(path) = obj.get("path").and_then(Value::as_str).filter(|s| !s.trim().is_empty() && s.len() < 4096) {
        return inspect_path(path, format, units, layers);
    }
    Err(bad(cmd, "give `path` or `text`"))
}

/// Command handler for `frame.profile_file.inspect`: lists sketches, DXF layers, and enclosed areas
/// with their areas and bounding dimensions without modifying the design.
pub(super) fn inspect_command(_s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.profile_file.inspect";
    let obj = p.as_object().ok_or_else(|| bad(cmd, "parameters must be an object"))?;
    let format = match obj.get("format").and_then(Value::as_str) {
        None => None,
        Some(f) => Some(FileSectionFormat::from_name(f).ok_or_else(|| bad(cmd, "`format` must be `dxf` or `solidcraft`"))?),
    };
    let units = match obj.get("units").and_then(Value::as_str) {
        None => DxfUnitMode::File,
        Some(u) => DxfUnitMode::parse(u).ok_or_else(|| bad(cmd, "`units` must be `file`, `mm`, `in` or `cm`"))?,
    };
    let layers: Option<Vec<String>> = match obj.get("layers") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => {
            let mut list = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| bad(cmd, "`layers` must be strings"))?;
                list.push(s.to_string());
            }
            Some(list)
        }
        Some(_) => return Err(bad(cmd, "`layers` must be a list of layer names")),
    };
    let inspected = read_source_from_obj(cmd, obj, format, units, layers.as_deref())?;
    let sketches_json: Vec<Value> = inspected
        .sketches
        .iter()
        .map(|sk| {
            let regions_json: Vec<Value> = sk
                .profiles
                .iter()
                .enumerate()
                .map(|(i, pr)| {
                    let bb = pr.region.outer.polyline(SAMPLE_TOL_MM).bounds();
                    let sz = bb.size();
                    json!({
                        "index": i,
                        "area": pr.area,
                        "width": sz.x,
                        "height": sz.y,
                        "min": [bb.min.x, bb.min.y],
                        "max": [bb.max.x, bb.max.y],
                        "holes": pr.region.holes.len(),
                        "depth": sk.depths.get(i).copied().unwrap_or(0),
                    })
                })
                .collect();
            json!({
                "id": sk.id,
                "name": sk.name,
                "component": sk.component,
                "regions": regions_json,
            })
        })
        .collect();
    let layers_json: Vec<Value> = inspected.layers.iter().map(|(name, count)| json!({"name": name, "entities": count})).collect();
    Ok(json!({
        "file_name": inspected.file_name,
        "format": inspected.format.as_str(),
        "detected_unit_mm": inspected.detected_unit_mm,
        "layers": layers_json,
        "sketches": sketches_json,
    }))
}

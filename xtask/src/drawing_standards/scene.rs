//! Scene, inspection bundle, and spatial index types for `cargo xtask drawing-standards`.
//!
//! Reads the JSON produced by `drawing.scene`, enriched optionally with `drawing.inspect`,
//! `drawing.view.inspect`, dimension kind metadata, and sheet export paths.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Drafting standard profile selected for checking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Standard {
    /// ASME Y14.2 / Y14.3 / Y14.5-2018 (metric, third-angle projection).
    Asme,
    /// ASME Y14.2 / Y14.3 / Y14.5-2018 (inch, third-angle projection).
    AsmeInch,
    /// ISO 128 / 129 / 1101 / 5455 / 5457 (metric, first-angle projection).
    Iso,
}

impl Standard {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "asme" | "asme-mm" | "asme_mm" => Ok(Self::Asme),
            "asme-inch" | "asme_inch" | "asme-in" | "ansi" => Ok(Self::AsmeInch),
            "iso" => Ok(Self::Iso),
            other => Err(format!("unknown standard `{other}`; expected `asme`, `asme_inch`, or `iso`")),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Asme => "asme",
            Self::AsmeInch => "asme_inch",
            Self::Iso => "iso",
        }
    }

    pub fn is_asme(self) -> bool {
        matches!(self, Self::Asme | Self::AsmeInch)
    }

    pub fn is_metric(self) -> bool {
        matches!(self, Self::Asme | Self::Iso)
    }
}

/// Complete input bundle for a sheet standards check.
///
/// A raw `drawing.scene` reply deserializes directly into this type; optional fields carry
/// companion metadata from `drawing.view.inspect`, `drawing.inspect`, and dimension kinds.
#[derive(Debug, Default, Deserialize)]
pub struct SheetBundle {
    #[serde(default)]
    pub sheet: Option<String>,
    #[serde(default)]
    pub scene: PaperScene,
    #[serde(default)]
    pub views: Vec<SceneView>,
    #[serde(default)]
    pub objects: Vec<SceneObject>,
    #[serde(default)]
    pub dimensions: Vec<SceneDimension>,
    /// Optional view details keyed by encoded view id (from `drawing.view.inspect`).
    #[serde(default)]
    pub view_info: BTreeMap<String, ViewInfo>,
    /// Optional standard-view role mapping (`view`, `top`, `right`, `iso` -> view id).
    #[serde(default)]
    pub roles: BTreeMap<String, Option<String>>,
    /// Optional drawing-level info (from `drawing.inspect`).
    #[serde(default)]
    pub drawing_info: Option<DrawingInfo>,
    /// Optional dimension kind map (encoded dimension id or numeric object id -> kind string such
    /// as `overall`, `ordinate`, `chain`, `cylinder`, `linear`).
    #[serde(default)]
    pub dim_kinds: BTreeMap<String, String>,
    /// Optional sheet/view scale text (e.g. `"1:2"`), checked against ISO 5455 preferred scales.
    #[serde(default)]
    pub scale: Option<String>,
    #[serde(default)]
    pub(super) sufficiency: Option<super::sufficiency::Input>,
    #[serde(default)]
    pub(super) remeasure: Option<super::remeasure::RemeasureBundle>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PaperScene {
    #[serde(default)]
    pub size_mm: Vec<f64>,
    #[serde(default)]
    pub groups: Vec<SceneGroup>,
    #[serde(default)]
    pub fonts: Vec<SceneFont>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SceneFont {
    #[serde(default)]
    pub id: Value,
    #[serde(default)]
    pub metrics: Option<FontMetrics>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FontMetrics {
    #[serde(default)]
    pub cap_height: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SceneGroup {
    #[serde(default)]
    pub object: Option<Value>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub adjacent: Option<bool>,
    #[serde(default)]
    pub items: Vec<SceneItem>,
}

impl SceneGroup {
    pub fn object_key(&self) -> Option<String> {
        match &self.object {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            Some(Value::Number(n)) => n.as_u64().map(encode_crockford).or_else(|| Some(n.to_string())),
            _ => None,
        }
    }

    pub fn object_u64(&self) -> Option<u64> {
        match &self.object {
            Some(Value::Number(n)) => n.as_u64(),
            Some(Value::String(s)) => decode_crockford(s),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SceneItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub width_mm: Option<f64>,
    #[serde(default)]
    pub pattern: Option<DashPattern>,
    #[serde(default)]
    pub path: Vec<PathSeg>,
    #[serde(default)]
    pub region: Option<FillRegion>,
    #[serde(default)]
    pub font: Option<Value>,
    #[serde(default)]
    pub scale: Option<f64>,
    #[serde(default)]
    pub angle: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    /// Optional annotation flags used by synthetic/enriched scenes.
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub basic: Option<bool>,
    #[serde(default)]
    pub boxed: Option<bool>,
    #[serde(default)]
    pub not_to_scale: Option<bool>,
    #[serde(default)]
    pub underline: Option<bool>,
    #[serde(default)]
    pub attached_to: Option<String>,
    #[serde(default)]
    pub group: Option<Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct DashPattern {
    #[serde(default)]
    pub lengths_mm: Vec<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FillRegion {
    #[serde(default)]
    pub outer: Option<FillLoop>,
    #[serde(default)]
    pub holes: Vec<FillLoop>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FillLoop {
    #[serde(default)]
    pub segs: Vec<PathSeg>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct PathSeg {
    #[serde(rename = "type", default)]
    pub seg_type: String,
    #[serde(default)]
    pub a: Option<[f64; 2]>,
    #[serde(default)]
    pub b: Option<[f64; 2]>,
    #[serde(default)]
    pub center: Option<[f64; 2]>,
    #[serde(default)]
    pub radius: Option<f64>,
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub sweep: Option<f64>,
    #[serde(default)]
    pub p0: Option<[f64; 2]>,
    #[serde(default)]
    pub p1: Option<[f64; 2]>,
    #[serde(default)]
    pub p2: Option<[f64; 2]>,
    #[serde(default)]
    pub p3: Option<[f64; 2]>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SceneView {
    #[serde(default)]
    pub view: String,
    #[serde(default)]
    pub label: Option<SceneLabel>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SceneLabel {
    #[serde(default)]
    pub drawn: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SceneObject {
    #[serde(default)]
    pub object: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub bounds_mm: Option<Box2>,
    #[serde(default)]
    pub boundary_mm: Option<Box2>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SceneDimension {
    #[serde(default)]
    pub dimension: String,
    #[serde(default)]
    pub view: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub drawn: bool,
}

impl SceneDimension {
    pub(super) fn usable(&self) -> bool {
        self.drawn && self.status == "ok"
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct Box2 {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ViewInfo {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub scale: Option<String>,
    #[serde(default)]
    pub direction: Option<ViewDirection>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct ViewDirection {
    #[serde(default)]
    pub direction: Option<[f64; 3]>,
    #[serde(default)]
    pub x: Option<[f64; 3]>,
    #[serde(default)]
    pub y: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct DrawingInfo {
    #[serde(default)]
    pub sheets: Vec<SheetMeta>,
    #[serde(default)]
    pub revisions: Option<RevisionMeta>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct SheetMeta {
    #[serde(default)]
    pub title_block_cells: Vec<TitleBlockCell>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TitleBlockCell {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RevisionMeta {
    #[serde(default)]
    pub rows: Vec<RevisionRow>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RevisionRow {
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub designer: Option<String>,
}

/// Flattened text run with its parent group's kind and object id.
#[derive(Clone, Debug)]
pub struct TextEntry<'a> {
    pub group_kind: &'a str,
    pub object: Option<String>,
    pub group_index: usize,
    pub item: &'a SceneItem,
}

impl TextEntry<'_> {
    pub fn text(&self) -> &str {
        self.item.text.as_deref().unwrap_or("")
    }

    pub fn object_label(&self) -> String {
        match &self.object {
            Some(id) => format!("{}:{id}", self.group_kind),
            None => self.group_kind.to_string(),
        }
    }
}

/// Capital height of a text run in sheet millimetres (ASME Y14.2 / ISO 3098).
pub fn text_height_mm(run: &SceneItem, fonts: &[SceneFont]) -> Option<f64> {
    let font = run.font.as_ref().and_then(|id| fonts.iter().find(|f| &f.id == id)).or_else(|| fonts.first())?;
    let cap = font.metrics.as_ref()?.cap_height?;
    let scale = run.scale.unwrap_or(0.0);
    if cap.is_finite() && scale.is_finite() && cap > 0.0 && scale > 0.0 { Some(cap * scale) } else { None }
}

const CROCKFORD: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// Encode a numeric scene object id into SolidCraft's lowercase Crockford base-32 form.
pub fn encode_crockford(mut n: u64) -> String {
    if n == 0 {
        return "0".to_string();
    }
    let mut digits = Vec::new();
    while n > 0 {
        let idx = (n % 32) as usize;
        digits.push(CROCKFORD[idx] as char);
        n /= 32;
    }
    digits.reverse();
    digits.into_iter().collect()
}

/// Decode a Crockford base-32 id (or decimal integer string) into a numeric object id.
pub fn decode_crockford(raw: &str) -> Option<u64> {
    if raw.is_empty() {
        return None;
    }
    if let Ok(n) = raw.parse::<u64>() {
        return Some(n);
    }
    let mut acc: u64 = 0;
    for b in raw.bytes() {
        let low = b.to_ascii_lowercase();
        let pos = CROCKFORD.iter().position(|&c| c == low)? as u64;
        acc = acc.checked_mul(32)?.checked_add(pos)?;
    }
    Some(acc)
}

/// Resolve a dimension group's kind from `dim_kinds` (accepting either Crockford or decimal keys).
pub fn lookup_dim_kind<'a>(dim_kinds: &'a BTreeMap<String, String>, group: &SceneGroup) -> Option<&'a str> {
    if let Some(key) = group.object_key()
        && let Some(kind) = dim_kinds.get(&key)
    {
        return Some(kind.as_str());
    }
    if let Some(num) = group.object_u64() {
        let dec = num.to_string();
        if let Some(kind) = dim_kinds.get(&dec) {
            return Some(kind.as_str());
        }
        let enc = encode_crockford(num);
        if let Some(kind) = dim_kinds.get(&enc) {
            return Some(kind.as_str());
        }
        for (k, v) in dim_kinds {
            if decode_crockford(k) == Some(num) {
                return Some(v.as_str());
            }
        }
    }
    None
}

/// Sample a paper path segment into a polyline for 2D proximity queries.
pub fn seg_points(seg: &PathSeg, step_deg: f64) -> Vec<[f64; 2]> {
    match seg.seg_type.as_str() {
        "arc" => {
            let (Some(c), Some(r), Some(a0), Some(sw)) = (seg.center, seg.radius, seg.start, seg.sweep) else {
                return Vec::new();
            };
            if !c[0].is_finite() || !c[1].is_finite() || !r.is_finite() || !a0.is_finite() || !sw.is_finite() || r <= 0.0 {
                return Vec::new();
            }
            let step = step_deg.max(1.0);
            let n = ((sw.to_degrees().abs() / step).floor() as usize + 1).clamp(2, 720);
            let denom = (n - 1) as f64;
            (0..n)
                .map(|k| {
                    let ang = a0 + sw * (k as f64) / denom;
                    [c[0] + r * ang.cos(), c[1] + r * ang.sin()]
                })
                .collect()
        }
        "cubic" => {
            let (Some(p0), Some(p1), Some(p2), Some(p3)) = (seg.p0, seg.p1, seg.p2, seg.p3) else {
                return Vec::new();
            };
            let steps = 16usize;
            (0..=steps)
                .map(|k| {
                    let t = (k as f64) / (steps as f64);
                    let u = 1.0 - t;
                    let x = u * u * u * p0[0] + 3.0 * u * u * t * p1[0] + 3.0 * u * t * t * p2[0] + t * t * t * p3[0];
                    let y = u * u * u * p0[1] + 3.0 * u * u * t * p1[1] + 3.0 * u * t * t * p2[1] + t * t * t * p3[1];
                    [x, y]
                })
                .collect()
        }
        _ => {
            let mut out = Vec::with_capacity(2);
            if let Some(a) = seg.a
                && a[0].is_finite()
                && a[1].is_finite()
            {
                out.push(a);
            }
            if let Some(b) = seg.b
                && b[0].is_finite()
                && b[1].is_finite()
            {
                out.push(b);
            }
            out
        }
    }
}

/// Shortest Euclidean distance from `pt` to segment `(a, b)`.
pub fn dist_to_segment(pt: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq == 0.0 { 0.0 } else { (((pt[0] - a[0]) * dx + (pt[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0) };
    (pt[0] - (a[0] + t * dx)).hypot(pt[1] - (a[1] + t * dy))
}

/// Uniform 2D grid index over polyline segments so point-to-geometry distance checks only inspect
/// nearby cells. `near(pt, tol)` agrees exactly with scanning every segment in `lines`.
type Seg2D = ([f64; 2], [f64; 2]);

#[derive(Clone, Debug)]
pub struct SegIndex {
    cell: f64,
    grid: BTreeMap<(i64, i64), Vec<Seg2D>>,
    overflow: Vec<Seg2D>,
}

/// Cap cells indexed per segment; longer segments go into `overflow` so `near` stays exact.
const MAX_CELLS_PER_SEG: usize = 4096;

impl SegIndex {
    pub fn build(lines: &[Vec<[f64; 2]>], cell: f64) -> Self {
        let cell = if cell.is_finite() && cell > 1e-6 { cell } else { 1.0 };
        let mut grid: BTreeMap<(i64, i64), Vec<Seg2D>> = BTreeMap::new();
        let mut overflow = Vec::new();
        for pts in lines {
            for pair in pts.windows(2) {
                let a = pair[0];
                let b = pair[1];
                if !a[0].is_finite() || !a[1].is_finite() || !b[0].is_finite() || !b[1].is_finite() {
                    continue;
                }
                let dx = b[0] - a[0];
                let dy = b[1] - a[1];
                let len = dx.hypot(dy);
                let steps = ((len / (cell * 0.5)).ceil() as usize).max(1);
                if steps > MAX_CELLS_PER_SEG {
                    overflow.push((a, b));
                    continue;
                }
                let mut prev: Option<(i64, i64)> = None;
                for k in 0..=steps {
                    let t = (k as f64) / (steps as f64);
                    let x = a[0] + dx * t;
                    let y = a[1] + dy * t;
                    let key = ((x / cell).floor() as i64, (y / cell).floor() as i64);
                    if prev != Some(key) {
                        grid.entry(key).or_default().push((a, b));
                        prev = Some(key);
                    }
                }
            }
        }
        Self { cell, grid, overflow }
    }

    pub fn near(&self, pt: [f64; 2], tol: f64) -> bool {
        if !pt[0].is_finite() || !pt[1].is_finite() || !tol.is_finite() || tol < 0.0 {
            return false;
        }
        for &(a, b) in &self.overflow {
            if dist_to_segment(pt, a, b) <= tol {
                return true;
            }
        }
        // Expand by one cell margin for diagonal grid crossings between sample steps.
        let pad = tol + self.cell * 0.5;
        let x0 = ((pt[0] - pad) / self.cell).floor() as i64;
        let x1 = ((pt[0] + pad) / self.cell).floor() as i64;
        let y0 = ((pt[1] - pad) / self.cell).floor() as i64;
        let y1 = ((pt[1] + pad) / self.cell).floor() as i64;
        let span_x = x1.saturating_sub(x0).saturating_add(1);
        let span_y = y1.saturating_sub(y0).saturating_add(1);
        if span_x.saturating_mul(span_y) > MAX_CELLS_PER_SEG as i64 {
            return self.grid.values().flatten().any(|&(a, b)| dist_to_segment(pt, a, b) <= tol);
        }
        for ix in x0..=x1 {
            for iy in y0..=y1 {
                if let Some(segs) = self.grid.get(&(ix, iy)) {
                    for &(a, b) in segs {
                        if dist_to_segment(pt, a, b) <= tol {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

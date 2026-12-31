//! Exact kernel re-measurement and paper-value precision comparison for
//! `cargo xtask drawing-remeasure`.
//!
//! Resolves each drawing dimension's persistent model references (`ModelPoint`, `ModelEdge`,
//! `ModelFace`, `Silhouette`) against SolidCraft's exact `model.faces` and `model.edges` data,
//! computes the exact analytic value on the view basis, and checks that every paper value agrees
//! within the displayed precision.

use std::collections::BTreeMap;
use std::f64::consts::PI;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Relative tolerance for comparing unrounded internal values (`drawing.dimension.inspect.value`)
/// against the independent exact re-measurement.
pub const INTERNAL_REL_TOL: f64 = 1e-5;

/// Small floating-point guard added to half-ULP displayed precision tolerance.
const PRECISION_EPS: f64 = 1e-6;

/// Complete offline/live snapshot for re-measuring every dimension on one sheet.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct RemeasureBundle {
    #[serde(default)]
    pub sheet: Option<String>,
    /// Sheet display length unit (`"mm"`, `"cm"`, `"m"`, `"in"`, `"ft"`). Defaults to `"mm"`.
    #[serde(default = "default_units")]
    pub units: String,
    /// Exact kernel geometry per body name (from `model.faces` and `model.edges`).
    #[serde(default)]
    pub bodies: BTreeMap<String, KernelBody>,
    /// View bases keyed by encoded view id (from `drawing.view.inspect`).
    #[serde(default)]
    pub views: BTreeMap<String, ViewBasis>,
    /// Dimension inspection results for the sheet (from `drawing.dimension.inspect`).
    #[serde(default)]
    pub dimensions: Vec<InspectedDimension>,
    /// Actual paper text runs per dimension id, extracted from `drawing.scene`.
    #[serde(default)]
    pub paper_texts: BTreeMap<String, Vec<String>>,
    /// Drawn flag per dimension id from `drawing.scene`'s `dimensions[]` list.
    #[serde(default)]
    pub drawn_flags: BTreeMap<String, bool>,
}

fn default_units() -> String {
    "mm".to_string()
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct KernelBody {
    #[serde(default)]
    pub faces: Vec<KernelFace>,
    #[serde(default)]
    pub edges: Vec<KernelEdge>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct KernelFace {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub area: f64,
    #[serde(default)]
    pub plane_normal: Option<[f64; 3]>,
    #[serde(default)]
    pub point: Option<[f64; 3]>,
    #[serde(default)]
    pub cylinder: Option<KernelCylinder>,
    #[serde(default)]
    pub sphere: Option<KernelSphere>,
    #[serde(default)]
    pub cone: Option<KernelCone>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct KernelCylinder {
    pub origin: [f64; 3],
    pub axis: [f64; 3],
    pub radius: f64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct KernelSphere {
    pub center: [f64; 3],
    pub radius: f64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct KernelCone {
    pub half_angle_deg: f64,
    /// The cone's axis, which an angle to it reads (#33251).
    #[serde(default)]
    pub axis: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct KernelEdge {
    #[serde(default)]
    pub name: Option<String>,
    pub mid: [f64; 3],
    #[serde(default)]
    pub length: f64,
    #[serde(default)]
    pub start: Option<[f64; 3]>,
    #[serde(default)]
    pub end: Option<[f64; 3]>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct ViewBasis {
    pub x: [f64; 3],
    pub y: [f64; 3],
    pub direction: [f64; 3],
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct InspectedDimension {
    pub dimension: String,
    pub view: String,
    pub record: Value,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub why: Option<String>,
    /// Reported value in model millimetres (or degrees for angles).
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub members: Vec<InspectedMember>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct InspectedMember {
    pub value: f64,
    #[serde(default)]
    pub text: String,
}

#[derive(Clone, Debug, Deserialize)]
struct DimensionRecord {
    pub kind: DimensionKind,
    #[serde(default = "default_decimals")]
    pub decimals: u8,
}

fn default_decimals() -> u8 {
    2
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum DimensionKind {
    Linear {
        a: ModelPoint,
        b: ModelPoint,
        direction: LinearDirection,
        reading: Reading,
    },
    Length {
        edge: ModelEdge,
        direction: LinearDirection,
        reading: Reading,
    },
    Angle {
        a: AngleArm,
        b: AngleArm,
        reading: Reading,
        #[serde(default)]
        other_side: bool,
    },
    Radial {
        edge: ModelEdge,
        #[serde(default)]
        diameter: bool,
    },
    Chain {
        points: Vec<ModelPoint>,
        direction: LinearDirection,
    },
    Baseline {
        origin: ModelPoint,
        targets: Vec<ModelPoint>,
        direction: LinearDirection,
    },
    Ordinate {
        origin: ModelPoint,
        targets: Vec<ModelPoint>,
        direction: LinearDirection,
    },
    Cylinder {
        face: ModelFace,
    },
    Sphere {
        face: ModelFace,
    },
    Cone {
        face: ModelFace,
    },
    Silhouettes {
        a: SilhouetteRef,
        b: SilhouetteRef,
        direction: LinearDirection,
    },
    Faces {
        a: ModelFace,
        b: ModelFace,
        direction: LinearDirection,
    },
}

impl DimensionKind {
    fn kind_name(&self) -> &'static str {
        match self {
            Self::Linear { .. } => "linear",
            Self::Length { .. } => "length",
            Self::Angle { .. } => "angle",
            Self::Radial { .. } => "radial",
            Self::Chain { .. } => "chain",
            Self::Baseline { .. } => "baseline",
            Self::Ordinate { .. } => "ordinate",
            Self::Cylinder { .. } => "cylinder",
            Self::Sphere { .. } => "sphere",
            Self::Cone { .. } => "cone",
            Self::Silhouettes { .. } => "silhouettes",
            Self::Faces { .. } => "faces",
        }
    }

    fn is_angle(&self) -> bool {
        matches!(self, Self::Angle { .. } | Self::Cone { .. })
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LinearDirection {
    Horizontal,
    Vertical,
    Aligned,
    Along([f64; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reading {
    Projected,
    True,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SilhouetteSide {
    Near,
    Far,
}

#[derive(Clone, Debug, Deserialize)]
struct SilhouetteRef {
    face: ModelFace,
    side: SilhouetteSide,
}

#[derive(Clone, Debug, Deserialize)]
struct ModelEdge {
    body: String,
    name: String,
}

#[derive(Clone, Debug, Deserialize)]
struct ModelFace {
    body: String,
    name: String,
}

/// An angle's line (#33251): an edge, saved bare, or `{axis: face}`, a cylinder's or cone's axis.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum AngleArm {
    Edge(ModelEdge),
    Axis { axis: ModelFace },
}

#[derive(Clone, Debug, Deserialize)]
struct ModelPoint {
    body: String,
    edges: Vec<String>,
    #[serde(default)]
    centre: bool,
}

/// Numeric value and displayed decimal precision parsed from a paper text string.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParsedPaper {
    pub value: f64,
    pub decimals: u8,
}

impl ParsedPaper {
    /// Maximum allowed rounding error for a number shown to `self.decimals` decimal places.
    pub fn precision_tolerance(self) -> f64 {
        0.5 * 10_f64.powi(-i32::from(self.decimals)) + PRECISION_EPS
    }
}

/// Outcome of re-measuring one dimension (or one member of a chain/baseline/ordinate set).
#[derive(Clone, Debug, Serialize)]
pub struct DimensionCheck {
    pub dimension: String,
    pub view: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member: Option<usize>,
    pub passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paper_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paper_value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub displayed_decimals: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precision_tol: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact_value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inspect_value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Structured re-measurement report for one sheet.
#[derive(Clone, Debug, Serialize)]
pub struct RemeasureReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    pub units: String,
    pub passed: bool,
    pub checked_count: usize,
    pub failure_count: usize,
    pub results: Vec<DimensionCheck>,
}

/// Re-measure every dimension in `bundle` against the exact kernel geometry and compare against
/// its displayed paper value.
pub fn check_bundle(bundle: &RemeasureBundle) -> RemeasureReport {
    let mut results = Vec::new();
    for dim in &bundle.dimensions {
        check_one_dimension(bundle, dim, &mut results);
    }
    let failure_count = results.iter().filter(|r| !r.passed).count();
    RemeasureReport {
        sheet: bundle.sheet.clone(),
        units: bundle.units.clone(),
        passed: failure_count == 0,
        checked_count: results.len(),
        failure_count,
        results,
    }
}

fn check_one_dimension(bundle: &RemeasureBundle, dim: &InspectedDimension, out: &mut Vec<DimensionCheck>) {
    let record: DimensionRecord = match serde_json::from_value(dim.record.clone()) {
        Ok(r) => r,
        Err(e) => {
            out.push(fail_check(dim, "unknown", None, format!("could not parse dimension record: {e}")));
            return;
        }
    };
    let kind_name = record.kind.kind_name();

    if dim.status != "ok" && !dim.status.is_empty() {
        let why = dim.why.as_deref().map(|w| format!(": {w}")).unwrap_or_default();
        out.push(fail_check(dim, kind_name, None, format!("dimension status is '{}'{}", dim.status, why)));
        return;
    }
    if bundle.drawn_flags.get(&dim.dimension) == Some(&false) {
        out.push(fail_check(dim, kind_name, None, "dimension is not drawn in drawing.scene".to_string()));
        return;
    }
    let Some(basis) = bundle.views.get(&dim.view) else {
        out.push(fail_check(dim, kind_name, None, format!("view '{}' basis missing from bundle", dim.view)));
        return;
    };

    let exact_values = match remeasure_kind(&record.kind, basis, &bundle.bodies, dim.text.as_deref()) {
        Ok(vals) => vals,
        Err(e) => {
            out.push(fail_check(dim, kind_name, None, format!("exact kernel re-measure failed: {e}")));
            return;
        }
    };

    let is_angle = record.kind.is_angle();
    let convert = |mm_or_deg: f64| -> Result<f64, String> { if is_angle { Ok(mm_or_deg) } else { mm_to_display_units(mm_or_deg, &bundle.units) } };

    match exact_values {
        ExactMeasured::Single(exact_mm_or_deg) => {
            let paper_text = bundle.paper_texts.get(&dim.dimension).and_then(|v| v.first()).cloned().or_else(|| dim.text.clone());
            let check = compare_single(dim, kind_name, None, exact_mm_or_deg, dim.value, paper_text, record.decimals, &convert);
            out.push(check);
        }
        ExactMeasured::Members(exact_members) => {
            let scene_texts = bundle.paper_texts.get(&dim.dimension);
            // Ordinate sets also emit an origin "0" label in drawing.scene; drop bare leading origin "0" when aligning.
            let aligned_scene_texts: Option<Vec<String>> = scene_texts.map(|raw| {
                if raw.len() == exact_members.len() + 1 && raw.first().is_some_and(|s| s.trim() == "0") { raw[1..].to_vec() } else { raw.clone() }
            });
            for (idx, exact_mm) in exact_members.into_iter().enumerate() {
                let member_inspect = dim.members.get(idx);
                let paper_text = aligned_scene_texts
                    .as_ref()
                    .and_then(|v| v.get(idx))
                    .cloned()
                    .or_else(|| member_inspect.map(|m| m.text.clone()).filter(|t| !t.is_empty()));
                let inspect_val = member_inspect.map(|m| m.value);
                let check = compare_single(dim, kind_name, Some(idx), exact_mm, inspect_val, paper_text, record.decimals, &convert);
                out.push(check);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compare_single<F>(
    dim: &InspectedDimension,
    kind_name: &str,
    member: Option<usize>,
    exact_raw: f64,
    inspect_raw: Option<f64>,
    paper_text: Option<String>,
    fallback_decimals: u8,
    convert: &F,
) -> DimensionCheck
where
    F: Fn(f64) -> Result<f64, String>,
{
    let exact_disp = match convert(exact_raw) {
        Ok(v) => v,
        Err(e) => return fail_check(dim, kind_name, member, e),
    };
    let inspect_disp = match inspect_raw {
        Some(v) => match convert(v) {
            Ok(d) => Some(d),
            Err(e) => return fail_check(dim, kind_name, member, e),
        },
        None => None,
    };

    // Check internal unrounded value against exact kernel value first.
    if let Some(iv) = inspect_disp {
        let internal_tol = INTERNAL_REL_TOL * exact_disp.abs().max(1.0);
        if (iv - exact_disp).abs() > internal_tol {
            return DimensionCheck {
                dimension: dim.dimension.clone(),
                view: dim.view.clone(),
                kind: kind_name.to_string(),
                member,
                passed: false,
                paper_text,
                paper_value: None,
                displayed_decimals: None,
                precision_tol: None,
                exact_value: Some(exact_disp),
                inspect_value: Some(iv),
                delta: Some((iv - exact_disp).abs()),
                reason: Some(format!(
                    "dimension value {iv:.6} disagrees with exact kernel measurement {exact_disp:.6} (delta {:.6} > tol {internal_tol:.6})",
                    (iv - exact_disp).abs()
                )),
            };
        }
    }

    let Some(text) = paper_text else {
        return DimensionCheck {
            dimension: dim.dimension.clone(),
            view: dim.view.clone(),
            kind: kind_name.to_string(),
            member,
            passed: false,
            paper_text: None,
            paper_value: None,
            displayed_decimals: None,
            precision_tol: None,
            exact_value: Some(exact_disp),
            inspect_value: inspect_disp,
            delta: None,
            reason: Some("dimension has no displayed paper text".to_string()),
        };
    };

    let Some(parsed) = parse_paper_measurement(&text) else {
        return DimensionCheck {
            dimension: dim.dimension.clone(),
            view: dim.view.clone(),
            kind: kind_name.to_string(),
            member,
            passed: false,
            paper_text: Some(text.clone()),
            paper_value: None,
            displayed_decimals: None,
            precision_tol: None,
            exact_value: Some(exact_disp),
            inspect_value: inspect_disp,
            delta: None,
            reason: Some(format!("paper text '{text}' contains no parseable numeric measurement")),
        };
    };

    // Use the text's displayed decimal places (or fallback record.decimals only if text had none? No:
    // if paper prints "25" with 0 decimals, displayed precision IS 0 decimals = ±0.5!).
    let _ = fallback_decimals;
    let tol = parsed.precision_tolerance();
    let delta = (parsed.value - exact_disp).abs();
    let passed = delta <= tol;
    let reason = if passed {
        None
    } else {
        Some(format!(
            "paper value {} ('{}', {} decimal{}) differs from exact kernel value {:.6} by {:.6} (exceeds displayed precision {:.6})",
            parsed.value,
            text,
            parsed.decimals,
            if parsed.decimals == 1 { "" } else { "s" },
            exact_disp,
            delta,
            tol
        ))
    };

    DimensionCheck {
        dimension: dim.dimension.clone(),
        view: dim.view.clone(),
        kind: kind_name.to_string(),
        member,
        passed,
        paper_text: Some(text),
        paper_value: Some(parsed.value),
        displayed_decimals: Some(parsed.decimals),
        precision_tol: Some(tol),
        exact_value: Some(exact_disp),
        inspect_value: inspect_disp,
        delta: Some(delta),
        reason,
    }
}

fn fail_check(dim: &InspectedDimension, kind: &str, member: Option<usize>, reason: String) -> DimensionCheck {
    DimensionCheck {
        dimension: dim.dimension.clone(),
        view: dim.view.clone(),
        kind: kind.to_string(),
        member,
        passed: false,
        paper_text: dim.text.clone(),
        paper_value: None,
        displayed_decimals: None,
        precision_tol: None,
        exact_value: None,
        inspect_value: dim.value,
        delta: None,
        reason: Some(reason),
    }
}

enum ExactMeasured {
    Single(f64),
    Members(Vec<f64>),
}

/// Convert a length in model millimetres into the drawing's display unit.
pub fn mm_to_display_units(mm: f64, units: &str) -> Result<f64, String> {
    if !mm.is_finite() {
        return Err("non-finite measurement".to_string());
    }
    match units.trim().to_ascii_lowercase().as_str() {
        "" | "mm" | "millimetre" | "millimetres" | "millimeter" | "millimeters" => Ok(mm),
        "cm" | "centimetre" | "centimetres" | "centimeter" | "centimeters" => Ok(mm / 10.0),
        "m" | "metre" | "metres" | "meter" | "meters" => Ok(mm / 1000.0),
        "in" | "inch" | "inches" => Ok(mm / 25.4),
        "ft" | "foot" | "feet" => Ok(mm / 304.8),
        other => Err(format!("unsupported drawing length unit '{other}'")),
    }
}

/// Parse the primary displayed measurement and its displayed decimal count from paper text.
///
/// Handles repeat prefixes (`4X Ø10.00`), symbol prefixes (`Ø`, `⌀`, `R`, `SR`, `SØ`), reference
/// parentheses (`(25.4)`), decimal commas (`12,50`), degree suffix (`45.0°`), and trailing
/// tolerances (`25.00 ±0.10`, `25.0 +0.2/-0.1`).
pub fn parse_paper_measurement(raw: &str) -> Option<ParsedPaper> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    // Strip enclosing reference parentheses.
    if s.starts_with('(') && s.ends_with(')') && s.len() >= 2 {
        s = s[1..s.len() - 1].trim();
    }
    // Drop trailing tolerance text after ± or whitespace followed by +/-.
    if let Some((head, _)) = s.split_once('±') {
        s = head.trim();
    }
    // Strip leading repeat count like "4X " or "2× ".
    if let Some(rest) = strip_repeat_prefix(s) {
        s = rest.trim_start();
    }
    // Strip leading dimension symbols.
    for prefix in ["SØ", "S⌀", "SR", "CR", "Ø", "⌀", "R", "□"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
            break;
        }
    }
    // Extract the first numeric token (digits with optional decimal '.' or ',').
    let mut num = String::new();
    let mut saw_sep = false;
    let mut decimals: u8 = 0;
    let mut started = false;
    for c in s.chars() {
        if c.is_ascii_digit() {
            started = true;
            num.push(c);
            if saw_sep {
                decimals = decimals.saturating_add(1);
            }
        } else if (c == '.' || c == ',') && !saw_sep {
            started = true;
            saw_sep = true;
            num.push('.');
        } else if started {
            break;
        } else {
            return None;
        }
    }
    if num.is_empty() || num == "." {
        return None;
    }
    let value = num.parse::<f64>().ok().filter(|v| v.is_finite())?;
    Some(ParsedPaper { value, decimals })
}

fn strip_repeat_prefix(s: &str) -> Option<&str> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 {
        return None;
    }
    let after_digits = &s[i..];
    let after_x = after_digits.strip_prefix('X').or_else(|| after_digits.strip_prefix('x')).or_else(|| after_digits.strip_prefix('×'))?;
    if after_x.starts_with(char::is_whitespace) { Some(after_x) } else { None }
}

// ---------------------------------------------------------------------------
// Exact kernel geometry re-measurement
// ---------------------------------------------------------------------------

fn remeasure_kind(
    kind: &DimensionKind,
    basis: &ViewBasis,
    bodies: &BTreeMap<String, KernelBody>,
    hint_text: Option<&str>,
) -> Result<ExactMeasured, String> {
    match kind {
        DimensionKind::Linear { a, b, direction, reading } => {
            let pa = resolve_point(a, bodies)?;
            let pb = resolve_point(b, bodies)?;
            Ok(ExactMeasured::Single(measure_linear(basis, pa, pb, *direction, *reading)?))
        }
        DimensionKind::Length { edge, direction, reading } => {
            let e = resolve_edge(edge, bodies)?;
            let (Some(a), Some(b)) = (e.start, e.end) else {
                return Err(format!("edge '{}' on '{}' has no endpoints", edge.name, edge.body));
            };
            Ok(ExactMeasured::Single(measure_linear(basis, a, b, *direction, *reading)?))
        }
        DimensionKind::Angle { a, b, reading, other_side } => {
            let va = arm_direction(a, bodies)?;
            let vb = arm_direction(b, bodies)?;
            let rad = measure_angle(basis, va, vb, *reading, *other_side)?;
            Ok(ExactMeasured::Single(rad.to_degrees()))
        }
        DimensionKind::Radial { edge, diameter } => {
            let body = body_or_err(&edge.body, bodies)?;
            let e = resolve_edge(edge, bodies)?;
            let r = exact_edge_radius(e, body)?;
            Ok(ExactMeasured::Single(if *diameter { 2.0 * r } else { r }))
        }
        DimensionKind::Chain { points, direction } => {
            if points.len() < 3 {
                return Err("chain requires at least 3 points".to_string());
            }
            let pts: Vec<[f64; 3]> = points.iter().map(|p| resolve_point(p, bodies)).collect::<Result<_, _>>()?;
            let first = pts[0];
            let last = *pts.last().ok_or("chain has no last point")?;
            let line = direction_unit_2d(basis, first, last, *direction)?;
            let mut vals = Vec::with_capacity(pts.len() - 1);
            for w in pts.windows(2) {
                let d = sub3(w[1], w[0]);
                let shown = [dot3(d, basis.x), dot3(d, basis.y)];
                vals.push(dot2(shown, line).abs());
            }
            Ok(ExactMeasured::Members(vals))
        }
        DimensionKind::Baseline { origin, targets, direction } | DimensionKind::Ordinate { origin, targets, direction } => {
            if targets.is_empty() {
                return Err("set has no targets".to_string());
            }
            let po = resolve_point(origin, bodies)?;
            let tpts: Vec<[f64; 3]> = targets.iter().map(|p| resolve_point(p, bodies)).collect::<Result<_, _>>()?;
            let line = from_origin_line_2d(basis, po, &tpts, *direction)?;
            let mut vals = Vec::with_capacity(tpts.len());
            for &tp in &tpts {
                let d = sub3(tp, po);
                let shown = [dot3(d, basis.x), dot3(d, basis.y)];
                vals.push(dot2(shown, line).abs());
            }
            Ok(ExactMeasured::Members(vals))
        }
        DimensionKind::Cylinder { face } => {
            let f = resolve_face(face, bodies)?;
            let cyl = f.cylinder.ok_or_else(|| format!("face '{}' on '{}' is not cylindrical", face.name, face.body))?;
            Ok(ExactMeasured::Single(2.0 * cyl.radius))
        }
        DimensionKind::Sphere { face } => {
            let body = body_or_err(&face.body, bodies)?;
            let f = resolve_face(face, bodies)?;
            let sph = f.sphere.ok_or_else(|| format!("face '{}' on '{}' is not spherical", face.name, face.body))?;
            let total_area: f64 = body
                .faces
                .iter()
                .filter(|other| {
                    other.sphere.is_some_and(|s| {
                        (s.radius - sph.radius).abs() <= 1e-4 * sph.radius.max(1.0) && len3(sub3(s.center, sph.center)) <= 1e-4 * sph.radius.max(1.0)
                    })
                })
                .map(|other| other.area)
                .sum();
            let full_area = 4.0 * PI * sph.radius * sph.radius;
            let is_full = total_area >= 0.98 * full_area || hint_text.is_some_and(|t| t.contains("SØ") || t.contains("S⌀"));
            Ok(ExactMeasured::Single(if is_full { 2.0 * sph.radius } else { sph.radius }))
        }
        DimensionKind::Cone { face } => {
            let f = resolve_face(face, bodies)?;
            let cone = f.cone.ok_or_else(|| format!("face '{}' on '{}' is not conical", face.name, face.body))?;
            Ok(ExactMeasured::Single(2.0 * cone.half_angle_deg))
        }
        DimensionKind::Faces { a, b, direction } => {
            let fa = resolve_face(a, bodies)?;
            let fb = resolve_face(b, bodies)?;
            if fa.cylinder.is_some() || fb.cylinder.is_some() {
                return faces_to_tangents(basis, (a, fa), (b, fb), *direction).map(ExactMeasured::Single);
            }
            let (Some(na), Some(pa)) = (fa.plane_normal, fa.point) else {
                return Err(format!("face '{}' on '{}' is not planar", a.name, a.body));
            };
            let (Some(nb), Some(pb)) = (fb.plane_normal, fb.point) else {
                return Err(format!("face '{}' on '{}' is not planar", b.name, b.body));
            };
            let na_u = norm3(na).ok_or("degenerate face normal")?;
            let nb_u = norm3(nb).ok_or("degenerate face normal")?;
            if dot3(na_u, nb_u).abs() < 1.0 - 1e-4 {
                return Err("faces are not parallel".to_string());
            }
            let gap_vec = scale3(na_u, dot3(sub3(pb, pa), na_u));
            Ok(ExactMeasured::Single(measure_linear(basis, [0.0; 3], gap_vec, *direction, Reading::Projected)?))
        }
        DimensionKind::Silhouettes { a, b, direction } => {
            let fa = resolve_face(&a.face, bodies)?;
            let fb = resolve_face(&b.face, bodies)?;
            let ca = fa.cylinder.ok_or_else(|| format!("face '{}' is not cylindrical", a.face.name))?;
            let cb = fb.cylinder.ok_or_else(|| format!("face '{}' is not cylindrical", b.face.name))?;
            let (pa, pb) = silhouette_points(basis, ca, a.side, cb, b.side)?;
            Ok(ExactMeasured::Single(measure_linear(basis, pa, pb, *direction, Reading::Projected)?))
        }
    }
}

fn body_or_err<'a>(name: &str, bodies: &'a BTreeMap<String, KernelBody>) -> Result<&'a KernelBody, String> {
    bodies.get(name).ok_or_else(|| format!("body '{name}' not found in kernel geometry bundle"))
}

fn resolve_edge<'a>(edge_ref: &ModelEdge, bodies: &'a BTreeMap<String, KernelBody>) -> Result<&'a KernelEdge, String> {
    let body = body_or_err(&edge_ref.body, bodies)?;
    body.edges
        .iter()
        .find(|e| e.name.as_deref() == Some(edge_ref.name.as_str()))
        .ok_or_else(|| format!("edge '{}' not found on body '{}'", edge_ref.name, edge_ref.body))
}

fn resolve_face<'a>(face_ref: &ModelFace, bodies: &'a BTreeMap<String, KernelBody>) -> Result<&'a KernelFace, String> {
    let body = body_or_err(&face_ref.body, bodies)?;
    body.faces
        .iter()
        .find(|f| f.name.as_deref() == Some(face_ref.name.as_str()))
        .ok_or_else(|| format!("face '{}' not found on body '{}'", face_ref.name, face_ref.body))
}

fn resolve_point(pt: &ModelPoint, bodies: &BTreeMap<String, KernelBody>) -> Result<[f64; 3], String> {
    let body = body_or_err(&pt.body, bodies)?;
    if pt.centre {
        let edge_name = pt.edges.first().ok_or("centre point names no circular edge")?;
        let e = body
            .edges
            .iter()
            .find(|e| e.name.as_deref() == Some(edge_name.as_str()))
            .ok_or_else(|| format!("centre edge '{edge_name}' not found on '{}'", pt.body))?;
        return exact_edge_centre(e, body);
    }
    if pt.edges.len() < 2 {
        return Err("corner point requires at least two edge names".to_string());
    }
    let mut resolved = Vec::with_capacity(pt.edges.len());
    for name in &pt.edges {
        let e = body
            .edges
            .iter()
            .find(|e| e.name.as_deref() == Some(name.as_str()))
            .ok_or_else(|| format!("corner edge '{name}' not found on '{}'", pt.body))?;
        resolved.push(e);
    }
    let first_ends: Vec<[f64; 3]> = [resolved[0].start, resolved[0].end].into_iter().flatten().collect();
    let mut matches = Vec::new();
    for cand in first_ends {
        let shared = resolved[1..].iter().all(|e| [e.start, e.end].into_iter().flatten().any(|p| len3(sub3(p, cand)) <= 1e-3));
        if shared {
            matches.push(cand);
        }
    }
    match matches.len() {
        1 => Ok(matches[0]),
        0 => Err(format!("corner edges {:?} on '{}' do not share an endpoint", pt.edges, pt.body)),
        _ => Err(format!("corner edges {:?} on '{}' meet at multiple endpoints (ambiguous)", pt.edges, pt.body)),
    }
}

fn exact_edge_radius(e: &KernelEdge, body: &KernelBody) -> Result<f64, String> {
    // Prefer an exact cylindrical face whose rim carries this edge.
    if let Some((_, r)) = match_cylinder_for_edge(e, body) {
        return Ok(r);
    }
    // Next try 3-point circumcircle when start, mid, end are distinct.
    if let (Some(s), Some(t)) = (e.start, e.end) {
        if len3(sub3(s, t)) > 1e-6
            && let Some((_, r)) = circumcircle_3d(s, e.mid, t)
        {
            return Ok(r);
        }
        // Closed circle (start == end): radius = length / (2*pi).
        if len3(sub3(s, t)) <= 1e-6 && e.length > 0.0 {
            return Ok(e.length / (2.0 * PI));
        }
    }
    Err("could not determine exact circle radius for edge".to_string())
}

fn exact_edge_centre(e: &KernelEdge, body: &KernelBody) -> Result<[f64; 3], String> {
    if let Some((centre, _)) = match_cylinder_for_edge(e, body) {
        return Ok(centre);
    }
    if let (Some(s), Some(t)) = (e.start, e.end) {
        if len3(sub3(s, t)) > 1e-6
            && let Some((centre, _)) = circumcircle_3d(s, e.mid, t)
        {
            return Ok(centre);
        }
        // Closed circle: opposite point across diameter from start is mid -> midpoint of (start, mid)!
        if len3(sub3(s, t)) <= 1e-6 && len3(sub3(s, e.mid)) > 1e-6 {
            return Ok([(s[0] + e.mid[0]) * 0.5, (s[1] + e.mid[1]) * 0.5, (s[2] + e.mid[2]) * 0.5]);
        }
    }
    Err("could not determine exact circle centre for edge".to_string())
}

/// Find a cylindrical face in `body` on which `e` lies as a constant-z circular rim, returning
/// `(rim_centre, radius)`.
fn match_cylinder_for_edge(e: &KernelEdge, body: &KernelBody) -> Option<([f64; 3], f64)> {
    let mut best: Option<(f64, [f64; 3], f64)> = None;
    for f in &body.faces {
        let Some(c) = f.cylinder else {
            continue;
        };
        let Some(axis) = norm3(c.axis) else {
            continue;
        };
        let d_mid = sub3(e.mid, c.origin);
        let t_mid = dot3(d_mid, axis);
        let radial_sq = (dot3(d_mid, d_mid) - t_mid * t_mid).max(0.0);
        let off = (radial_sq.sqrt() - c.radius).abs();
        let tol = 1e-3 * c.radius.max(1.0);
        if off > tol {
            continue;
        }
        let ends_same_plane = [e.start, e.end].into_iter().flatten().all(|p| {
            let dp = sub3(p, c.origin);
            let tp = dot3(dp, axis);
            let r_p = (dot3(dp, dp) - tp * tp).max(0.0).sqrt();
            (tp - t_mid).abs() <= tol && (r_p - c.radius).abs() <= tol
        });
        if !ends_same_plane {
            continue;
        }
        let centre = add3(c.origin, scale3(axis, t_mid));
        if best.is_none_or(|(prev_off, _, _)| off < prev_off) {
            best = Some((off, centre, c.radius));
        }
    }
    best.map(|(_, centre, r)| (centre, r))
}

fn circumcircle_3d(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> Option<([f64; 3], f64)> {
    let ab = sub3(b, a);
    let ac = sub3(c, a);
    let ab_x_ac = cross3(ab, ac);
    let denom = 2.0 * dot3(ab_x_ac, ab_x_ac);
    if denom <= 1e-18 {
        return None;
    }
    let ab2 = dot3(ab, ab);
    let ac2 = dot3(ac, ac);
    let term1 = scale3(cross3(ab_x_ac, ab), ac2);
    let term2 = scale3(cross3(ac, ab_x_ac), ab2);
    let offset = scale3(add3(term1, term2), 1.0 / denom);
    let centre = add3(a, offset);
    let radius = len3(offset);
    if radius.is_finite() && radius > 0.0 { Some((centre, radius)) } else { None }
}

fn measure_linear(basis: &ViewBasis, a: [f64; 3], b: [f64; 3], dir: LinearDirection, reading: Reading) -> Result<f64, String> {
    let d = sub3(b, a);
    let shown = [dot3(d, basis.x), dot3(d, basis.y)];
    match (dir, reading) {
        (LinearDirection::Aligned, Reading::True) => Ok(len3(d)),
        (_, Reading::True) => Err("true reading only applies to aligned linear dimensions".to_string()),
        (LinearDirection::Horizontal, Reading::Projected) => Ok(shown[0].abs()),
        (LinearDirection::Vertical, Reading::Projected) => Ok(shown[1].abs()),
        (LinearDirection::Aligned, Reading::Projected) => Ok(shown[0].hypot(shown[1])),
        (LinearDirection::Along(v), Reading::Projected) => {
            let l = v[0].hypot(v[1]);
            if l <= 1e-12 {
                return Err("zero along direction".to_string());
            }
            Ok((shown[0] * (v[0] / l) + shown[1] * (v[1] / l)).abs())
        }
    }
}

fn direction_unit_2d(basis: &ViewBasis, first: [f64; 3], last: [f64; 3], dir: LinearDirection) -> Result<[f64; 2], String> {
    match dir {
        LinearDirection::Horizontal => Ok([1.0, 0.0]),
        LinearDirection::Vertical => Ok([0.0, 1.0]),
        LinearDirection::Along(v) => {
            let l = v[0].hypot(v[1]);
            if l <= 1e-12 { Err("zero along direction".to_string()) } else { Ok([v[0] / l, v[1] / l]) }
        }
        LinearDirection::Aligned => {
            let d = sub3(last, first);
            let s = [dot3(d, basis.x), dot3(d, basis.y)];
            let l = s[0].hypot(s[1]);
            if l <= 1e-12 { Err("degenerate aligned direction".to_string()) } else { Ok([s[0] / l, s[1] / l]) }
        }
    }
}

fn from_origin_line_2d(basis: &ViewBasis, origin: [f64; 3], targets: &[[f64; 3]], dir: LinearDirection) -> Result<[f64; 2], String> {
    let last = *targets.last().ok_or("no targets")?;
    direction_unit_2d(basis, origin, last, dir)
}

/// An angle's line's unit direction: its edge's, or its cylinder's or cone's axis.
fn arm_direction(arm: &AngleArm, bodies: &BTreeMap<String, KernelBody>) -> Result<[f64; 3], String> {
    match arm {
        AngleArm::Edge(edge) => edge_direction(resolve_edge(edge, bodies)?),
        AngleArm::Axis { axis: face } => {
            let f = resolve_face(face, bodies)?;
            let axis = f.cylinder.map(|cyl| cyl.axis).or_else(|| f.cone.and_then(|cone| cone.axis));
            let axis = axis.ok_or_else(|| format!("face '{}' on '{}' has no cylinder or cone axis in the bundle", face.name, face.body))?;
            norm3(axis).ok_or_else(|| "degenerate axis".to_string())
        }
    }
}

fn edge_direction(e: &KernelEdge) -> Result<[f64; 3], String> {
    let (Some(s), Some(t)) = (e.start, e.end) else {
        return Err("edge has no endpoints".to_string());
    };
    norm3(sub3(t, s)).ok_or_else(|| "degenerate zero-length edge".to_string())
}

fn measure_angle(basis: &ViewBasis, va: [f64; 3], vb: [f64; 3], reading: Reading, other_side: bool) -> Result<f64, String> {
    let cos_val = match reading {
        Reading::True => dot3(va, vb).abs().clamp(0.0, 1.0),
        Reading::Projected => {
            let pa = [dot3(va, basis.x), dot3(va, basis.y)];
            let pb = [dot3(vb, basis.x), dot3(vb, basis.y)];
            let la = pa[0].hypot(pa[1]);
            let lb = pb[0].hypot(pb[1]);
            if la <= 1e-12 || lb <= 1e-12 {
                return Err("edge is perpendicular to view plane".to_string());
            }
            ((pa[0] * pb[0] + pa[1] * pb[1]) / (la * lb)).abs().clamp(0.0, 1.0)
        }
    };
    let acute = cos_val.acos();
    Ok(if other_side { PI - acute } else { acute })
}

/// A `faces` dimension where a face is a cylinder: the distance along the measured direction
/// (aligned: a flat face's normal) between a flat face's plane and each cylinder's tangent square to
/// it on the side away from the other face.
fn faces_to_tangents(
    basis: &ViewBasis,
    a: (&ModelFace, &KernelFace),
    b: (&ModelFace, &KernelFace),
    direction: LinearDirection,
) -> Result<f64, String> {
    let planar = |f: &KernelFace| f.plane_normal.zip(f.point).filter(|_| f.cylinder.is_none());
    let along = match direction {
        LinearDirection::Horizontal => basis.x,
        LinearDirection::Vertical => basis.y,
        LinearDirection::Along(v) => add3(scale3(basis.x, v[0]), scale3(basis.y, v[1])),
        LinearDirection::Aligned => planar(a.1).or_else(|| planar(b.1)).map(|(n, _)| n).ok_or("two cylinders measured aligned")?,
    };
    let along = norm3(along).ok_or("degenerate direction")?;
    let anchor = |(r, f): (&ModelFace, &KernelFace)| match (planar(f), f.cylinder) {
        (Some((_, p)), _) => Ok(p),
        (None, Some(c)) => Ok(c.origin),
        _ => Err(format!("face '{}' on '{}' is neither planar nor cylindrical", r.name, r.body)),
    };
    let bound = |(r, f): (&ModelFace, &KernelFace), other: [f64; 3]| -> Result<f64, String> {
        match (planar(f), f.cylinder) {
            (Some((_, p)), _) => Ok(dot3(p, along)),
            (None, Some(c)) => {
                let axis = norm3(c.axis).ok_or("degenerate cylinder axis")?;
                if dot3(axis, along).abs() > 1e-9 {
                    return Err(format!("face '{}': cylinder axis not square to the direction", r.name));
                }
                let centre = dot3(c.origin, along);
                Ok(if dot3(other, along) > centre { centre - c.radius } else { centre + c.radius })
            }
            _ => Err(format!("face '{}' on '{}' is neither planar nor cylindrical", r.name, r.body)),
        }
    };
    Ok((bound(b, anchor(a)?)? - bound(a, anchor(b)?)?).abs())
}

fn silhouette_points(
    basis: &ViewBasis,
    ca: KernelCylinder,
    side_a: SilhouetteSide,
    cb: KernelCylinder,
    side_b: SilhouetteSide,
) -> Result<([f64; 3], [f64; 3]), String> {
    let a_axis = norm3(ca.axis).ok_or("degenerate cylinder A axis")?;
    let b_axis = norm3(cb.axis).ok_or("degenerate cylinder B axis")?;
    // Perpendicular to cylinder axis in view plane: view_dir x axis.
    let perp_a = norm3(cross3(basis.direction, a_axis)).ok_or("cylinder A seen end-on")?;
    let perp_b = norm3(cross3(basis.direction, b_axis)).ok_or("cylinder B seen end-on")?;
    let ab = sub3(cb.origin, ca.origin);
    let dir_a = if dot3(perp_a, ab) >= 0.0 { perp_a } else { scale3(perp_a, -1.0) };
    let dir_b = if dot3(perp_b, ab) >= 0.0 { scale3(perp_b, -1.0) } else { perp_b };
    let pa = match side_a {
        SilhouetteSide::Near => add3(ca.origin, scale3(dir_a, ca.radius)),
        SilhouetteSide::Far => add3(ca.origin, scale3(dir_a, -ca.radius)),
    };
    let pb = match side_b {
        SilhouetteSide::Near => add3(cb.origin, scale3(dir_b, cb.radius)),
        SilhouetteSide::Far => add3(cb.origin, scale3(dir_b, -cb.radius)),
    };
    Ok((pa, pb))
}

fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale3(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn dot2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn len3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

fn norm3(a: [f64; 3]) -> Option<[f64; 3]> {
    let l = len3(a);
    if l.is_finite() && l > 1e-12 { Some(scale3(a, 1.0 / l)) } else { None }
}

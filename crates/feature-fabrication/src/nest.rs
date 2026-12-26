//! Pure-Rust 2D sheet nesting (Bottom-Left-Fill with exact polygon clearance).
//!
//! Places copies of 2D part outer contours onto one or more rectangular sheets while respecting
//! sheet `margin` and part-to-part `spacing` (kerf / minimum gap), trying every allowed rotation
//! angle per part. Uses exact segment intersection, point-in-polygon, and edge-to-edge distance
//! checks so concave parts (such as L-brackets) pack tighter than their bounding boxes.

use crate::{Refused, Result};

const OP: &str = "nest";
const EPS: f64 = 1e-9;

/// Role assigned to a part geometry layer (mirrors Solid Edge / CypCut DXF import roles).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerRole {
    /// Cutting geometry: largest closed outer contour bounds nesting; inner contours stay attached
    /// and export on `CUT`.
    Cut,
    /// Attached non-cutting geometry (bend lines, etch, mark, text): ignored for collision bounds
    /// but rotates and translates rigidly with its parent part.
    Attach,
    /// Ignored layers (dimensions, title blocks, construction lines, `DEFPOINTS`).
    Ignore,
}

impl LayerRole {
    /// Parses a role name (`cut`, `attach`, `mark`, `etch`, `ignore`).
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "cut" | "outline" => Some(Self::Cut),
            "attach" | "mark" | "etch" | "bend" => Some(Self::Attach),
            "ignore" | "skip" | "none" => Some(Self::Ignore),
            _ => None,
        }
    }

    /// Canonical lowercase label.
    pub fn name(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Attach => "attach",
            Self::Ignore => "ignore",
        }
    }
}

/// Suggests a [`LayerRole`] from a DXF layer name using common sheet-metal/CAD conventions.
pub fn infer_layer_role(layer: &str) -> LayerRole {
    let up = layer.trim().to_ascii_uppercase();
    if ["DEFPOINTS", "DIM", "TITLE", "BORDER", "FRAME", "CONSTRUCT", "HIDDEN", "NOTE", "TEXT_INFO", "ANNOTATION"].iter().any(|k| up.contains(k)) {
        return LayerRole::Ignore;
    }
    if ["BEND", "ETCH", "MARK", "ENGRAVE", "SCRIBE", "ROLL", "FORM", "CENTER", "CENTRE", "AXIS", "TEXT", "HARDWARE"].iter().any(|k| up.contains(k)) {
        return LayerRole::Attach;
    }
    LayerRole::Cut
}

/// A polyline attached to a part (inner cut-out hole, bend line, etch, or mark) that moves and
/// rotates with its parent part's outer contour.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachedPath {
    pub layer: String,
    pub role: LayerRole,
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
}

/// A rectangular raw sheet to nest parts onto (millimetres).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetSpec {
    pub width: f64,
    pub height: f64,
    /// Border kept clear along the left and right edges (along sheet width / X).
    pub margin_x: f64,
    /// Border kept clear along the bottom and top edges (along sheet height / length / Y).
    pub margin_y: f64,
    /// Minimum gap kept between any two placed parts (e.g. laser/plasma kerf + bridge).
    pub spacing: f64,
    /// Optional cap on how many sheets may be opened. `None` opens as many as needed.
    pub max_sheets: Option<usize>,
}

impl SheetSpec {
    /// Checks that the sheet dimensions leave a usable positive area.
    pub fn validate(&self) -> Result<()> {
        if !self.width.is_finite() || !self.height.is_finite() || self.width <= 0.0 || self.height <= 0.0 {
            return Err(Refused::invalid(OP, "sheet width and height must be positive finite numbers"));
        }
        if !self.margin_x.is_finite() || self.margin_x < 0.0 || !self.margin_y.is_finite() || self.margin_y < 0.0 {
            return Err(Refused::invalid(OP, "sheet margins must be non-negative finite numbers"));
        }
        if !self.spacing.is_finite() || self.spacing < 0.0 {
            return Err(Refused::invalid(OP, "part spacing must be a non-negative finite number"));
        }
        if self.width - 2.0 * self.margin_x <= 0.0 || self.height - 2.0 * self.margin_y <= 0.0 {
            return Err(Refused::invalid(OP, "sheet margins leave no usable area"));
        }
        if self.max_sheets == Some(0) {
            return Err(Refused::invalid(OP, "max_sheets must be at least 1 when set"));
        }
        Ok(())
    }

    /// Total sheet area (mm²).
    pub fn area(&self) -> f64 {
        self.width * self.height
    }
}

/// One part type to nest.
#[derive(Clone, Debug, PartialEq)]
pub struct NestPart {
    pub id: String,
    /// Closed outer contour vertices in millimetres (implicit closing edge from last to first).
    pub contour: Vec<[f64; 2]>,
    /// True when `contour` is a conservative bounding-box collision envelope synthesized for an
    /// unclosed DXF part (so exporters and cut-length/pierce estimates must skip `contour`).
    pub outer_is_envelope: bool,
    /// Number of copies to place.
    pub quantity: usize,
    /// Allowed rotation angles in degrees. Empty defaults to `[0.0]`.
    pub rotations_deg: Vec<f64>,
    /// Inner cut-outs, bend lines, etch marks, and other attached polylines in the same frame as
    /// `contour` that translate and rotate with each placed copy.
    pub attached: Vec<AttachedPath>,
}

/// A placed copy of a part on a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub sheet_index: usize,
    pub part_id: String,
    pub copy_index: usize,
    /// Sheet-space offset `[x, y]` added after rotating the part's original contour around `[0, 0]`
    /// and shifting its rotated bounding-box min corner to `[0, 0]`.
    pub position: [f64; 2],
    pub rotation_deg: f64,
    /// Placed polygon vertices in sheet coordinates (ready for preview rendering or DXF export).
    pub contour: Vec<[f64; 2]>,
    /// True when `contour` is a collision-only envelope (not a real cutting path).
    pub outer_is_envelope: bool,
    /// Attached geometry (holes, bend lines, etch marks) transformed into sheet coordinates.
    pub attached: Vec<AttachedPath>,
}

/// All placements on a single sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetResult {
    pub index: usize,
    pub placements: Vec<Placement>,
    pub used_area: f64,
    /// `used_area / sheet.area() * 100.0`.
    pub utilization_pct: f64,
}

/// Total polyline length in millimetres (adds closing segment `last -> first` when `closed`).
pub fn polyline_length_mm(pts: &[[f64; 2]], closed: bool) -> f64 {
    if pts.len() < 2 {
        return 0.0;
    }
    let mut len = 0.0;
    for w in pts.windows(2) {
        let dx = w[1][0] - w[0][0];
        let dy = w[1][1] - w[0][1];
        len += (dx * dx + dy * dy).sqrt();
    }
    if closed
        && pts.len() >= 3
        && let (Some(first), Some(last)) = (pts.first(), pts.last())
    {
        let dx = first[0] - last[0];
        let dy = first[1] - last[1];
        len += (dx * dx + dy * dy).sqrt();
    }
    len
}

/// Automatically picks good candidate rotation angles (degrees) for a contour.
///
/// - Circular parts return `[0.0]` because rotation cannot improve packing.
/// - Axis-aligned rectangles return `[0.0, 90.0]` because 180°/270° are identical.
/// - General polygons with modest vertex counts (`<= 24`) try 15° steps for tighter nesting.
/// - High-resolution curved non-circular contours try 45° steps to stay responsive.
pub fn auto_rotations_for(contour: &[[f64; 2]]) -> Vec<f64> {
    let n = contour.len();
    if n < 3 {
        return vec![0.0];
    }
    // Check approximate circularity: require >= 8 vertices, square aspect ratio, uniform radius,
    // AND area matching a disk so chamfered/filleted rectangles are NEVER mistaken for circles.
    if n >= 8
        && let Some(b) = Bounds::of(contour)
    {
        let (bw, bh) = (b.width(), b.height());
        let max_dim = bw.max(bh);
        let is_square = max_dim > EPS && (bw - bh).abs() / max_dim < 0.02;
        if is_square {
            let (mut sx, mut sy) = (0.0, 0.0);
            for p in contour {
                sx += p[0];
                sy += p[1];
            }
            let cx = sx / (n as f64);
            let cy = sy / (n as f64);
            let radii: Vec<f64> = contour.iter().map(|p| ((p[0] - cx).powi(2) + (p[1] - cy).powi(2)).sqrt()).collect();
            let mean_r = radii.iter().sum::<f64>() / (n as f64);
            let expected_area = std::f64::consts::PI * mean_r * mean_r;
            let actual_area = polygon_area(contour).abs();
            let area_matches = expected_area > EPS && (actual_area - expected_area).abs() / expected_area < 0.05;
            if mean_r > EPS && area_matches && radii.iter().all(|r| (r - mean_r).abs() / mean_r < 0.015) {
                return vec![0.0];
            }
        }
    }
    // Check axis-aligned rectangle (4 vertices, each edge horizontal or vertical).
    if n == 4 {
        let axis_aligned = (0..4).all(|i| {
            let (Some(&a), Some(&b)) = (contour.get(i), contour.get((i + 1) % 4)) else { return false };
            (a[0] - b[0]).abs() <= 1e-4 || (a[1] - b[1]).abs() <= 1e-4
        });
        if axis_aligned {
            return vec![0.0, 90.0];
        }
    }
    if n <= 24 { (0..24).map(|k| f64::from(k) * 15.0).collect() } else { vec![0.0, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0] }
}

/// Loads an ASCII DXF file's `LWPOLYLINE`, `LINE`, `CIRCLE`, and `ARC` entities from disk into a
/// [`NestPart`]. Engine commands should read through `solidcraft_io::vfs` and call
/// [`parse_dxf_part`] instead.
pub fn load_dxf_part(
    path: &str,
    id: String,
    quantity: usize,
    rotations_deg: &[f64],
    overrides: &std::collections::BTreeMap<String, LayerRole>,
) -> std::result::Result<NestPart, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("could not read DXF `{path}`: {e}"))?;
    parse_dxf_part(&text, path, id, quantity, rotations_deg, overrides)
}

/// Parses ASCII DXF text (honouring `$INSUNITS` conversion to millimetres) into a [`NestPart`],
/// applying optional per-layer role overrides (uppercase keys) and falling back to
/// [`infer_layer_role`].
pub fn parse_dxf_part(
    text: &str,
    source_name: &str,
    id: String,
    quantity: usize,
    rotations_deg: &[f64],
    overrides: &std::collections::BTreeMap<String, LayerRole>,
) -> std::result::Result<NestPart, String> {
    let mut pairs: Vec<(i32, String)> = Vec::new();
    let mut lines = text.lines();
    while let (Some(code_s), Some(val)) = (lines.next(), lines.next()) {
        if let Ok(code) = code_s.trim().parse::<i32>() {
            pairs.push((code, val.trim().to_string()));
        }
    }

    // Detect DXF `$INSUNITS` header variable and scale coordinates into millimetres.
    let mut unit_scale = 1.0_f64;
    for w in pairs.windows(2) {
        if w[0].0 == 9 && w[0].1.eq_ignore_ascii_case("$INSUNITS") && w[1].0 == 70 {
            unit_scale = match w[1].1.parse::<i32>().unwrap_or(4) {
                1 => 25.4,   // inches
                2 => 304.8,  // feet
                5 => 10.0,   // centimetres
                6 => 1000.0, // metres
                _ => 1.0,    // millimetres / unitless
            };
            break;
        }
    }

    let role_for = |layer: &str| overrides.get(&layer.to_ascii_uppercase()).copied().unwrap_or_else(|| infer_layer_role(layer));
    let within_tol = |a: [f64; 2], b: [f64; 2], tol: f64| {
        let dx = a[0] - b[0];
        let dy = a[1] - b[1];
        dx * dx + dy * dy <= tol * tol
    };

    let mut cut_loops: Vec<(String, Vec<[f64; 2]>)> = Vec::new();
    let mut attached: Vec<AttachedPath> = Vec::new();
    let mut open_cut_segs: Vec<(String, Vec<[f64; 2]>)> = Vec::new();

    let mut i = 0;
    while i < pairs.len() {
        let Some((0, kind)) = pairs.get(i) else {
            i += 1;
            continue;
        };
        if kind == "LWPOLYLINE" {
            let mut layer = "0".to_string();
            let mut closed = false;
            let mut pts: Vec<[f64; 2]> = Vec::new();
            let mut cur_x: Option<f64> = None;
            i += 1;
            while i < pairs.len() {
                let Some((code, val)) = pairs.get(i) else { break };
                if *code == 0 {
                    break;
                }
                match *code {
                    8 => layer = val.clone(),
                    70 => closed = val.parse::<i32>().ok().is_some_and(|f| (f & 1) != 0),
                    10 => cur_x = val.parse::<f64>().ok(),
                    20 => {
                        if let (Some(x), Ok(y)) = (cur_x.take(), val.parse::<f64>()) {
                            pts.push([x, y]);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            let role = role_for(&layer);
            if role == LayerRole::Ignore || pts.len() < 2 {
                continue;
            }
            // Treat polylines whose first and last vertex coincide as closed even if flag 70 is 0.
            let is_closed = closed || (pts.len() >= 3 && pts.first().zip(pts.last()).is_some_and(|(&a, &b)| within_tol(a, b, 0.05)));
            if role == LayerRole::Cut && is_closed && pts.len() >= 3 {
                if pts.first().zip(pts.last()).is_some_and(|(&a, &b)| within_tol(a, b, 1e-4)) {
                    pts.pop();
                }
                if pts.len() >= 3 {
                    cut_loops.push((layer, pts));
                }
            } else if role == LayerRole::Cut {
                open_cut_segs.push((layer, pts));
            } else {
                attached.push(AttachedPath { layer, role, points: pts, closed: is_closed });
            }
        } else if kind == "CIRCLE" {
            let (mut layer, mut cx, mut cy, mut r) = ("0".to_string(), 0.0, 0.0, 0.0);
            i += 1;
            while i < pairs.len() {
                let Some((code, val)) = pairs.get(i) else { break };
                if *code == 0 {
                    break;
                }
                match *code {
                    8 => layer = val.clone(),
                    10 => cx = val.parse::<f64>().unwrap_or(0.0),
                    20 => cy = val.parse::<f64>().unwrap_or(0.0),
                    40 => r = val.parse::<f64>().unwrap_or(0.0),
                    _ => {}
                }
                i += 1;
            }
            let role = role_for(&layer);
            if role == LayerRole::Ignore || r <= 0.0 {
                continue;
            }
            let steps = 32;
            let pts: Vec<[f64; 2]> = (0..steps)
                .map(|k| {
                    let a = std::f64::consts::TAU * (f64::from(k) / f64::from(steps));
                    [cx + r * a.cos(), cy + r * a.sin()]
                })
                .collect();
            if role == LayerRole::Cut {
                cut_loops.push((layer, pts));
            } else {
                attached.push(AttachedPath { layer, role, points: pts, closed: true });
            }
        } else if kind == "LINE" {
            let (mut layer, mut x0, mut y0, mut x1, mut y1) = ("0".to_string(), 0.0, 0.0, 0.0, 0.0);
            i += 1;
            while i < pairs.len() {
                let Some((code, val)) = pairs.get(i) else { break };
                if *code == 0 {
                    break;
                }
                match *code {
                    8 => layer = val.clone(),
                    10 => x0 = val.parse::<f64>().unwrap_or(0.0),
                    20 => y0 = val.parse::<f64>().unwrap_or(0.0),
                    11 => x1 = val.parse::<f64>().unwrap_or(0.0),
                    21 => y1 = val.parse::<f64>().unwrap_or(0.0),
                    _ => {}
                }
                i += 1;
            }
            let role = role_for(&layer);
            if role == LayerRole::Ignore {
                continue;
            }
            if role == LayerRole::Cut {
                open_cut_segs.push((layer, vec![[x0, y0], [x1, y1]]));
            } else {
                attached.push(AttachedPath { layer, role, points: vec![[x0, y0], [x1, y1]], closed: false });
            }
        } else if kind == "ARC" {
            let (mut layer, mut cx, mut cy, mut r, mut a0, mut a1) = ("0".to_string(), 0.0, 0.0, 0.0, 0.0, 0.0);
            i += 1;
            while i < pairs.len() {
                let Some((code, val)) = pairs.get(i) else { break };
                if *code == 0 {
                    break;
                }
                match *code {
                    8 => layer = val.clone(),
                    10 => cx = val.parse::<f64>().unwrap_or(0.0),
                    20 => cy = val.parse::<f64>().unwrap_or(0.0),
                    40 => r = val.parse::<f64>().unwrap_or(0.0),
                    50 => a0 = val.parse::<f64>().unwrap_or(0.0),
                    51 => a1 = val.parse::<f64>().unwrap_or(0.0),
                    _ => {}
                }
                i += 1;
            }
            let role = role_for(&layer);
            if role == LayerRole::Ignore || r <= 0.0 {
                continue;
            }
            let mut sweep = a1 - a0;
            if sweep <= 0.0 {
                sweep += 360.0;
            }
            let steps = ((sweep / 15.0).ceil() as usize).clamp(4, 32);
            let pts: Vec<[f64; 2]> = (0..=steps)
                .map(|k| {
                    let ang = (a0 + sweep * (k as f64 / steps as f64)).to_radians();
                    [cx + r * ang.cos(), cy + r * ang.sin()]
                })
                .collect();
            if role == LayerRole::Cut {
                open_cut_segs.push((layer, pts));
            } else {
                attached.push(AttachedPath { layer, role, points: pts, closed: false });
            }
        } else {
            i += 1;
        }
    }

    // Chain open CUT segments (LINE + ARC + open LWPOLYLINE) into closed loops so Inventor/SolidWorks
    // DXF exports pack by their true outer contour instead of overlapping loose arcs.
    if !open_cut_segs.is_empty() {
        let tol = 0.25_f64;
        let mut remaining = open_cut_segs;
        while let Some((layer, mut chain)) = remaining.pop() {
            loop {
                let Some(&end) = chain.last() else { break };
                let Some(&start) = chain.first() else { break };
                if chain.len() >= 3 && within_tol(end, start, tol) {
                    break;
                }
                let mut found: Option<(usize, bool)> = None;
                for (idx, (_, seg)) in remaining.iter().enumerate() {
                    if let Some(&s0) = seg.first()
                        && within_tol(end, s0, tol)
                    {
                        found = Some((idx, false));
                        break;
                    }
                    if let Some(&s1) = seg.last()
                        && within_tol(end, s1, tol)
                    {
                        found = Some((idx, true));
                        break;
                    }
                }
                let Some((idx, reverse)) = found else { break };
                let (_, mut seg) = remaining.swap_remove(idx);
                if reverse {
                    seg.reverse();
                }
                chain.extend(seg.into_iter().skip(1));
            }
            let closed = chain.len() >= 3 && chain.first().zip(chain.last()).is_some_and(|(&a, &b)| within_tol(a, b, tol));
            if closed {
                chain.pop();
                if chain.len() >= 3 {
                    cut_loops.push((layer, chain));
                }
            } else if chain.len() >= 2 {
                attached.push(AttachedPath { layer, role: LayerRole::Cut, points: chain, closed: false });
            }
        }
    }

    // Gather overall bounding box across ALL CUT geometry (closed loops + open CUT segments) so a
    // tiny closed bolt hole can never be mistaken for the outer boundary of an unclosed part.
    let mut all_min_x = f64::INFINITY;
    let mut all_min_y = f64::INFINITY;
    let mut all_max_x = f64::NEG_INFINITY;
    let mut all_max_y = f64::NEG_INFINITY;
    for (_, pts) in &cut_loops {
        for p in pts {
            all_min_x = all_min_x.min(p[0]);
            all_min_y = all_min_y.min(p[1]);
            all_max_x = all_max_x.max(p[0]);
            all_max_y = all_max_y.max(p[1]);
        }
    }
    for a in attached.iter().filter(|a| a.role == LayerRole::Cut) {
        for p in &a.points {
            all_min_x = all_min_x.min(p[0]);
            all_min_y = all_min_y.min(p[1]);
            all_max_x = all_max_x.max(p[0]);
            all_max_y = all_max_y.max(p[1]);
        }
    }

    if !all_min_x.is_finite() || all_max_x <= all_min_x || all_max_y <= all_min_y {
        return Err(format!("DXF `{source_name}` has no usable cut geometry"));
    }

    let mut best_idx = 0;
    let mut best_area = -1.0_f64;
    for (idx, (_, pts)) in cut_loops.iter().enumerate() {
        let area = polygon_area(pts).abs();
        if area > best_area {
            best_area = area;
            best_idx = idx;
        }
    }

    // Verify that the largest closed loop actually encloses all other CUT geometry.
    let best_encloses_all = !cut_loops.is_empty()
        && cut_loops.get(best_idx).is_some_and(|(_, pts)| {
            let Some(b) = Bounds::of(pts) else { return false };
            b.min_x <= all_min_x + 0.5 && b.max_x >= all_max_x - 0.5 && b.min_y <= all_min_y + 0.5 && b.max_y >= all_max_y - 0.5
        });

    let mut contour = Vec::new();
    let outer_is_envelope;
    if best_encloses_all {
        outer_is_envelope = false;
        for (idx, (layer, pts)) in cut_loops.into_iter().enumerate() {
            if idx == best_idx {
                contour = pts;
            } else {
                attached.push(AttachedPath { layer, role: LayerRole::Cut, points: pts, closed: true });
            }
        }
    } else {
        // Fallback: safe outer bounding box enclosing every CUT loop, line, and arc.
        // Marked as an envelope so exporters and cut-length/pierce estimates never treat it as a cut.
        outer_is_envelope = true;
        contour = vec![[all_min_x, all_min_y], [all_max_x, all_min_y], [all_max_x, all_max_y], [all_min_x, all_max_y]];
        for (layer, pts) in cut_loops {
            attached.push(AttachedPath { layer, role: LayerRole::Cut, points: pts, closed: true });
        }
    }

    if (unit_scale - 1.0).abs() > EPS {
        for p in &mut contour {
            p[0] *= unit_scale;
            p[1] *= unit_scale;
        }
        for a in &mut attached {
            for p in &mut a.points {
                p[0] *= unit_scale;
                p[1] *= unit_scale;
            }
        }
    }
    Ok(NestPart { id, contour, outer_is_envelope, quantity, rotations_deg: rotations_deg.to_vec(), attached })
}

/// A single unplaced copy together with the reason it could not be nested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnplacedPart {
    pub id: String,
    pub reason: String,
}

/// Output of [`nest_parts`].
#[derive(Clone, Debug, PartialEq)]
pub struct NestResult {
    pub sheets: Vec<SheetResult>,
    /// Part ids that could not fit.
    pub unplaced: Vec<String>,
    /// Detailed reason for each unplaced copy.
    pub unplaced_reasons: Vec<UnplacedPart>,
    pub total_utilization_pct: f64,
}

impl Placement {
    /// Outer contour cutting length in millimetres (`0.0` when `contour` is a collision envelope).
    pub fn outer_cut_length_mm(&self) -> f64 {
        if self.outer_is_envelope { 0.0 } else { polyline_length_mm(&self.contour, true) }
    }

    /// Total length of all attached `LayerRole::Cut` paths (holes, slots, open cuts) in mm.
    pub fn inner_cut_length_mm(&self) -> f64 {
        self.attached.iter().filter(|a| a.role == LayerRole::Cut).map(|a| polyline_length_mm(&a.points, a.closed)).sum()
    }

    /// Total cutting length (`outer + inner`) in millimetres.
    pub fn cut_length_mm(&self) -> f64 {
        self.outer_cut_length_mm() + self.inner_cut_length_mm()
    }
}

impl SheetResult {
    /// Total cutting length of all placements on this sheet in millimetres.
    pub fn cut_length_mm(&self) -> f64 {
        self.placements.iter().map(Placement::cut_length_mm).sum()
    }

    /// Total laser/plasma pierce points on this sheet (real outer contours + attached CUT paths).
    pub fn pierce_count(&self) -> usize {
        self.placements.iter().map(|pl| usize::from(!pl.outer_is_envelope) + pl.attached.iter().filter(|a| a.role == LayerRole::Cut).count()).sum()
    }
}

impl NestResult {
    /// Total cutting length across all nested sheets in millimetres.
    pub fn total_cut_length_mm(&self) -> f64 {
        self.sheets.iter().map(SheetResult::cut_length_mm).sum()
    }

    /// Total laser/plasma pierce points across all nested sheets.
    pub fn total_pierce_count(&self) -> usize {
        self.sheets.iter().map(SheetResult::pierce_count).sum()
    }
}

#[derive(Clone, Debug)]
struct Bounds {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

impl Bounds {
    fn of(pts: &[[f64; 2]]) -> Option<Self> {
        let first = *pts.first()?;
        let mut b = Self { min_x: first[0], min_y: first[1], max_x: first[0], max_y: first[1] };
        for p in pts.iter().skip(1) {
            b.min_x = b.min_x.min(p[0]);
            b.min_y = b.min_y.min(p[1]);
            b.max_x = b.max_x.max(p[0]);
            b.max_y = b.max_y.max(p[1]);
        }
        Some(b)
    }

    fn width(&self) -> f64 {
        self.max_x - self.min_x
    }

    fn height(&self) -> f64 {
        self.max_y - self.min_y
    }

    fn overlaps_with_gap(&self, other: &Self, gap: f64) -> bool {
        !(self.max_x + gap <= other.min_x - EPS
            || other.max_x + gap <= self.min_x - EPS
            || self.max_y + gap <= other.min_y - EPS
            || other.max_y + gap <= self.min_y - EPS)
    }
}

#[derive(Clone, Debug)]
struct Oriented {
    rotation_deg: f64,
    /// Shift applied after rotating original coordinates around `[0, 0]` so bbox min sits at `[0, 0]`.
    origin_shift: [f64; 2],
    /// Vertices shifted so their bounding-box min corner sits at `[0, 0]`.
    pts: Vec<[f64; 2]>,
    width: f64,
    height: f64,
}

#[derive(Clone, Debug)]
struct PreparedPart {
    id: String,
    area: f64,
    bbox_w: f64,
    bbox_h: f64,
    outer_is_envelope: bool,
    orientations: Vec<Oriented>,
    attached: Vec<AttachedPath>,
    quantity: usize,
}

fn transform_attached(attached: &[AttachedPath], ori: &Oriented, pos: [f64; 2]) -> Vec<AttachedPath> {
    let rad = ori.rotation_deg.to_radians();
    let (sin, cos) = rad.sin_cos();
    attached
        .iter()
        .filter(|a| a.role != LayerRole::Ignore)
        .map(|a| AttachedPath {
            layer: a.layer.clone(),
            role: a.role,
            closed: a.closed,
            points: a
                .points
                .iter()
                .map(|p| {
                    let rx = p[0] * cos - p[1] * sin;
                    let ry = p[0] * sin + p[1] * cos;
                    [rx - ori.origin_shift[0] + pos[0], ry - ori.origin_shift[1] + pos[1]]
                })
                .collect(),
        })
        .collect()
}

struct PlacedPoly {
    pts: Vec<[f64; 2]>,
    bounds: Bounds,
}

/// Nests `parts` onto one or more sheets described by `sheet` using Bottom-Left-Fill with exact
/// polygon clearance checking.
pub fn nest_parts(sheet: &SheetSpec, parts: &[NestPart]) -> Result<NestResult> {
    nest_parts_with_progress(sheet, parts, |_, _| true)
}

/// Nests `parts` while calling `on_progress(placed_or_skipped, total_copies)` after each copy.
/// Returning `false` from `on_progress` stops early and returns the partial result built so far.
pub fn nest_parts_with_progress(sheet: &SheetSpec, parts: &[NestPart], mut on_progress: impl FnMut(usize, usize) -> bool) -> Result<NestResult> {
    nest_parts_live(sheet, parts, |done, total, _| on_progress(done, total))
}

/// Nests `parts` while streaming `(placed_or_skipped, total_copies, partial_sheets)` after each
/// copy so UIs can render parts appearing on the sheets in real time. Returning `false` stops
/// early and returns the partial result built so far.
pub fn nest_parts_live(sheet: &SheetSpec, parts: &[NestPart], mut on_step: impl FnMut(usize, usize, &[SheetResult]) -> bool) -> Result<NestResult> {
    sheet.validate()?;
    let usable_w = sheet.width - 2.0 * sheet.margin_x;
    let usable_h = sheet.height - 2.0 * sheet.margin_y;

    let mut prepared = Vec::with_capacity(parts.len());
    for part in parts {
        if part.quantity == 0 {
            continue;
        }
        if part.contour.len() < 3 {
            return Err(Refused::invalid(OP, "each part contour needs at least 3 vertices"));
        }
        if part.contour.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()) {
            return Err(Refused::invalid(OP, "part contour coordinates must be finite"));
        }
        let area = polygon_area(&part.contour).abs();
        if area <= EPS {
            return Err(Refused::invalid(OP, "part contour must have non-zero area"));
        }
        let (bbox_w, bbox_h) = Bounds::of(&part.contour).map_or((0.0, 0.0), |b| (b.width(), b.height()));
        let rotations: Vec<f64> = if part.rotations_deg.is_empty() { vec![0.0] } else { part.rotations_deg.clone() };
        let mut orientations = Vec::with_capacity(rotations.len());
        for &deg in &rotations {
            if !deg.is_finite() {
                return Err(Refused::invalid(OP, "rotation angles must be finite"));
            }
            let rad = deg.to_radians();
            let (sin, cos) = rad.sin_cos();
            let rotated: Vec<[f64; 2]> = part.contour.iter().map(|p| [p[0] * cos - p[1] * sin, p[0] * sin + p[1] * cos]).collect();
            let Some(b) = Bounds::of(&rotated) else { continue };
            let pts: Vec<[f64; 2]> = rotated.into_iter().map(|p| [p[0] - b.min_x, p[1] - b.min_y]).collect();
            let (width, height) = (b.width(), b.height());
            if width <= usable_w + EPS && height <= usable_h + EPS {
                orientations.push(Oriented { rotation_deg: deg, origin_shift: [b.min_x, b.min_y], pts, width, height });
            }
        }
        prepared.push(PreparedPart {
            id: part.id.clone(),
            area,
            bbox_w,
            bbox_h,
            outer_is_envelope: part.outer_is_envelope,
            orientations,
            attached: part.attached.clone(),
            quantity: part.quantity,
        });
    }

    // Best-Fit Decreasing: place largest-area parts first so small parts fill remaining pockets.
    prepared.sort_by(|a, b| b.area.total_cmp(&a.area).then_with(|| a.id.cmp(&b.id)));
    let total_copies: usize = prepared.iter().map(|p| p.quantity).sum();
    let mut done_copies: usize = 0;

    let mut sheets: Vec<SheetResult> = Vec::new();
    let mut sheet_polys: Vec<Vec<PlacedPoly>> = Vec::new();
    let mut unplaced: Vec<String> = Vec::new();
    let mut unplaced_reasons: Vec<UnplacedPart> = Vec::new();

    'outer: for part in &prepared {
        if part.orientations.is_empty() {
            let reason = format!("Too large for sheet ({:.1}×{:.1} mm > usable {:.1}×{:.1} mm)", part.bbox_w, part.bbox_h, usable_w, usable_h);
            for _ in 0..part.quantity {
                unplaced.push(part.id.clone());
                unplaced_reasons.push(UnplacedPart { id: part.id.clone(), reason: reason.clone() });
                done_copies += 1;
                if !on_step(done_copies, total_copies, &sheets) {
                    break 'outer;
                }
            }
            continue;
        }
        // Remember the first sheet where the previous identical copy fit: sheets before it are
        // already known to have no room for this exact part, avoiding O(S^2) rescans on large jobs.
        let mut start_sheet: usize = 0;
        let max_sheet_area = sheet.area();
        for copy_index in 0..part.quantity {
            let mut placed = false;
            for (offset, existing) in sheet_polys.iter_mut().enumerate().skip(start_sheet) {
                // Fast area pre-check: skip sheets whose remaining empty area cannot fit this part.
                if let Some(sr) = sheets.get(offset)
                    && sr.used_area + part.area > max_sheet_area + EPS
                {
                    continue;
                }
                if let Some((ori, pos, poly)) = find_blf_position(sheet, existing, &part.orientations) {
                    existing.push(poly);
                    if let Some(sr) = sheets.get_mut(offset) {
                        sr.used_area += part.area;
                        sr.utilization_pct = (sr.used_area / max_sheet_area) * 100.0;
                        sr.placements.push(Placement {
                            sheet_index: offset,
                            part_id: part.id.clone(),
                            copy_index,
                            position: pos,
                            rotation_deg: ori.rotation_deg,
                            contour: existing.last().map(|p| p.pts.clone()).unwrap_or_default(),
                            outer_is_envelope: part.outer_is_envelope,
                            attached: transform_attached(&part.attached, ori, pos),
                        });
                    }
                    start_sheet = offset;
                    placed = true;
                    break;
                }
            }
            if !placed {
                if let Some(cap) = sheet.max_sheets
                    && sheets.len() >= cap
                {
                    let reason = format!("Max sheet limit reached (cap = {cap})");
                    for _ in copy_index..part.quantity {
                        unplaced.push(part.id.clone());
                        unplaced_reasons.push(UnplacedPart { id: part.id.clone(), reason: reason.clone() });
                        done_copies += 1;
                        if !on_step(done_copies, total_copies, &sheets) {
                            break 'outer;
                        }
                    }
                    break;
                }
                let sheet_idx = sheets.len();
                let mut existing = Vec::new();
                if let Some((ori, pos, poly)) = find_blf_position(sheet, &existing, &part.orientations) {
                    let contour = poly.pts.clone();
                    existing.push(poly);
                    let used_area = part.area;
                    sheets.push(SheetResult {
                        index: sheet_idx,
                        placements: vec![Placement {
                            sheet_index: sheet_idx,
                            part_id: part.id.clone(),
                            copy_index,
                            position: pos,
                            rotation_deg: ori.rotation_deg,
                            contour,
                            outer_is_envelope: part.outer_is_envelope,
                            attached: transform_attached(&part.attached, ori, pos),
                        }],
                        used_area,
                        utilization_pct: (used_area / max_sheet_area) * 100.0,
                    });
                    sheet_polys.push(existing);
                    start_sheet = sheet_idx;
                } else {
                    unplaced.push(part.id.clone());
                    unplaced_reasons.push(UnplacedPart { id: part.id.clone(), reason: "Could not fit on an empty sheet".into() });
                }
            }
            done_copies += 1;
            if !on_step(done_copies, total_copies, &sheets) {
                break 'outer;
            }
        }
    }

    let total_used: f64 = sheets.iter().map(|s| s.used_area).sum();
    let total_sheet_area = sheet.area() * (sheets.len() as f64);
    let total_utilization_pct = if total_sheet_area > 0.0 { (total_used / total_sheet_area) * 100.0 } else { 0.0 };

    Ok(NestResult { sheets, unplaced, unplaced_reasons, total_utilization_pct })
}

/// Finds the lowest-`y`, then leftmost-`x` valid placement across all allowed orientations.
fn find_blf_position<'a>(sheet: &SheetSpec, existing: &[PlacedPoly], orientations: &'a [Oriented]) -> Option<(&'a Oriented, [f64; 2], PlacedPoly)> {
    let min_x = sheet.margin_x;
    let min_y = sheet.margin_y;
    let max_x = sheet.width - sheet.margin_x;
    let max_y = sheet.height - sheet.margin_y;

    // Candidate X and Y anchors: sheet origin plus edges of already-placed parts (+ spacing).
    // For concave parts with modest vertex counts (<= 16), also include vertex anchors so pockets
    // pack tightly without causing O(V^2) blowup on curved/high-resolution flat patterns.
    let mut xs = vec![min_x];
    let mut ys = vec![min_y];
    for p in existing {
        xs.push(p.bounds.max_x + sheet.spacing);
        ys.push(p.bounds.max_y + sheet.spacing);
        if p.pts.len() <= 16 {
            for v in &p.pts {
                xs.push(v[0]);
                xs.push(v[0] + sheet.spacing);
                ys.push(v[1]);
                ys.push(v[1] + sheet.spacing);
            }
        }
    }
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() <= 1e-4);
    ys.sort_by(f64::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() <= 1e-4);

    let mut best: Option<(f64, f64, &'a Oriented, [f64; 2], PlacedPoly)> = None;
    for ori in orientations {
        let limit_x = max_x - ori.width + EPS;
        let limit_y = max_y - ori.height + EPS;
        for &y in &ys {
            if y < min_y - EPS || y > limit_y {
                continue;
            }
            if let Some((best_y, ..)) = &best
                && y > *best_y + EPS
            {
                break;
            }
            for &x in &xs {
                if x < min_x - EPS || x > limit_x {
                    continue;
                }
                if let Some((best_y, best_x, ..)) = &best
                    && (y - *best_y).abs() <= EPS
                    && x >= *best_x - EPS
                {
                    break;
                }
                let cand_bounds = Bounds { min_x: x, min_y: y, max_x: x + ori.width, max_y: y + ori.height };
                let candidate_pts: Vec<[f64; 2]> = ori.pts.iter().map(|p| [p[0] + x, p[1] + y]).collect();
                let fits = existing.iter().all(|other| {
                    if !cand_bounds.overlaps_with_gap(&other.bounds, sheet.spacing) {
                        return true;
                    }
                    polygons_clear(&candidate_pts, &other.pts, sheet.spacing)
                });
                if fits {
                    best = Some((y, x, ori, [x, y], PlacedPoly { pts: candidate_pts, bounds: cand_bounds }));
                    break;
                }
            }
        }
    }
    best.map(|(_, _, ori, pos, poly)| (ori, pos, poly))
}

/// Signed shoelace area of a closed 2D polygon.
pub fn polygon_area(pts: &[[f64; 2]]) -> f64 {
    let n = pts.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let Some(&a) = pts.get(i) else { continue };
        let Some(&b) = pts.get((i + 1) % n) else { continue };
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum * 0.5
}

/// Returns `true` when two simple closed polygons neither intersect nor contain each other and
/// stay at least `min_gap` apart everywhere.
fn polygons_clear(a: &[[f64; 2]], b: &[[f64; 2]], min_gap: f64) -> bool {
    let na = a.len();
    let nb = b.len();
    let gap_sq = (min_gap - 1e-6).max(0.0).powi(2);

    // 1. No edge of A crosses or touches an edge of B.
    for i in 0..na {
        let (Some(&a0), Some(&a1)) = (a.get(i), a.get((i + 1) % na)) else { continue };
        for j in 0..nb {
            let (Some(&b0), Some(&b1)) = (b.get(j), b.get((j + 1) % nb)) else { continue };
            if segments_intersect(a0, a1, b0, b1) {
                return false;
            }
            if gap_sq > 0.0 && segment_distance_sq(a0, a1, b0, b1) < gap_sq {
                return false;
            }
        }
    }

    // 2. Neither polygon lies completely inside the other.
    if let Some(&p) = a.first()
        && point_in_polygon(p, b)
    {
        return false;
    }
    if let Some(&p) = b.first()
        && point_in_polygon(p, a)
    {
        return false;
    }
    true
}

fn cross(o: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

fn on_segment(a: [f64; 2], b: [f64; 2], p: [f64; 2]) -> bool {
    p[0] >= a[0].min(b[0]) - EPS && p[0] <= a[0].max(b[0]) + EPS && p[1] >= a[1].min(b[1]) - EPS && p[1] <= a[1].max(b[1]) + EPS
}

fn segments_intersect(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> bool {
    let d1 = cross(b0, b1, a0);
    let d2 = cross(b0, b1, a1);
    let d3 = cross(a0, a1, b0);
    let d4 = cross(a0, a1, b1);

    if ((d1 > EPS && d2 < -EPS) || (d1 < -EPS && d2 > EPS)) && ((d3 > EPS && d4 < -EPS) || (d3 < -EPS && d4 > EPS)) {
        return true;
    }
    (d1.abs() <= EPS && on_segment(b0, b1, a0))
        || (d2.abs() <= EPS && on_segment(b0, b1, a1))
        || (d3.abs() <= EPS && on_segment(a0, a1, b0))
        || (d4.abs() <= EPS && on_segment(a0, a1, b1))
}

fn point_to_segment_dist_sq(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len_sq = dx * dx + dy * dy;
    if len_sq <= EPS {
        return (p[0] - a[0]).powi(2) + (p[1] - a[1]).powi(2);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = a[0] + t * dx;
    let proj_y = a[1] + t * dy;
    (p[0] - proj_x).powi(2) + (p[1] - proj_y).powi(2)
}

fn segment_distance_sq(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> f64 {
    point_to_segment_dist_sq(a0, b0, b1)
        .min(point_to_segment_dist_sq(a1, b0, b1))
        .min(point_to_segment_dist_sq(b0, a0, a1))
        .min(point_to_segment_dist_sq(b1, a0, a1))
}

fn point_in_polygon(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let (Some(&pi), Some(&pj)) = (poly.get(i), poly.get(j)) else { continue };
        let crosses = ((pi[1] > p[1]) != (pj[1] > p[1])) && (p[0] < (pj[0] - pi[0]) * (p[1] - pi[1]) / (pj[1] - pi[1]) + pi[0]);
        if crosses {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Vec<[f64; 2]> {
        vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]]
    }

    fn l_bracket() -> Vec<[f64; 2]> {
        vec![[0.0, 0.0], [100.0, 0.0], [100.0, 25.0], [25.0, 25.0], [25.0, 100.0], [0.0, 100.0]]
    }

    #[test]
    fn rejects_invalid_sheet_specs() {
        let bad = [
            SheetSpec { width: 0.0, height: 100.0, margin_x: 0.0, margin_y: 0.0, spacing: 0.0, max_sheets: None },
            SheetSpec { width: 100.0, height: 100.0, margin_x: 50.0, margin_y: 0.0, spacing: 0.0, max_sheets: None },
            SheetSpec { width: 100.0, height: 100.0, margin_x: -1.0, margin_y: 0.0, spacing: 0.0, max_sheets: None },
            SheetSpec { width: 100.0, height: 100.0, margin_x: 0.0, margin_y: 0.0, spacing: -2.0, max_sheets: None },
            SheetSpec { width: 100.0, height: 100.0, margin_x: 0.0, margin_y: 0.0, spacing: 0.0, max_sheets: Some(0) },
        ];
        for spec in bad {
            assert!(nest_parts(&spec, &[]).is_err(), "{spec:?}");
        }
    }

    #[test]
    fn packs_four_rectangles_with_exact_margin_and_spacing() {
        let sheet = SheetSpec { width: 220.0, height: 220.0, margin_x: 10.0, margin_y: 10.0, spacing: 10.0, max_sheets: None };
        let parts = vec![NestPart {
            id: "Plate".into(),
            contour: rect(95.0, 95.0),
            outer_is_envelope: false,
            quantity: 4,
            rotations_deg: vec![0.0],
            attached: Vec::new(),
        }];
        let res = nest_parts(&sheet, &parts).unwrap();
        assert_eq!(res.unplaced.len(), 0);
        assert_eq!(res.sheets.len(), 1);
        assert_eq!(res.sheets[0].placements.len(), 4);
        let expected_util = (4.0 * 95.0 * 95.0) / (220.0 * 220.0) * 100.0;
        assert!((res.total_utilization_pct - expected_util).abs() < 1e-6);
    }

    #[test]
    fn rotates_long_bar_to_fit_sheet() {
        let sheet = SheetSpec { width: 100.0, height: 300.0, margin_x: 5.0, margin_y: 5.0, spacing: 2.0, max_sheets: None };
        let parts = vec![NestPart {
            id: "Bar".into(),
            contour: rect(250.0, 20.0),
            outer_is_envelope: false,
            quantity: 1,
            rotations_deg: vec![0.0, 90.0],
            attached: Vec::new(),
        }];
        let res = nest_parts(&sheet, &parts).unwrap();
        assert!(res.unplaced.is_empty());
        assert_eq!(res.sheets.len(), 1);
        assert!((res.sheets[0].placements[0].rotation_deg - 90.0).abs() < 1e-6);
    }

    #[test]
    fn spills_excess_parts_onto_second_sheet() {
        let sheet = SheetSpec { width: 100.0, height: 100.0, margin_x: 0.0, margin_y: 0.0, spacing: 0.0, max_sheets: None };
        let parts = vec![NestPart {
            id: "Tile".into(),
            contour: rect(60.0, 60.0),
            outer_is_envelope: false,
            quantity: 2,
            rotations_deg: vec![0.0],
            attached: Vec::new(),
        }];
        let res = nest_parts(&sheet, &parts).unwrap();
        assert!(res.unplaced.is_empty());
        assert_eq!(res.sheets.len(), 2);
        assert_eq!(res.sheets[0].placements.len(), 1);
        assert_eq!(res.sheets[1].placements.len(), 1);
    }

    #[test]
    fn respects_max_sheets_cap() {
        let sheet = SheetSpec { width: 100.0, height: 100.0, margin_x: 0.0, margin_y: 0.0, spacing: 0.0, max_sheets: Some(1) };
        let parts = vec![NestPart {
            id: "Tile".into(),
            contour: rect(60.0, 60.0),
            outer_is_envelope: false,
            quantity: 3,
            rotations_deg: vec![0.0],
            attached: Vec::new(),
        }];
        let res = nest_parts(&sheet, &parts).unwrap();
        assert_eq!(res.sheets.len(), 1);
        assert_eq!(res.sheets[0].placements.len(), 1);
        assert_eq!(res.unplaced.len(), 2);
    }

    #[test]
    fn infers_dxf_layer_roles() {
        assert_eq!(infer_layer_role("OUTLINE"), LayerRole::Cut);
        assert_eq!(infer_layer_role("CUT"), LayerRole::Cut);
        assert_eq!(infer_layer_role("BEND_UP"), LayerRole::Attach);
        assert_eq!(infer_layer_role("ETCH_TEXT"), LayerRole::Attach);
        assert_eq!(infer_layer_role("DIMENSIONS"), LayerRole::Ignore);
        assert_eq!(infer_layer_role("DEFPOINTS"), LayerRole::Ignore);
    }

    #[test]
    fn nests_concave_l_brackets_inside_each_others_pocket() {
        let sheet = SheetSpec { width: 140.0, height: 140.0, margin_x: 5.0, margin_y: 5.0, spacing: 2.0, max_sheets: None };
        let parts = vec![NestPart {
            id: "L".into(),
            contour: l_bracket(),
            outer_is_envelope: false,
            quantity: 2,
            rotations_deg: vec![0.0, 90.0, 180.0, 270.0],
            attached: Vec::new(),
        }];
        let res = nest_parts(&sheet, &parts).unwrap();
        assert!(res.unplaced.is_empty());
        assert_eq!(res.sheets.len(), 1, "two rotated 100x100 L-brackets fit on one 140x140 sheet");
        assert_eq!(res.sheets[0].placements.len(), 2);
    }

    #[test]
    fn reports_oversized_parts_as_unplaced() {
        let sheet = SheetSpec { width: 100.0, height: 100.0, margin_x: 5.0, margin_y: 5.0, spacing: 2.0, max_sheets: None };
        let parts = vec![NestPart {
            id: "Huge".into(),
            contour: rect(200.0, 200.0),
            outer_is_envelope: false,
            quantity: 1,
            rotations_deg: vec![0.0, 90.0],
            attached: Vec::new(),
        }];
        let res = nest_parts(&sheet, &parts).unwrap();
        assert!(res.sheets.is_empty());
        assert_eq!(res.unplaced, vec!["Huge".to_string()]);
        assert_eq!(res.total_utilization_pct, 0.0);
        assert!(res.unplaced_reasons[0].reason.contains("Too large"));
    }

    #[test]
    fn auto_rotations_classifies_circle_rect_and_polygon() {
        let circle: Vec<[f64; 2]> = (0..32)
            .map(|k| {
                let a = std::f64::consts::TAU * (f64::from(k) / 32.0);
                [50.0 * a.cos(), 50.0 * a.sin()]
            })
            .collect();
        assert_eq!(auto_rotations_for(&circle), vec![0.0]);
        assert_eq!(auto_rotations_for(&rect(100.0, 50.0)), vec![0.0, 90.0]);
        assert_eq!(auto_rotations_for(&l_bracket()).len(), 24);
        // 8-vertex slightly chamfered wide rectangle must NOT be mistaken for a circle.
        let chamfered_rect = vec![[1.0, 0.0], [1619.0, 0.0], [1620.0, 1.0], [1620.0, 919.0], [1619.0, 920.0], [1.0, 920.0], [0.0, 919.0], [0.0, 1.0]];
        let rots = auto_rotations_for(&chamfered_rect);
        assert!(rots.contains(&90.0), "expected 90 deg rotation for chamfered rectangle, got {rots:?}");
    }

    #[test]
    fn computes_cut_length_including_holes_and_ignoring_bends() {
        let sheet = SheetSpec { width: 300.0, height: 300.0, margin_x: 5.0, margin_y: 5.0, spacing: 2.0, max_sheets: None };
        let hole = vec![[10.0, 10.0], [20.0, 10.0], [20.0, 20.0], [10.0, 20.0]];
        let bend = vec![[0.0, 50.0], [100.0, 50.0]];
        let parts = vec![NestPart {
            id: "Box".into(),
            contour: rect(100.0, 100.0),
            outer_is_envelope: false,
            quantity: 2,
            rotations_deg: vec![0.0],
            attached: vec![
                AttachedPath { layer: "CUT".into(), role: LayerRole::Cut, points: hole, closed: true },
                AttachedPath { layer: "BEND_UP".into(), role: LayerRole::Attach, points: bend, closed: false },
            ],
        }];
        let res = nest_parts(&sheet, &parts).unwrap();
        // Outer perimeter 400 + inner hole perimeter 40 = 440 mm per part (bend ignored).
        assert!((res.sheets[0].placements[0].cut_length_mm() - 440.0).abs() < 1e-6);
        assert!((res.total_cut_length_mm() - 880.0).abs() < 1e-6);
    }

    #[test]
    fn dxf_line_and_arc_chains_into_closed_contour_and_contains_holes() {
        let path = std::env::temp_dir().join("solidcraft_test_line_arc.dxf");
        let dxf = "\
0\nSECTION\n2\nENTITIES\n\
0\nLINE\n8\n0\n10\n0\n20\n0\n11\n100\n21\n0\n\
0\nARC\n8\n0\n10\n50\n20\n0\n40\n50\n50\n0\n51\n180\n\
0\nCIRCLE\n8\n0\n10\n50\n20\n20\n40\n5\n\
0\nENDSEC\n0\nEOF\n";
        std::fs::write(&path, dxf).unwrap();
        let part = load_dxf_part(&path.display().to_string(), "Semi".into(), 1, &[0.0], &std::collections::BTreeMap::new()).unwrap();
        let _ = std::fs::remove_file(&path);
        let b = Bounds::of(&part.contour).unwrap();
        assert!((b.width() - 100.0).abs() < 1.0, "width was {}", b.width());
        assert!((b.height() - 50.0).abs() < 1.0, "height was {}", b.height());
        assert_eq!(part.attached.len(), 1, "circle hole should stay attached inside semicircle");
    }

    #[test]
    fn parses_dxf_inches_to_millimetres() {
        let dxf = "\
0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n1\n0\nENDSEC\n\
0\nSECTION\n2\nENTITIES\n\
0\nLWPOLYLINE\n8\n0\n70\n1\n\
10\n0\n20\n0\n10\n2\n20\n0\n10\n2\n20\n1\n10\n0\n20\n1\n\
0\nENDSEC\n0\nEOF\n";
        let part = parse_dxf_part(dxf, "inch.dxf", "InchPlate".into(), 1, &[0.0], &std::collections::BTreeMap::new()).unwrap();
        let b = Bounds::of(&part.contour).unwrap();
        assert!((b.width() - 50.8).abs() < 1e-6, "width was {}", b.width());
        assert!((b.height() - 25.4).abs() < 1e-6, "height was {}", b.height());
        assert!(!part.outer_is_envelope);
    }
}

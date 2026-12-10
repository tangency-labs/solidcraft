//! The print bridge, the first kind of manufacturing intent (FDM): a one-layer floor in a hole
//! that would print unsupported (a counterbore printed upside down, a hole opening onto a ledge
//! above, the round roof of a horizontal hole). The search is exact geometry
//! ([`solidcraft_feature_print_bridges::print_bridges`]) along the design's print direction; the floor is the
//! a whole layer thick: it starts on the step plane (or at the roof's strip plane) and its top
//! snaps up to the next layer boundary at or above the plane plus the layer height, the
//! boundaries being multiples of the layer height from the body's lowest point along the print
//! direction (the bed). An item is held by the exact name of the hole's wall face. The model never holds a floor: the
//! view draws it as an overlay and an export from a setup (any format) adds it to its own copy,
//! unless the kernel says the body would not stay valid with it.

use std::sync::Arc;

use cad_geom::det::DetMath;

use solidcraft_doc::{Document, FabricationMode, IntentSetup, IntentValue, ModelBody};
use solidcraft_feature_print_bridges::{Finding, Kind};
use solidcraft_io::Format;
use solidcraft_kernel::EdgeCurveKind;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use super::{Ctx, Entry, ExportCopy, IntentKind, OverlayShape, Solids, Suggestion};

/// The kind's id in the design file and the commands.
pub const ID: &str = "print_bridge";

/// The variant of a floor the person picked (a circular edge) where no rule found a hole.
pub const PICKED: &str = "picked";

/// A hole at least this many line widths across (2 x the profile's line width, 0.9 mm by
/// default) is bridged criss-cross by default; a smaller one gets the one-layer floor.
pub const CRISS_CROSS_MIN_LINE_WIDTHS: f64 = 2.0;

/// How a bridge is made: what an item's value in the FDM mode (text) says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// One whole layer across the hole, which the slicer's pass drills out.
    Floor,
    /// No drilling: two layers, the first the counterbore's outline less a slot as wide as the
    /// hole, the second at right angles to it, the outline less a square the size of the hole
    /// (sequential bridging). The round hole continues above.
    CrissCross,
}

impl Style {
    /// The text the design keeps for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Floor => "floor",
            Self::CrissCross => "criss_cross",
        }
    }

    /// The style a name stands for.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Floor, Self::CrissCross].into_iter().find(|s| s.name() == name)
    }
}

/// Layer boundaries within this many layers of a height count as at it (float noise).
const ON_THE_GRID: f64 = 1e-6;
/// Segments of the circle drawn round a floor's edge.
const RING: usize = 48;

/// Print bridges.
pub struct PrintBridge;

/// What the kind keeps of one found thing: where the floor goes, and the bed the layers stack
/// from.
#[derive(Clone, Debug)]
pub struct Floor {
    /// The floor's start plane and outline, as the kernel's search gave them, or as the picked
    /// circle makes them.
    pub finding: Finding,
    /// The body's lowest height along the print direction (mm), if it has a readable edge.
    pub bed: Option<f64>,
    /// The person picked this circle: no rule found a hole there.
    pub picked: bool,
}

/// Millimetres to a nanometre (and no negative zero): readable output.
fn round(x: f64) -> f64 {
    (x * 1e6).round() / 1e6 + 0.0
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let n = dot(a, a).sqrt();
    (n.is_finite() && n > 1e-12).then(|| [a[0] / n, a[1] / n, a[2] / n])
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// Where a floor lies along the layers: from `step` (the plane it starts on) to the next layer
/// boundary at or above `step + layer`. Boundaries are the multiples of `layer` above `bed` (the
/// body's lowest point along the print direction); with no bed the floor is one layer from the
/// plane. So a step at 3.3 mm printed in 0.2 mm layers from a bed at 0 gives 3.3 to 3.6, and a
/// step on the grid (3.2) gives 3.2 to 3.4. A floor always fills one whole layer.
pub fn floor_span(step: f64, layer: f64, bed: Option<f64>) -> (f64, f64) {
    let want = step + layer;
    let top = match bed {
        Some(bed) if layer > 0.0 && bed.is_finite() => bed + ((want - bed) / layer - ON_THE_GRID).ceil() * layer,
        _ => want,
    };
    (step, top)
}

/// The lowest height of `b` along the unit direction `d`: over its edges' ends and middles, as
/// the kernel's search takes the bed. `None` for a body with no readable edge.
fn lowest(b: &ModelBody, d: [f64; 3]) -> Option<f64> {
    let mut low: Option<f64> = None;
    for i in 0..b.body.edge_count() {
        let Some(curve) = b.body.edge_curve(i) else { continue };
        let [t0, t1] = curve.interval();
        for t in [t0, t0 / 2.0 + t1 / 2.0, t1] {
            if let Some(p) = curve.point(t).filter(|p| p.is_finite()) {
                let h = dot(arr(p), d);
                low = Some(low.map_or(h, |l: f64| l.min(h)));
            }
        }
    }
    low
}

/// The thickness of a floor: the layer height, grown to end on the layer grid.
fn thickness(floor: &Floor, direction: [f64; 3], layer: f64) -> f64 {
    let (x, y) = (arr(floor.finding.plane.x), arr(floor.finding.plane.y));
    let Some(n) = unit(cross(x, y)) else { return layer };
    // The grid is along the print direction: a floor whose plane is not square to it (a picked
    // circle on a tilted wall) is one layer thick.
    if unit(direction).is_none_or(|d| dot(d, n) < 1.0 - 1e-6) {
        return layer;
    }
    let (from, to) = floor_span(dot(arr(floor.finding.plane.origin), n), layer, floor.bed);
    (to - from).max(layer * (1.0 - 1e-6))
}

/// The radius of the smallest circular edge that is larger than the floor's hole, lies in the
/// floor's plane and is coaxial with the hole: the counterbore's outline round a step. `None`
/// where there is none (a hole opening onto a ledge, a roof, a body that is not a solid).
fn outer_radius(b: &ModelBody, floor: &Floor) -> Option<f64> {
    if floor.finding.kind != Kind::Step || b.body.is_mesh() {
        return None;
    }
    let plane = &floor.finding.plane;
    let n = unit(cross(arr(plane.x), arr(plane.y)))?;
    let (o, r) = (arr(plane.origin), floor.finding.radius);
    let height = dot(o, n);
    let mut best: Option<f64> = None;
    for i in 0..b.body.edge_count() {
        let Some((c, axis, radius)) = whole_circle(b, i) else { continue };
        let off = [c[0] - o[0], c[1] - o[1], c[2] - o[2]];
        let along = dot(off, n);
        let across = (dot(off, off) - along * along).max(0.0).sqrt();
        let tol = 1e-4 * (1.0 + r);
        if dot(axis, n).abs() > 1.0 - 1e-6 && (dot(c, n) - height).abs() <= tol && across <= tol && radius > r + tol {
            best = Some(best.map_or(radius, |x: f64| x.min(radius)));
        }
    }
    best
}

/// How many layer counts the search for the layer height that fits tries.
const MAX_LAYERS_TO_TRY: usize = 400;

/// The height (along the unit normal `n` of the floor's plane) of the far end of the narrow hole
/// a step's floor sits in: the nearest circular edge above the step that is coaxial with the
/// hole and as wide as it, which is the hole's rim on the body's top for a through hole. `None`
/// where there is none (a roof, a mesh, a hole that does not end in a circle).
fn far_end(b: &ModelBody, floor: &Floor, n: [f64; 3]) -> Option<f64> {
    if floor.finding.kind != Kind::Step || b.body.is_mesh() {
        return None;
    }
    let (o, r) = (arr(floor.finding.plane.origin), floor.finding.radius);
    let step = dot(o, n);
    let tol = 1e-4 * (1.0 + r);
    let mut best: Option<f64> = None;
    for i in 0..b.body.edge_count() {
        let Some((c, axis, radius)) = whole_circle(b, i) else { continue };
        let off = [c[0] - o[0], c[1] - o[1], c[2] - o[2]];
        let along = dot(off, n);
        let across = (dot(off, off) - along * along).max(0.0).sqrt();
        if dot(axis, n).abs() > 1.0 - 1e-6 && across <= tol && (radius - r).abs() <= tol && along > tol {
            let h = step + along;
            best = Some(best.map_or(h, |x: f64| x.min(h)));
        }
    }
    best
}

/// The height (along the unit normal `n` of the floor's plane) of the far end of the counterbore
/// under a step, which is where the two layers of a criss-cross bridge stop at the bottom: the
/// nearest circular edge below the step that is coaxial with the hole and `big` (the counterbore's
/// radius) wide, which is the counterbore's rim on the bed. `None` where there is none.
fn near_end(b: &ModelBody, floor: &Floor, n: [f64; 3], big: f64) -> Option<f64> {
    let (o, r) = (arr(floor.finding.plane.origin), floor.finding.radius);
    let step = dot(o, n);
    let tol = 1e-4 * (1.0 + r);
    let mut best: Option<f64> = None;
    for i in 0..b.body.edge_count() {
        let Some((c, axis, radius)) = whole_circle(b, i) else { continue };
        let off = [c[0] - o[0], c[1] - o[1], c[2] - o[2]];
        let along = dot(off, n);
        let across = (dot(off, off) - along * along).max(0.0).sqrt();
        if dot(axis, n).abs() > 1.0 - 1e-6 && across <= tol && (radius - big).abs() <= tol && along < -tol {
            let h = step + along;
            best = Some(best.map_or(h, |x: f64| x.max(h)));
        }
    }
    best
}

/// Where the second layer of a criss-cross bridge ends, above the floor's plane (in mm, never
/// negative): the layer boundary at or above the step. The two layers stand under it, in the
/// counterbore, the second ending there and the first under the second. A plane not square to the
/// print direction has no grid: its layers end on the plane.
fn stack_top(floor: &Floor, direction: [f64; 3], layer: f64) -> f64 {
    let (x, y) = (arr(floor.finding.plane.x), arr(floor.finding.plane.y));
    let Some(n) = unit(cross(x, y)) else { return 0.0 };
    if unit(direction).is_none_or(|d| dot(d, n) < 1.0 - 1e-6) {
        return 0.0;
    }
    let step = dot(arr(floor.finding.plane.origin), n);
    (floor_span(step - layer, layer, floor.bed).1 - step).max(0.0)
}

/// The style an item takes: what the design saved for it in the FDM mode, else criss-cross for a
/// step whose hole is at least [`CRISS_CROSS_MIN_LINE_WIDTHS`] line widths (the profile's
/// `line_width`) across, else the floor.
pub fn style_of(doc: &Document, e: &Entry, floor: &Floor, line_width: f64) -> Style {
    let saved = e.target.first().and_then(|f| doc.manufacturing_intent.item(ID, &e.body, f)).and_then(|x| x.values.get(&FabricationMode::Fdm));
    if let Some(IntentValue::Text { value }) = saved
        && let Some(style) = Style::parse(value)
    {
        return style;
    }
    if floor.finding.kind == Kind::Step && 2.0 * floor.finding.radius >= CRISS_CROSS_MIN_LINE_WIDTHS * line_width {
        Style::CrissCross
    } else {
        Style::Floor
    }
}

/// What a floor is made of: its solids, the radius of the outline they are drawn within, and
/// where they lie along the print direction, from the floor's plane. A floor is one whole layer
/// extruded up from its plane; criss-cross is two slabs in the counterbore under the step, on the
/// layer grid, the second ending at the layer boundary at or above the step and the first one
/// layer under it. The first is the counterbore's outline less a slot as wide as the hole and
/// the second the outline less a square the size of the hole, so each bridges from the
/// counterbore's wall and the hole stays open. Criss-cross falls back to the floor where there is
/// no counterbore outline to build on.
struct Made {
    bodies: Vec<solidcraft_kernel::Body>,
    outline: f64,
    /// Where the lowest slab starts, from the plane (mm; negative for a criss-cross).
    from: f64,
    /// Where the first slab of a criss-cross ends and the second starts.
    middle: Option<f64>,
    /// Where the top slab ends, from the plane.
    height: f64,
    style: Style,
}

fn slabs(floor: &Floor, body: Option<&ModelBody>, style: Style, direction: [f64; 3], layer: f64) -> Result<Made, String> {
    let first = thickness(floor, direction, layer);
    let plane = &floor.finding.plane;
    let outer = if style == Style::CrissCross { body.and_then(|b| outer_radius(b, floor)) } else { None };
    let Some(big) = outer else {
        let bodies = solidcraft_kernel::extrude(plane, std::slice::from_ref(&floor.finding.profile), 0.0, first).map_err(|e| e.to_string())?;
        return Ok(Made { bodies, outline: floor.finding.radius, from: 0.0, middle: None, height: first, style: Style::Floor });
    };
    let r = floor.finding.radius;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let w = (big * big - r * r).max(0.0).sqrt();
    let theta = (r / big).clamp(-1.0, 1.0).det_asin();
    let sweep = std::f64::consts::PI - 2.0 * theta;
    // The two half-moons either side of a slot 2 r wide along the plane's x.
    let pad = |sign: f64| {
        let (p, q) = (Vec2::new(w, sign * r), Vec2::new(-w, sign * r));
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: big, start: if sign > 0.0 { theta } else { std::f64::consts::PI + theta }, sweep };
        let chord = if sign > 0.0 { line(q, p) } else { line(p, q) };
        Region2 { outer: Loop2 { segs: vec![arc, chord] }, holes: Vec::new() }
    };
    let corner = |x: f64, y: f64| Vec2::new(x, y);
    let (c0, c1, c2, c3) = (corner(-r, -r), corner(r, -r), corner(r, r), corner(-r, r));
    let square = Loop2 { segs: vec![line(c0, c1), line(c1, c2), line(c2, c3), line(c3, c0)] };
    let ring = Region2 { outer: Loop2::circle(Vec2::ZERO, big), holes: vec![square] };
    // The counterbore is under the step: the layers stand there, the second ending on the layer
    // boundary at or above the step plane, so the opening they bridge is the counterbore's.
    let top = stack_top(floor, direction, layer);
    let (low, middle) = (top - 2.0 * layer, top - layer);
    let mut bodies = solidcraft_kernel::extrude(plane, &[pad(1.0), pad(-1.0)], low, middle).map_err(|e| e.to_string())?;
    bodies.extend(solidcraft_kernel::extrude(plane, &[ring], middle, top).map_err(|e| e.to_string())?);
    Ok(Made { bodies, outline: big, from: low, middle: Some(middle), height: top, style })
}

/// A plane through `centre` with normal `n` (unit), and a circle of `radius` in it as a profile.
fn circle_floor(centre: [f64; 3], n: [f64; 3], radius: f64) -> Option<Finding> {
    let helper = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let x = unit(cross(n, helper))?;
    let y = unit(cross(n, x))?;
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    Some(Finding {
        kind: Kind::Step,
        face: 0,
        wall: 0,
        plane: Plane { origin: v(centre), x: v(x), y: v(y) },
        profile: Region2 { outer: Loop2::circle(Vec2::ZERO, radius), holes: Vec::new() },
        radius,
        room: None,
    })
}

/// The whole circle edge `edge` of `b` is: its centre, unit axis and radius.
fn whole_circle(b: &ModelBody, edge: usize) -> Option<([f64; 3], [f64; 3], f64)> {
    match b.body.edge_curve(edge)?.kind() {
        EdgeCurveKind::Circle { center, axis, radius, span } if span >= std::f64::consts::TAU - 1e-6 => Some((arr(center), arr(axis.vec()), radius)),
        _ => None,
    }
}

/// The ring a floor's edge is drawn along at `offset` along `n`, as points.
fn ring(floor: &Floor, n: [f64; 3], offset: f64, outline: f64) -> Vec<[f64; 3]> {
    let (o, x, y) = (arr(floor.finding.plane.origin), arr(floor.finding.plane.x), arr(floor.finding.plane.y));
    let at = |u: f64, v: f64| [0, 1, 2].map(|i| o[i] + x[i] * u + y[i] * v + n[i] * offset);
    match floor.finding.kind {
        Kind::Step => (0..RING)
            .map(|k| {
                let a = std::f64::consts::TAU * k as f64 / RING as f64;
                at(outline * a.det_cos(), outline * a.det_sin())
            })
            .collect(),
        Kind::Roof => {
            floor.finding.profile.outer.segs.iter().filter_map(|s| if let Seg2::Line { a, .. } = s { Some(at(a.x, a.y)) } else { None }).collect()
        }
    }
}

impl IntentKind for PrintBridge {
    fn id(&self) -> &'static str {
        ID
    }

    fn modes(&self) -> &'static [FabricationMode] {
        &[FabricationMode::Fdm]
    }

    fn detect(&self, cx: &Ctx) -> Result<Vec<Suggestion>, String> {
        let fdm = cx.profile;
        fdm.validate().map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for b in &cx.state.bodies {
            if b.body.is_mesh() {
                continue;
            }
            let found = solidcraft_feature_print_bridges::print_bridges(b.body.record(), fdm.direction).map_err(|e| e.to_string())?;
            if found.is_empty() {
                continue;
            }
            let bed = unit(fdm.direction).and_then(|d| lowest(b, d));
            let names = solidcraft_doc::naming::face_names(b);
            let name = |i: usize| names.get(i).map(|n| solidcraft_doc::naming::strip_piece(n).to_string());
            for f in found {
                let (Some(wall), Some(face)) = (name(f.wall), name(f.face)) else { continue };
                let step = f.kind == Kind::Step;
                let (target, faces) = if step { (vec![wall, face], vec![f.wall, f.face]) } else { (vec![wall], vec![f.wall]) };
                out.push(Suggestion {
                    instance: b.name.clone(),
                    body: b.definition_name().to_string(),
                    target,
                    faces,
                    variant: if step { "step" } else { "roof" }.to_string(),
                    at: Some([round(f.plane.origin.x), round(f.plane.origin.y), round(f.plane.origin.z)]),
                    radius_mm: Some(round(f.radius)),
                    data: Arc::new(Floor { finding: f, bed, picked: false }),
                });
            }
        }
        Ok(out)
    }

    fn value_modes(&self) -> &'static [FabricationMode] {
        &[FabricationMode::Fdm]
    }

    fn check_value(&self, _mode: FabricationMode, value: &IntentValue) -> Result<(), String> {
        match value {
            IntentValue::Text { value } if Style::parse(value).is_some() => Ok(()),
            _ => Err("a print bridge's value is its style as text: `floor` or `criss_cross`".to_string()),
        }
    }

    fn pick_edge(&self, _cx: &Ctx, b: &ModelBody, point: [f64; 3]) -> Option<Vec<String>> {
        if b.body.is_mesh() {
            return None;
        }
        let p = Vec3::new(point[0], point[1], point[2]);
        let edge = b.body.edge_lines().nearest(p)?;
        let (centre, axis, radius) = whole_circle(b, edge)?;
        // The pick must be on the circle, not on a face near it.
        let rel = [point[0] - centre[0], point[1] - centre[1], point[2] - centre[2]];
        let along = dot(rel, axis);
        let across = (dot(rel, rel) - along * along).max(0.0).sqrt();
        let tol = 1e-3 * (1.0 + b.body.size());
        if along.abs() > tol || (across - radius).abs() > tol {
            return None;
        }
        let names = solidcraft_doc::naming::edge_names(b);
        let faces: Vec<String> =
            solidcraft_doc::naming::strip_piece(names.get(edge)?).split('|').map(str::to_string).filter(|n| !n.is_empty()).collect();
        (!faces.is_empty() && faces.len() <= 16).then_some(faces)
    }

    fn restore(&self, cx: &Ctx, b: &ModelBody, faces: &[String]) -> Option<Suggestion> {
        let fdm = cx.profile;
        let d = unit(fdm.direction)?;
        if b.body.is_mesh() {
            return None;
        }
        let wanted = faces.join("|");
        let names = solidcraft_doc::naming::edge_names(b);
        let edge = (0..names.len())
            .find(|&i| names.get(i).is_some_and(|n| solidcraft_doc::naming::strip_piece(n) == wanted) && whole_circle(b, i).is_some())?;
        let (centre, axis, radius) = whole_circle(b, edge)?;
        // The floor stands on the circle's plane and rises along the print direction.
        let n = if dot(axis, d) < 0.0 { [-axis[0], -axis[1], -axis[2]] } else { axis };
        let finding = circle_floor(centre, n, radius)?;
        let face_names = solidcraft_doc::naming::face_names(b);
        let indices: Vec<usize> = faces.iter().filter_map(|f| face_names.iter().position(|n| solidcraft_doc::naming::strip_piece(n) == f)).collect();
        Some(Suggestion {
            instance: b.name.clone(),
            body: b.definition_name().to_string(),
            target: faces.to_vec(),
            faces: indices,
            variant: PICKED.to_string(),
            at: Some([round(centre[0]), round(centre[1]), round(centre[2])]),
            radius_mm: Some(round(radius)),
            data: Arc::new(Floor { finding, bed: lowest(b, d), picked: true }),
        })
    }

    fn no_longer_fits(&self, cx: &Ctx, entry: &Entry) -> Option<(String, Option<f64>)> {
        let floor = entry.data::<Floor>()?;
        let layer = cx.profile.layer_height;
        let wall = entry.target.first().map_or("", String::as_str);
        if let Some(room) = floor.finding.room {
            if layer < room {
                return None;
            }
            return Some((
                format!(
                    "no print bridge in the horizontal hole at `{wall}`: the layer height {layer} mm does not fit inside it ({} mm of room)",
                    round(room)
                ),
                Some(round(room)),
            ));
        }
        let body = cx.state.bodies.iter().find(|b| b.name == entry.instance)?;
        let n = unit(cross(arr(floor.finding.plane.x), arr(floor.finding.plane.y)))?;
        // The grid runs along the print direction: a floor on a tilted plane is not checked.
        if unit(cx.profile.direction).is_none_or(|d| dot(d, n) < 1.0 - 1e-6) {
            return None;
        }
        let step = dot(arr(floor.finding.plane.origin), n);
        // A criss-cross bridge stands in the counterbore under the step, its two layers between the
        // counterbore's far end below (the bed, for one that opens there) and the layer boundary
        // at or above the step; a floor rises from the step to the far end of the narrow hole.
        let criss = style_of(cx.doc, entry, floor, cx.profile.line_width) == Style::CrissCross;
        let counterbore = if criss { outer_radius(body, floor) } else { None };
        let (layers, anchor, room) = match counterbore {
            Some(big) => {
                let near = near_end(body, floor, n, big).or(floor.bed)?;
                (2.0, step, step - near)
            }
            None => {
                let far = far_end(body, floor, n)?;
                (1.0, far, far - step)
            }
        };
        let fits = |h: f64| match counterbore {
            Some(_) => floor_span(step - h, h, floor.bed).1 - 2.0 * h >= anchor - room - ON_THE_GRID,
            None => floor_span(step, h, floor.bed).1 <= anchor + ON_THE_GRID,
        };
        if fits(layer) {
            return None;
        }
        // The largest layer height that does fit: the candidates are the heights that put a
        // layer boundary on the anchor (counted from the bed) or fill the room exactly.
        let bed = floor.bed.unwrap_or(step);
        let mut best = 0.0_f64;
        let mut candidates = vec![room / layers];
        candidates.extend((1..=MAX_LAYERS_TO_TRY).map(|k| (anchor - bed) / k as f64));
        for h in candidates {
            // Down to a nanometre, never up: the value must itself fit.
            let h = (h * 1e6).floor() / 1e6;
            if h.is_finite() && h > best && h < layer && fits(h) {
                best = h;
            }
        }
        let (wall_note, between) = if layers > 1.0 {
            ("a two-layer floor with layers", "in the counterbore under the step")
        } else {
            ("a one-layer floor with a layer", "between the step and the end of the hole")
        };
        Some((
            format!("no print bridge at `{wall}`: {wall_note} of {layer} mm does not fit {between} ({} mm of room)", round(room)),
            (best > 0.0).then_some(best),
        ))
    }

    fn style(&self, cx: &Ctx, entry: &Entry) -> Option<String> {
        let floor = entry.data::<Floor>()?;
        Some(style_of(cx.doc, entry, floor, cx.profile.line_width).name().to_string())
    }

    fn overlay(&self, cx: &Ctx, entry: &Entry) -> Vec<OverlayShape> {
        let Some(floor) = entry.data::<Floor>() else { return Vec::new() };
        let fdm = cx.profile;
        let layer = fdm.layer_height;
        // A floor that does not fit is not drawn (and an export leaves it out).
        if self.no_longer_fits(cx, entry).is_some() {
            return Vec::new();
        }
        let body = cx.state.bodies.iter().find(|b| b.name == entry.instance);
        let Ok(made) = slabs(floor, body, style_of(cx.doc, entry, floor, fdm.line_width), fdm.direction, layer) else { return Vec::new() };
        let solids: Vec<_> = made.bodies.into_iter().map(|body| std::sync::Arc::new(ModelBody::new("Print bridge".into(), body, 0))).collect();
        if solids.is_empty() {
            return Vec::new();
        }
        // The floor is a solid: its faces, and a darker line along its rims (and between the two
        // slabs of a criss-cross).
        let mut shapes = vec![OverlayShape::Solid(Solids(solids))];
        if let Some(n) = unit(cross(arr(floor.finding.plane.x), arr(floor.finding.plane.y))) {
            let mut offsets = vec![made.from, made.height];
            offsets.extend(made.middle);
            for offset in offsets {
                let points = ring(floor, n, offset, made.outline);
                if points.len() >= 3 {
                    shapes.push(OverlayShape::Polyline { points, closed: true });
                }
            }
        }
        shapes
    }

    fn apply_on_copy(&self, doc: &Document, setup: &IntentSetup, entries: &[&Entry], _format: Format, copy: &mut ExportCopy) {
        let fdm = &setup.profile;
        let layer = fdm.layer_height;
        for e in entries {
            let Some(floor) = e.data::<Floor>() else { continue };
            let wall = e.target.first().map_or("", String::as_str);
            if floor.picked {
                copy.warn(format!("`{}`: no hole needing a bridge was found at `{wall}`: the floor uses the circle that was picked", e.instance));
            }
            let style = style_of(doc, e, floor, fdm.line_width);
            let body = copy.state.bodies.iter().find(|b| b.name == e.instance).cloned();
            match slabs(floor, body.as_ref(), style, fdm.direction, layer) {
                Ok(made) => {
                    if style == Style::CrissCross && made.style == Style::Floor {
                        copy.warn(format!(
                            "`{}`: no counterbore outline round `{wall}` for a criss-cross bridge: a one-layer floor is used",
                            e.instance
                        ));
                    }
                    // A bridge only adds material, so the profile's minimum wall cannot be broken
                    // by it; the kernel's validity check decides whether the body stays a valid solid.
                    if let Err(why) = copy.add_bodies(&e.instance, "Print bridge", made.bodies) {
                        copy.skip(ID, e, why);
                    }
                }
                Err(err) => copy.skip(ID, e, err),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::floor_span;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn a_floor_fills_one_whole_layer_on_the_grid_from_the_bed() {
        // A step at 3.3 mm in 0.2 mm layers: the next boundary at or above 3.5 is 3.6.
        let (from, to) = floor_span(3.3, 0.2, Some(0.0));
        assert!(near(from, 3.3) && near(to, 3.6), "{from} {to}");
        // A step exactly on the grid: one layer, 3.2 to 3.4.
        let (from, to) = floor_span(3.2, 0.2, Some(0.0));
        assert!(near(from, 3.2) && near(to, 3.4), "{from} {to}");
        // Layers stack from the bed, not from zero: a bed at 0.1 puts the boundaries at 0.1 + k 0.2.
        let (from, to) = floor_span(3.3, 0.2, Some(0.1));
        assert!(near(from, 3.3) && near(to, 3.5), "{from} {to}");
        // No bed known: one layer from the plane.
        let (from, to) = floor_span(3.3, 0.2, None);
        assert!(near(from, 3.3) && near(to, 3.5), "{from} {to}");
    }
}

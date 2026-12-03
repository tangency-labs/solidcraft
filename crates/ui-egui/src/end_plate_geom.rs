//! The Endplate Connector sketch's geometry, without egui: the plate and holes read from the
//! editor's parameters, the dimensions it shows and what typing one changes, snapping, Mirror holes
//! and Centre plate. Plate mm: x across the section, y up it, from the profile's centre.
use crate::dialogs_end_plate::{mm, set_field};
use serde_json::{Value, json};
use solidcraft_engine::doc::{Document, expr};
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

/// The design's values the type's expressions read ([`Document::evaluation_values`]).
pub type Vals = BTreeMap<String, expr::Value>;

/// Holes a type may have (the engine's cap).
pub(crate) const MAX_HOLES: usize = 64;
/// The smallest plate side an edge drag leaves, mm (the prototype's).
pub(crate) const MIN_SIDE: f64 = 10.0;
/// How near a coordinate snaps to the centreline, a section edge or another hole's centreline,
/// points.
const REACH: f64 = 7.0;

/// A length in mm: a number, or an expression of the design's parameters `vals`, read as the
/// features read it.
pub(crate) fn num(v: Option<&Value>, vals: &Vals) -> Option<f64> {
    let v = match v? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => Document::eval_as_features(vals, s, expr::Kind::Length).ok(),
        _ => None,
    }?;
    v.is_finite().then_some(v)
}

/// Whether the sketch may write over `v`: a number, or an expression of no parameters
/// (`"40 mm"`). One naming a parameter is the user's, changed in the properties only.
pub(crate) fn plain(v: &Value) -> bool {
    num(Some(v), &Vals::new()).is_some()
}

/// Why a drag or a typed dimension leaves a field alone.
pub(crate) fn driven() -> String {
    tr!("error.end_plate_dim_expression").into()
}

/// The params block of the plate being edited: the face plate's only while there is one.
pub(crate) fn plate_key(params: &Value, face: bool) -> &'static str {
    if face && params.get("face_plate").is_some() { "face_plate" } else { "plate" }
}

/// A plate's numbers: its outline, corner chamfer, edge and hole chamfers and thickness (mm).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Plate {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    pub corner: f64,
    pub top: f64,
    pub bottom: f64,
    pub hole_top: f64,
    pub hole_bottom: f64,
    pub t: f64,
}

pub(crate) fn plate(params: &Value, face: bool, vals: &Vals) -> Option<Plate> {
    let p = params.get(plate_key(params, face))?;
    let n = |key: &str| num(p.get(key), vals);
    let ch = |key: &str| num(p.get("chamfer").and_then(|c| c.get(key)), vals).unwrap_or(0.0).max(0.0);
    Some(Plate {
        x0: n("x0")?,
        x1: n("x1")?,
        y0: n("y0")?,
        y1: n("y1")?,
        corner: ch("corner"),
        top: ch("top"),
        bottom: ch("bottom"),
        hole_top: ch("hole_top"),
        hole_bottom: ch("hole_bottom"),
        t: n("thickness").unwrap_or(0.0).max(0.0),
    })
}

/// The plate's outline with its corners chamfered (the prototype's `octo`).
pub(crate) fn outline(p: &Plate) -> Vec<[f64; 2]> {
    let c = p.corner.min((p.x1 - p.x0) / 2.0).min((p.y1 - p.y0) / 2.0).max(0.0);
    let Plate { x0, x1, y0, y1, .. } = *p;
    if c > 0.0 {
        vec![[x0 + c, y0], [x1 - c, y0], [x1, y0 + c], [x1, y1 - c], [x1 - c, y1], [x0 + c, y1], [x0, y1 - c], [x0, y0 + c]]
    } else {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }
}

/// Where an edge chamfer `d` wide ends on the face: the outline moved in by `d` all round (a 45°
/// corner's cut shrinks by `d·(2 − √2)`). None when the plate is too small for it.
pub(crate) fn inset(p: &Plate, d: f64) -> Option<Vec<[f64; 2]>> {
    (d > 0.0 && p.x1 - p.x0 > 2.0 * d && p.y1 - p.y0 > 2.0 * d).then(|| {
        let corner = (p.corner - d * (2.0 - std::f64::consts::SQRT_2)).max(0.0);
        outline(&Plate { x0: p.x0 + d, x1: p.x1 - d, y0: p.y0 + d, y1: p.y1 - d, corner, ..*p })
    })
}

/// The plate's hole radius and slot length (centre to centre), mm, as the engine sizes them: the
/// end plate's hole is the bolt's clearance unless given, the face plate's its own, else the end
/// plate's; each with its own slot.
pub(crate) fn hole_size(params: &Value, face: bool, vals: &Vals) -> (f64, f64) {
    let key = plate_key(params, face);
    let bolt = num(params.get("bolt"), vals).unwrap_or(16.0);
    let end = num(params.pointer("/plate/hole"), vals).unwrap_or_else(|| solidcraft_engine::doc::end_plate::clearance(bolt));
    let d = if key == "face_plate" { num(params.pointer("/face_plate/hole"), vals).unwrap_or(end) } else { end };
    let slot = if key == "face_plate" { params.pointer("/face_plate/slot") } else { params.get("slot") };
    ((d / 2.0).max(0.0), num(slot, vals).unwrap_or(0.0).max(0.0))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Hole {
    pub x: f64,
    pub y: f64,
    pub vertical: bool,
}

/// The type's holes, shared by both plates; one that doesn't read is none, so numbers stay.
pub(crate) fn holes(params: &Value, vals: &Vals) -> Vec<Option<Hole>> {
    let all = params.get("holes").and_then(Value::as_array).into_iter().flatten().take(MAX_HOLES);
    let vertical = |h: &Value| h.get("vertical").and_then(Value::as_bool).unwrap_or(false);
    all.map(|h| Some(Hole { x: num(h.get("x"), vals)?, y: num(h.get("y"), vals)?, vertical: vertical(h) })).collect()
}

/// The slot direction Slot Direction shows: the holes' (they all turn together), or `fallback`
/// while there are none.
pub(crate) fn vertical(params: &Value, fallback: bool) -> bool {
    params.pointer("/holes/0").map_or(fallback, |h| h.get("vertical").and_then(Value::as_bool).unwrap_or(false))
}

/// The ends of a slot's centre segment (both the centre for a round hole).
pub(crate) fn slot_ends(h: &Hole, slot: f64) -> [[f64; 2]; 2] {
    let a = slot / 2.0;
    if h.vertical { [[h.x, h.y - a], [h.x, h.y + a]] } else { [[h.x - a, h.y], [h.x + a, h.y]] }
}

/// A hole's or slot's outline, mm.
pub(crate) fn slot_outline(h: &Hole, r: f64, slot: f64) -> Vec<[f64; 2]> {
    let [a, b] = slot_ends(h, slot);
    let turn = if h.vertical { FRAC_PI_2 } else { 0.0 };
    let mut pts = Vec::with_capacity(34);
    for (c, start) in [(b, turn - FRAC_PI_2), (a, turn + FRAC_PI_2)] {
        for k in 0..=16 {
            let t = start + PI * f64::from(k) / 16.0;
            pts.push([c[0] + r * t.cos(), c[1] + r * t.sin()]);
        }
    }
    pts
}

/// The section's loops from an inspect reply (plate mm).
pub(crate) fn section(inspect: Option<&Value>) -> Vec<Vec<[f64; 2]>> {
    let loops = inspect.and_then(|i| i.get("section")).and_then(Value::as_array).into_iter().flatten();
    loops.map(|l| l.as_array().into_iter().flatten().filter_map(|q| Some([q.get(0)?.as_f64()?, q.get(1)?.as_f64()?])).collect()).collect()
}

pub(crate) fn bounds(points: impl Iterator<Item = [f64; 2]>) -> Option<([f64; 2], [f64; 2])> {
    let (lo, hi) = points
        .fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), q| ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])]));
    lo.iter().chain(&hi).all(|v| v.is_finite()).then_some((lo, hi))
}

/// The section's box (the origin with none): its sides are its half-width and half-height.
fn section_box(section: &[Vec<[f64; 2]>]) -> ([f64; 2], [f64; 2]) {
    bounds(section.iter().flatten().copied()).unwrap_or(([0.0; 2], [0.0; 2]))
}

/// The section's edges.
fn edges(section: &[Vec<[f64; 2]>]) -> impl Iterator<Item = ([f64; 2], [f64; 2])> + '_ {
    section.iter().flat_map(|l| l.iter().copied().zip(l.iter().copied().cycle().skip(1)))
}

/// Whether the segment `a`–`b` passes through the section: it meets one of its edges (touching
/// a corner counts) or lies in its steel.
pub(crate) fn through(section: &[Vec<[f64; 2]>], a: [f64; 2], b: [f64; 2]) -> bool {
    let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        let c = (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]);
        if c.abs() < 1e-9 { 0.0 } else { c.signum() }
    };
    let overlap = |p: f64, q: f64, r: f64, s: f64| p.min(q) <= r.max(s) && r.min(s) <= p.max(q);
    let meets = |p: [f64; 2], q: [f64; 2]| {
        let (d1, d2) = (side(p, q, a), side(p, q, b));
        if d1 == 0.0 && d2 == 0.0 {
            // On one line: they meet where their spans overlap.
            return overlap(a[0], b[0], p[0], q[0]) && overlap(a[1], b[1], p[1], q[1]);
        }
        d1 * d2 <= 0.0 && side(a, b, p) * side(a, b, q) <= 0.0
    };
    let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    // Even-odd over every loop: inside the outline and outside its holes is steel.
    let inside =
        edges(section).filter(|(p, q)| (p[1] > mid[1]) != (q[1] > mid[1]) && mid[0] < p[0] + (mid[1] - p[1]) / (q[1] - p[1]) * (q[0] - p[0])).count()
            % 2
            == 1;
    inside || edges(section).any(|(p, q)| meets(p, q))
}

/// The nearest points of two slot centre segments, and how far apart they are (segments that
/// don't cross are nearest at an end of one of them).
fn closest(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> ([f64; 2], [f64; 2], f64) {
    let onto = |p: [f64; 2], [s, e]: [[f64; 2]; 2]| {
        let (dx, dy) = (e[0] - s[0], e[1] - s[1]);
        let l = dx * dx + dy * dy;
        let t = if l > 0.0 { (((p[0] - s[0]) * dx + (p[1] - s[1]) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
        [s[0] + t * dx, s[1] + t * dy]
    };
    let pairs = a.map(|p| (p, onto(p, b))).into_iter().chain(b.map(|q| (onto(q, a), q)));
    pairs.map(|(p, q)| (p, q, (q[0] - p[0]).hypot(q[1] - p[1]))).fold(([0.0; 2], [0.0; 2], f64::INFINITY), |m, c| if c.2 < m.2 { c } else { m })
}

/// The hole nearest hole `i`, edge to edge, whose shortest line to it doesn't pass through the
/// section: its index, the gap, the line's ends on the two slot centre segments and its length.
pub(crate) fn nearest_clear(
    all: &[Option<Hole>],
    slot: f64,
    r: f64,
    section: &[Vec<[f64; 2]>],
    i: usize,
) -> Option<(usize, f64, [f64; 2], [f64; 2], f64)> {
    let h = (*all.get(i)?)?;
    let mut best: Option<(usize, f64, [f64; 2], [f64; 2], f64)> = None;
    for (j, o) in all.iter().enumerate() {
        let Some(o) = o.filter(|_| j != i) else { continue };
        let (p, q, d) = closest(slot_ends(&h, slot), slot_ends(&o, slot));
        let gap = d - 2.0 * r;
        if d < 1e-6 || best.is_some_and(|b| gap >= b.1) || through(section, p, q) {
            continue;
        }
        best = Some((j, gap, p, q, d));
    }
    best
}

/// A dimension shown. `value` is what it measures, signed for `top`, `off`, `hx` and `hy` (shown
/// without the sign), from the points `from` to `to` (plate mm); its line runs along `line`. A
/// hole's dimension names the hole, and the way moving it makes the value larger (`away`; none
/// for `hx` and `hy`, which set its centre).
#[derive(Clone, Debug, PartialEq)]
pub struct Dim {
    pub key: &'static str,
    pub value: f64,
    pub from: [f64; 2],
    pub to: [f64; 2],
    pub line: [[f64; 2]; 2],
    pub hole: Option<usize>,
    pub away: [f64; 2],
}

/// Dimensions a typed sign keeps (the plate's top and centre, the hole's centre).
fn signed(key: &str) -> bool {
    matches!(key, "top" | "off" | "hx" | "hy")
}

/// The dimensions of the plate being edited (the prototype's): width `w` and height `h`, the
/// plate top above the section's `top`, its centre from the section's centreline `off`, the
/// corner chamfer `cor` (when there is one); the plate's hole size `dia` and slot centre to centre
/// `slot` (when slotted), on the selected hole or else the first; and for the selected hole `sel`:
/// its edge to the
/// nearest plate sides `ex` / `ey`, to the nearest section edges across `px` and up or down `py`
/// (edges its centrelines meet win), to the nearest hole the section doesn't stand between, edge
/// to edge `nh` and centre to centre `nc`, and its centre from the centreline `hx` and from the
/// section's top `hy`. `scale` (points a mm) sets how far the lines stand off.
pub fn dims(params: &Value, face: bool, section: &[Vec<[f64; 2]>], vals: &Vals, sel: Option<usize>, scale: f64) -> Vec<Dim> {
    let Some(p) = plate(params, face, vals) else { return Vec::new() };
    let k = 1.0 / scale.max(1e-6);
    let (lo, hi) = section_box(section);
    let hd = hi[1];
    let cx = (p.x0 + p.x1) / 2.0;
    let d = |key, value, from, to, line| Dim { key, value, from, to, line, hole: None, away: [0.0; 2] };
    let (below, left) = (p.y0.min(lo[1]) - 34.0 * k, p.x0.min(lo[0]) - 34.0 * k);
    let (right, above) = (p.x1.max(hi[0]) + 34.0 * k, p.y1.max(hd) + 34.0 * k);
    let mut out = vec![
        d("w", p.x1 - p.x0, [p.x0, p.y0], [p.x1, p.y0], [[p.x0, below], [p.x1, below]]),
        d("h", p.y1 - p.y0, [p.x0, p.y0], [p.x0, p.y1], [[left, p.y0], [left, p.y1]]),
        d("top", p.y1 - hd, [hi[0], hd], [p.x1, p.y1], [[right, hd], [right, p.y1]]),
        d("off", cx, [0.0, hd], [cx, p.y1], [[0.0, above], [cx, above]]),
    ];
    let c = p.corner.min((p.x1 - p.x0) / 2.0).min((p.y1 - p.y0) / 2.0);
    if c > 0.0 {
        let at = [p.x1 - c / 2.0, p.y1 - c / 2.0];
        out.push(d("cor", p.corner, at, at, [at, [p.x1 + 14.0 * k, p.y1 + 14.0 * k]]));
    }
    let all = holes(params, vals);
    let shown = sel.or_else(|| all.iter().position(Option::is_some));
    let Some((i, h)) = shown.and_then(|i| Some((i, (*all.get(i)?)?))) else { return out };
    let (r, slot) = hole_size(params, face, vals);
    let hd_ = |key, value, from, to, line, away| Dim { key, value, from, to, line, hole: Some(i), away };
    // The slot's half-extents, and which plate sides are nearer.
    let (ex, ey) = (r + if h.vertical { 0.0 } else { slot / 2.0 }, r + if h.vertical { slot / 2.0 } else { 0.0 });
    let right_side = p.x1 - (h.x + ex) <= (h.x - ex) - p.x0;
    let top_side = p.y1 - (h.y + ey) <= (h.y - ey) - p.y0;
    let (sx, sy) = (if right_side { 1.0 } else { -1.0 }, if top_side { 1.0 } else { -1.0 });
    // The size: a leader from the hole's edge towards the plate's middle; the slot's centres,
    // set off beside the slot.
    let [a, b] = slot_ends(&h, slot);
    let edge = [b[0] - sx * r * FRAC_1_SQRT_2, b[1] - sy * r * FRAC_1_SQRT_2];
    out.push(hd_("dia", 2.0 * r, edge, edge, [edge, [edge[0] - sx * 16.0 * k, edge[1] - sy * 16.0 * k]], [0.0; 2]));
    if slot > 0.0 {
        let off = [if h.vertical { -sx * (r + 14.0 * k) } else { 0.0 }, if h.vertical { 0.0 } else { -sy * (r + 14.0 * k) }];
        out.push(hd_("slot", slot, a, b, [[a[0] + off[0], a[1] + off[1]], [b[0] + off[0], b[1] + off[1]]], [0.0; 2]));
    }
    if sel != Some(i) {
        return out;
    }
    let (a, b) = (h.x + sx * ex, if right_side { p.x1 } else { p.x0 });
    out.push(hd_("ex", sx * (b - a), [a, h.y], [b, h.y], [[a, h.y], [b, h.y]], [-sx, 0.0]));
    let (a, b) = (h.y + sy * ey, if top_side { p.y1 } else { p.y0 });
    out.push(hd_("ey", sy * (b - a), [h.x, a], [h.x, b], [[h.x, a], [h.x, b]], [0.0, -sy]));
    // The section edge nearest across (an upright one) and up or down (a level one): the edges
    // the hole's centreline meets first, then any; only edges wholly to one side of the hole.
    let nearest = |across: bool| {
        let (u, v, half) = if across { (0, 1, ex) } else { (1, 0, ey) };
        let (c, along) = ([h.x, h.y][u], [h.x, h.y][v]);
        let mut best: Option<(f64, f64, f64, f64)> = None;
        for (q, s) in edges(section).filter(|(q, s)| (q[u] - s[u]).abs() < 1e-6) {
            let e = q[u];
            let gap = if e >= c + half {
                e - c - half
            } else if e <= c - half {
                c - half - e
            } else {
                continue;
            };
            let (lo, hi) = (q[v].min(s[v]), q[v].max(s[v]));
            let score = gap + if (lo..=hi).contains(&along) { 0.0 } else { 1e6 };
            if best.is_none_or(|b| score < b.0) {
                best = Some((score, e, if e > c { 1.0 } else { -1.0 }, along.clamp(lo, hi)));
            }
        }
        best
    };
    if let Some((_, e, dir, foot)) = nearest(true) {
        let (a, at) = (h.x + dir * ex, h.y - sy * 20.0 * k);
        out.push(hd_("px", dir * (e - a), [a, h.y], [e, foot], [[a, at], [e, at]], [-dir, 0.0]));
    }
    if let Some((_, e, dir, foot)) = nearest(false) {
        let (a, at) = (h.y + dir * ey, h.x - sx * 20.0 * k);
        out.push(hd_("py", dir * (e - a), [h.x, a], [foot, e], [[at, a], [at, e]], [0.0, -dir]));
    }
    if let Some((_, gap, p0, q0, dist)) = nearest_clear(&all, slot, r, section, i) {
        let u = [(q0[0] - p0[0]) / dist, (q0[1] - p0[1]) / dist];
        if gap > 0.0 {
            let (a, b) = ([p0[0] + u[0] * r, p0[1] + u[1] * r], [q0[0] - u[0] * r, q0[1] - u[1] * r]);
            out.push(hd_("nh", gap, a, b, [a, b], [-u[0], -u[1]]));
        }
        // Centre to centre, set off to the side away from the section.
        let n = [-u[1], u[0]];
        let mid = [(p0[0] + q0[0]) / 2.0, (p0[1] + q0[1]) / 2.0];
        let out_side = if (mid[0] + n[0]).hypot(mid[1] + n[1]) >= (mid[0] - n[0]).hypot(mid[1] - n[1]) { 1.0 } else { -1.0 };
        let off = out_side * (r + 16.0 * k);
        let line = [[p0[0] + n[0] * off, p0[1] + n[1] * off], [q0[0] + n[0] * off, q0[1] + n[1] * off]];
        out.push(hd_("nc", dist, p0, q0, line, [-u[0], -u[1]]));
    }
    let at = h.y - sy * (ey + 26.0 * k);
    out.push(hd_("hx", h.x, [0.0, h.y], [h.x, h.y], [[0.0, at], [h.x, at]], [0.0; 2]));
    let at = h.x - sx * (ex + 62.0 * k);
    out.push(hd_("hy", h.y - hd, [h.x.clamp(lo[0], hi[0]), hd], [h.x, h.y], [[at, hd], [at, h.y]], [0.0; 2]));
    out
}

/// Write each `(pointer, mm)` where there is a value already and every one of them is [`plain`]:
/// whether it did (else nothing changes).
pub(crate) fn put_all(v: &mut Value, fields: &[(String, f64)]) -> bool {
    if !fields.iter().all(|(ptr, _)| v.pointer(ptr).is_some_and(plain)) {
        return false;
    }
    for (ptr, x) in fields {
        if let Some(slot) = v.pointer_mut(ptr) {
            *slot = json!(mm(*x));
        }
    }
    true
}

fn put(v: &mut Value, ptr: &str, x: f64) -> bool {
    put_all(v, &[(ptr.to_string(), x)])
}

/// Move the plate being edited by `dx`, `dy` (mm): false when an expression drives its outline.
pub(crate) fn shift(params: &mut Value, face: bool, dx: f64, dy: f64, vals: &Vals) -> bool {
    let (Some(p), key) = (plate(params, face, vals), plate_key(params, face)) else { return false };
    let f = |field: &str, v: f64| (format!("/{key}/{field}"), v);
    put_all(params, &[f("x0", p.x0 + dx), f("x1", p.x1 + dx), f("y0", p.y0 + dy), f("y1", p.y1 + dy)])
}

/// Set dimension `dim` to `value` (mm; a signed one keeps its side unless `value` is negative).
/// `w` keeps the plate's centre, `h` its top; `top` and `off` move the whole plate; `cor` sets the
/// corner chamfer; `dia` and `slot` the plate's hole size and slot; a hole's moves that hole. A plate left under 1 mm, a value out of range, or one
/// on a field an expression of parameters drives is refused and the parameters stay as they were.
pub fn apply_dim(params: &mut Value, face: bool, dim: &Dim, value: f64, vals: &Vals) -> Result<(), String> {
    if !value.is_finite() || value.abs() > 1e6 {
        return Err(tr!("error.end_plate_dim_large").into());
    }
    if matches!(dim.key, "w" | "h" | "nc" | "dia" | "slot") && value <= 0.0 {
        return Err(tr!("error.end_plate_dim_positive").into());
    }
    if !signed(dim.key) && value < 0.0 {
        return Err(tr!("error.end_plate_dim_negative").into());
    }
    let Some(p) = plate(params, face, vals) else { return Err(tr!("error.end_plate_dim_positive").into()) };
    let target = if signed(dim.key) && dim.value < 0.0 { -value } else { value };
    let change = target - dim.value;
    let key = plate_key(params, face);
    let f = |field: &str, v: f64| (format!("/{key}/{field}"), v);
    let mut out = params.clone();
    let hole = dim.hole.and_then(|i| Some((i, (*holes(params, vals).get(i)?)?)));
    let written = match (dim.key, hole) {
        ("w", _) => {
            let c = (p.x0 + p.x1) / 2.0;
            put_all(&mut out, &[f("x0", c - target / 2.0), f("x1", c + target / 2.0)])
        }
        ("h", _) => put_all(&mut out, &[f("y0", p.y1 - target)]),
        ("top", _) => shift(&mut out, face, 0.0, change, vals),
        ("off", _) => shift(&mut out, face, change, 0.0, vals),
        ("cor", _) => {
            let free = out.pointer(&format!("/{key}/chamfer/corner")).is_none_or(plain);
            if free {
                set_field(&mut out, face, "corner", json!(mm(target)));
            }
            free
        }
        ("dia" | "slot", _) => {
            // The face plate's own, else the end plate's hole and the type's slot.
            let own = key == "face_plate";
            let at = match dim.key {
                "dia" => format!("/{key}/hole"),
                _ if own => "/face_plate/slot".into(),
                _ => "/slot".into(),
            };
            let free = out.pointer(&at).is_none_or(plain);
            if free {
                set_field(&mut out, own, if dim.key == "dia" { "hole" } else { "slot" }, json!(mm(target)));
            }
            free
        }
        ("hx", Some((i, _))) => put(&mut out, &format!("/holes/{i}/x"), target),
        ("hy", Some((i, _))) => put(&mut out, &format!("/holes/{i}/y"), dim.from[1] + target),
        (_, Some((i, h))) => {
            // Only the axes the hole moves along are written.
            let moved = [(0, "x", h.x), (1, "y", h.y)].into_iter().filter(|(a, ..)| dim.away[*a] != 0.0);
            let fields: Vec<(String, f64)> = moved.map(|(a, name, at)| (format!("/holes/{i}/{name}"), at + dim.away[a] * change)).collect();
            put_all(&mut out, &fields)
        }
        _ => return Err(tr!("error.end_plate_dim_large").into()),
    };
    if !written {
        return Err(driven());
    }
    if plate(&out, face, vals).is_none_or(|q| q.x1 - q.x0 < 1.0 || q.y1 - q.y0 < 1.0) {
        return Err(tr!("error.end_plate_dim_positive").into());
    }
    *params = out;
    Ok(())
}

/// The Edit Plate window's Snap switch: no snapping, 1 mm or 5 mm (0.1" or 0.5" in an inch
/// design).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Grid {
    None,
    Fine,
    #[default]
    Coarse,
}

impl Grid {
    /// In the switch's order.
    pub(crate) const ALL: [Grid; 3] = [Grid::None, Grid::Fine, Grid::Coarse];

    /// The grid step, mm: none for no snapping.
    pub(crate) fn step(self, inch: bool) -> Option<f64> {
        match (self, inch) {
            (Grid::None, _) => None,
            (Grid::Fine, false) => Some(1.0),
            (Grid::Coarse, false) => Some(5.0),
            (Grid::Fine, true) => Some(2.54),
            (Grid::Coarse, true) => Some(12.7),
        }
    }
}

/// Where drags and new holes land: within [`REACH`] points of the centreline (0), a side of the
/// section or one of `others` it snaps there, else to the `grid`. With no grid (Snap: None, or
/// Alt held) nothing snaps.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Snap {
    lo: [f64; 2],
    hi: [f64; 2],
    reach: f64,
    grid: Option<f64>,
}

impl Snap {
    pub(crate) fn new(section: &[Vec<[f64; 2]>], scale: f64, grid: Option<f64>) -> Snap {
        let (lo, hi) = section_box(section);
        Snap { lo, hi, reach: REACH / scale.max(1e-6), grid: grid.filter(|g| *g > 0.0) }
    }

    /// `v` along `axis` (0 x, 1 y) snapped.
    pub(crate) fn at(&self, v: f64, axis: usize, others: impl IntoIterator<Item = f64>) -> f64 {
        if self.grid.is_none() {
            return v;
        }
        let fixed = [0.0, self.lo[axis.min(1)], self.hi[axis.min(1)]];
        others.into_iter().chain(fixed).find(|c| (v - c).abs() < self.reach).unwrap_or_else(|| self.step(v))
    }

    /// A whole number of grid steps nearest `v` (a move of the whole plate).
    pub(crate) fn step(&self, v: f64) -> f64 {
        self.grid.map_or(v, |g| (v / g).round() * g)
    }
}

/// Where a hole goes at `at` (plate mm), snapped, with `skip`'s own centre left out of what it
/// snaps to.
pub(crate) fn snap_hole(params: &Value, vals: &Vals, snap: &Snap, at: [f64; 2], skip: Option<usize>) -> [f64; 2] {
    let others: Vec<Hole> = holes(params, vals).into_iter().enumerate().filter(|(i, _)| Some(*i) != skip).filter_map(|(_, h)| h).collect();
    [snap.at(at[0], 0, others.iter().map(|h| h.x)), snap.at(at[1], 1, others.iter().map(|h| h.y))]
}

/// Add a hole at `at` (plate mm), slotted `vertical`: its index, none past the cap.
pub(crate) fn add_hole(params: &mut Value, at: [f64; 2], vertical: bool) -> Option<usize> {
    let m = params.as_object_mut()?;
    let holes = m.entry("holes").or_insert_with(|| json!([]));
    if !holes.is_array() {
        *holes = json!([]);
    }
    let holes = holes.as_array_mut()?;
    if holes.len() >= MAX_HOLES {
        return None;
    }
    holes.push(json!({"x": mm(at[0]), "y": mm(at[1]), "vertical": vertical}));
    Some(holes.len() - 1)
}

/// Mirror holes: a copy across the section's vertical centreline of every hole off it that has
/// none yet (within 0.5 mm). How many it added.
pub(crate) fn mirror_holes(params: &mut Value, vals: &Vals) -> usize {
    let all: Vec<Hole> = holes(params, vals).into_iter().flatten().collect();
    let mut add: Vec<Hole> = Vec::new();
    for h in &all {
        let mirrored = |o: &Hole| (o.x + h.x).abs() < 0.5 && (o.y - h.y).abs() < 0.5;
        if h.x.abs() > 0.01 && !all.iter().chain(&add).any(mirrored) {
            add.push(Hole { x: -h.x, ..*h });
        }
    }
    add.iter().take_while(|h| add_hole(params, [h.x, h.y], h.vertical).is_some()).count()
}

/// Centre plate: the plate being edited centred on the section's vertical centreline. Refused
/// when it is centred already, or an expression drives its outline.
pub(crate) fn centre_plate(params: &mut Value, face: bool, vals: &Vals) -> Result<(), String> {
    let p = plate(params, face, vals).ok_or_else(driven)?;
    let dx = -(p.x0 + p.x1) / 2.0;
    if dx.abs() < 1e-6 {
        return Err(tr!("error.end_plate_centred").into());
    }
    if shift(params, face, dx, 0.0, vals) { Ok(()) } else { Err(driven()) }
}

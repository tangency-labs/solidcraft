//! What a weld-on part looks like before it is placed: its side view with its dimensions and its view from above for the panel, and
//! the see-through part at the pointer. Read from [`build::made`]; no body is made and no command runs.

use cad_geom::det::DetMath;
use cad_geom::point_layout::circle;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::joints::{frame_of, transform_mismatch};
use solidcraft_doc::thread_forms::ThreadItem;
use solidcraft_doc::weld::{Outside, Under};
use solidcraft_doc::weld_on::Layout;
use solidcraft_doc::weld_stud::{StudProcess, proposed_collar};
use solidcraft_doc::{IDENTITY, Mat, ModelState, apply_point, apply_vector, mat_inverse};
use solidcraft_kernel::threads as kernel_threads;

use super::build::{Block, Ends, Slab, Tab};
use super::{Dims, Made, Solid, WeldKind, What, build, seat, weld};

/// Two sizes closer than this are one, mm.
const SAME: f64 = 1e-6;
/// The depth of an outside and of an inside thread, in pitches (ISO 724: d3 = d - 1.22687 P, D1 = D - 1.08253 P).
const DEEP: [f64; 2] = [0.613_43, 0.541_27];
/// The corners a round piece of the see-through part is drawn with.
const ROUND: usize = 24;
/// The corners a circle has in the view from above: with a quarter of them in each quarter turn it is as wide as it is drawn.
const CIRCLE: usize = 48;

/// A weld-on part as the panel asks for it, all in mm.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeldPartAsked {
    /// The kind's id in `weld.part.library`.
    pub kind: String,
    /// The listed size.
    pub size: Option<String>,
    /// The typed dimensions, by key.
    pub typed: std::collections::BTreeMap<String, f64>,
    /// The name of a typed thread.
    pub thread_name: Option<String>,
    /// The length, for a part that has one.
    pub length: Option<f64>,
    /// How it is set out, as `weld.part.place` takes `layout`.
    pub layout: Option<Value>,
}

impl WeldPartAsked {
    fn made(&self) -> Option<(&'static WeldKind, Dims, Made)> {
        let k = super::kind(&self.kind)?;
        let d = super::dims(k, self.size.as_deref(), &self.typed, self.length).ok()?;
        let m = build::made(k, &d).ok()?;
        Some((k, d, m))
    }
}

/// What a piece of the side view is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeldPartInk {
    /// The part.
    Part,
    /// The plate it stands on.
    Plate,
    /// Its weld.
    Weld,
}

/// One dimension of the side view.
#[derive(Clone, Debug, PartialEq)]
pub struct WeldPartDim {
    /// Its key in `weld.part.library`.
    pub key: &'static str,
    /// Its value, mm.
    pub mm: f64,
    /// It is a diameter.
    pub round: bool,
    /// The thread's name, which stands in the place of the value.
    pub thread: Option<String>,
    /// From left to right, or from below upwards, (x, z).
    pub from: [f64; 2],
    /// Where it ends.
    pub to: [f64; 2],
    /// Which line it is on, counted from 1 away from the part: above it or on its left, negative below it or on its right.
    /// No two on one line lie beside the same stretch of the part.
    pub lane: i32,
}

/// A weld-on part from the side on a piece of plate, (x, z) in mm, z = 0 on the plate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeldPartOutline {
    /// Convex pieces, in the order they are drawn.
    pub pieces: Vec<(WeldPartInk, Vec<[f64; 2]>)>,
    /// Lines on the part: its steps, its thread, the edge of a hexagon.
    pub lines: Vec<[[f64; 2]; 2]>,
    /// Hidden lines: a bore.
    pub hidden: Vec<[[f64; 2]; 2]>,
    /// Its dimensions.
    pub dims: Vec<WeldPartDim>,
    /// The part from above.
    pub top: WeldPartTop,
}

/// A weld-on part from above, (x, y) in mm: x is the side view's, y points up in the picture.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeldPartTop {
    /// Convex pieces in the order they are drawn: the plate, the weld, the part, and the plate again where one sees through it.
    /// Neighbours of one ink have one outline round them all.
    pub pieces: Vec<(WeldPartInk, Vec<[f64; 2]>)>,
    /// The edges seen within its outline: its steps, bends and bores, and its thread, round three quarters.
    pub lines: Vec<[[f64; 2]; 2]>,
    /// Hidden lines: what is narrower than something above it.
    pub hidden: Vec<[[f64; 2]; 2]>,
}

/// The side view of the part `asked`; `None` while its dimensions make no part.
#[must_use]
pub fn weld_part_outline(asked: &WeldPartAsked) -> Option<WeldPartOutline> {
    let (k, d, m) = asked.made()?;
    Some(side_view(k, &d, &m, asked.thread_name.as_deref()))
}

/// The cylinders of a turned outline, from below: [radius, from z, to z].
fn stack(outline: &[[f64; 2]]) -> Vec<[f64; 3]> {
    let sides = outline.iter().zip(outline.iter().skip(1));
    sides.filter(|(a, b)| (a[0] - b[0]).abs() < SAME && a[0] > SAME && b[1] > a[1] + SAME).map(|(a, b)| [a[0], a[1], b[1]]).collect()
}

fn rect(x: [f64; 2], z: [f64; 2]) -> Vec<[f64; 2]> {
    vec![[x[0], z[0]], [x[1], z[0]], [x[1], z[1]], [x[0], z[1]]]
}

/// A line across the part at `z`, `x` to both sides of its middle.
fn across(x: f64, z: f64) -> [[f64; 2]; 2] {
    [[-x, z], [x, z]]
}

/// The two lines up the part, `x` from its middle.
fn both_sides(x: f64, z: [f64; 2]) -> [[[f64; 2]; 2]; 2] {
    [-x, x].map(|x| [[x, z[0]], [x, z[1]]])
}

/// Where a dimension's line goes.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Above,
    Below,
    Right,
}

/// The side view while it is drawn up.
#[derive(Default)]
struct Drawing {
    out: WeldPartOutline,
    placed: Vec<(Place, WeldPartDim)>,
}

impl Drawing {
    fn wide(&mut self, place: Place, key: &'static str, x: [f64; 2], z: f64, round: bool) {
        self.placed.push((place, WeldPartDim { key, mm: x[1] - x[0], round, thread: None, from: [x[0], z], to: [x[1], z], lane: 0 }));
    }

    fn high(&mut self, key: &'static str, x: f64, z: [f64; 2]) {
        let dim = WeldPartDim { key, mm: z[1] - z[0], round: false, thread: None, from: [x, z[0]], to: [x, z[1]], lane: 0 };
        self.placed.push((Place::Right, dim));
    }

    /// The pieces' least and greatest `axis` (0: x, 1: z).
    fn span(&self, axis: usize) -> [f64; 2] {
        let all = self.out.pieces.iter().flat_map(|(_, piece)| piece).map(|p| p[axis]);
        all.fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], v| [low.min(v), high.max(v)])
    }

    /// Gives every dimension its line: the shortest nearest the part, one that lies beside another farther out.
    fn finish(mut self) -> WeldPartOutline {
        self.placed.sort_by(|a, b| a.1.mm.total_cmp(&b.1.mm));
        let mut taken: Vec<(Place, i32, [f64; 2])> = Vec::new();
        for (place, mut dim) in self.placed {
            let axis = usize::from(place == Place::Right);
            let [a, b] = [dim.from[axis], dim.to[axis]];
            let free = |lane: &i32| !taken.iter().any(|(p, l, [c, d])| *p == place && l == lane && a < d - SAME && b > c + SAME);
            let lane = (1..).find(free).unwrap_or(1);
            taken.push((place, lane, [a, b]));
            dim.lane = if place == Place::Above { lane } else { -lane };
            self.out.dims.push(dim);
        }
        self.out
    }
}

fn side_view(k: &WeldKind, d: &Dims, m: &Made, thread_name: Option<&str>) -> WeldPartOutline {
    let mut v = Drawing::default();
    match &m.solid {
        Solid::Turned { outline, bore } => side_of_turned(&mut v, k, d, m, outline, *bore),
        Solid::Prism { sides, af, h, bore, flange, pilot } => {
            side_of_nut(&mut v, m, [("af", false), ("flange_d", true)], [*af, *h, *bore], *sides, *flange, *pilot);
        }
        // (across its long side: how wide its flange is does not show)
        Solid::Oval { flange: [long, _, high], od, h, bore } => {
            side_of_nut(&mut v, m, [("od", true), ("flange_l", false)], [*od, *h, *bore], 0, Some([*long, *high]), None);
        }
        Solid::Tab(tab) => side_of_tab(&mut v, m, tab),
        Solid::Block(block) => side_of_block(&mut v, m, block),
        Solid::Slab(slab) => side_of_slab(&mut v, k, m, slab),
    }
    // (a coarse thread for plastic has no core or pitch in any source: slanted strokes stand for it)
    if let ("stud_fir" | "stud_fir_tip", Some(dia), Some(foot), Some(high)) = (k.id, d.get("d"), d.get("foot_h"), m.len) {
        let step = dia / 3.0;
        let strokes = (1..60).map(|i| foot + step * f64::from(i)).take_while(|z| z + step < high);
        v.out.lines.extend(strokes.map(|z| [[-dia / 2.0, z], [dia / 2.0, z + step]]));
    }
    if let Some((dia, pitch)) = m.thread {
        let name = thread_name.map(str::to_owned).or_else(|| kernel_threads::write_size(ThreadItem::IsoMetricCoarse, dia, pitch).ok());
        let threaded = |dim: &WeldPartDim| matches!(dim.key, "d" | "bore") && (dim.mm - dia).abs() < SAME;
        if let Some((_, dim)) = v.placed.iter_mut().find(|(_, dim)| threaded(dim)) {
            dim.thread = name;
        }
    }
    let ([left, right], [low, high]) = (v.span(0), v.span(1));
    // (where a tab bends up it has no weld outside)
    let (foot, bends) = match &m.solid {
        Solid::Tab(tab) => (tab.foot, [tab.both, true]),
        Solid::Block(block) => ([-block.size[0] / 2.0, block.size[0] / 2.0], [false; 2]),
        Solid::Slab(slab) => (ends_of(slab), [false; 2]),
        _ => ([-m.foot / 2.0, m.foot / 2.0], [false; 2]),
    };
    let size = (right - left).max(high - low);
    let ring = welded(&mut v, k, m, (foot, bends), 0.04 * size);

    // the plate, as much of it as the picture needs, with the hole for what stands or goes through it
    let through = match &m.solid {
        Solid::Turned { outline, .. } => {
            let sunk = outline.iter().filter(|p| p[1] < -SAME).fold(0.0_f64, |r, p| r.max(p[0]));
            // (a nut without a pilot lies over the hole for its screw)
            let screw = m.thread.filter(|_| k.what == What::Nut).map_or(0.0, |(dia, _)| dia / 2.0);
            sunk.max(screw)
        }
        Solid::Prism { bore, pilot, .. } => pilot.map_or(*bore, |p| p[0]) / 2.0,
        Solid::Oval { bore, .. } => bore / 2.0,
        Solid::Slab(slab) if k.what == What::Nut => slab.pilot.map_or(slab.bore, |p| p[0]) / 2.0,
        Solid::Tab(_) | Solid::Block(_) | Solid::Slab(_) => 0.0,
    };
    let sink = if k.what == What::Nut { -low } else { 0.0 };
    let (half, thick) = ((1.6 * right.max(-left)).max(0.35 * size), (0.15 * size).max(1.5 * sink));
    let plates = if through > SAME { vec![[-half, -through], [through, half]] } else { vec![[-half, half]] };
    let plates = plates.into_iter().map(|x| (WeldPartInk::Plate, rect(x, [-thick, 0.0])));
    v.out.pieces.splice(0..0, plates);
    v.out.top = top_view(m, ring, half);
    match (k.id, d.get("d"), m.len.zip(d.get("head_h"))) {
        ("nut_hexagon_lock", ..) => squeezed(&mut v.out.top),
        ("pin_cup_insulated", Some(dia), Some((len, head))) => insulated(&mut v.out, *dia, len - head),
        _ => {}
    }
    v.finish()
}

/// The thread of a locking nut from above: pressed in at three places. How much is in no source, so it is a sign of it, larger than life;
/// the solid has the round bore.
fn squeezed(top: &mut WeldPartTop) {
    const IN: f64 = 0.72;
    // (the plate seen through the bore is drawn last)
    let Some((WeldPartInk::Plate, bore)) = top.pieces.last_mut() else { return };
    let ways = corners([0.0; 2], 1.0, 3, 90.0);
    for p in bore {
        let far = cad_geom::det::hypot(p[0], p[1]);
        let out = ways.iter().map(|way| p[0] * way[0] + p[1] * way[1]).fold(0.0, f64::max);
        if out > IN * far {
            *p = p.map(|x| x * IN * far / out);
        }
    }
}

/// The insulation of a cup head pin: a sleeve on the upper half of its shank and paper under the head, which begins at `under`. Makers name
/// both and give no sizes: signs of them, without dimensions and not in the solid.
fn insulated(out: &mut WeldPartOutline, dia: f64, under: f64) {
    let (low, high) = (0.5 * under, 0.97 * under);
    let paper = 3.0 * dia;
    out.lines.extend(both_sides(dia, [low, high]));
    out.lines.extend([across(dia, low), across(paper, high)]);
    out.lines.extend(both_sides(paper, [high, under]));
    out.top.hidden.extend(closed(&round([0.0; 2], dia)));
}

fn side_of_turned(v: &mut Drawing, k: &WeldKind, d: &Dims, m: &Made, outline: &[[f64; 2]], bore: Option<[f64; 2]>) {
    let stack = stack(outline);
    let has = |key: &str| d.get(key).copied().filter(|size| *size > 0.0);
    v.out.pieces.extend(stack.iter().map(|&[r, from, to]| (WeldPartInk::Part, rect([-r, r], [from, to]))));
    v.out.lines.extend(stack.iter().zip(stack.iter().skip(1)).map(|(a, b)| across(a[0].max(b[0]), a[2])));
    let (Some(first), Some(last)) = (stack.first(), stack.last()) else { return };
    let (low, high) = (first[1], last[2]);
    if let Some([dia, deep]) = bore {
        // (a nut's goes right through)
        let deep = deep.min(high - low);
        v.out.hidden.extend(both_sides(dia / 2.0, [high - deep, high]));
        if deep < high - low - SAME {
            v.out.hidden.push(across(dia / 2.0, high - deep));
        }
        v.wide(Place::Above, if has("bore").is_some() { "bore" } else { "d" }, [-dia / 2.0, dia / 2.0], high, true);
        if has("bore_l").is_some() {
            v.high("bore_l", last[0], [high - deep, high]);
        }
    }
    // (a closed nut's hole comes up from the plate, a little deeper than its thread)
    if let Some(&[r, deep]) = outline.last().filter(|p| p[0] > SAME) {
        v.out.hidden.extend(both_sides(r, [0.0, deep]));
        v.out.hidden.push(across(r, deep));
        v.wide(Place::Below, "d", [-r, r], 0.0, true);
        v.high("bore_l", first[0], m.thread_from_to);
    }
    if let Some((dia, pitch)) = m.thread {
        let line = both_sides(dia / 2.0 - DEEP[usize::from(m.inside)] * pitch, m.thread_from_to);
        if m.inside {
            v.out.hidden.extend(line);
        } else {
            v.out.lines.extend(line);
            // (where it begins on the plate or at the end the outline is the line already)
            if m.thread_from_to[0] > low + SAME {
                v.out.lines.push(across(dia / 2.0, m.thread_from_to[0]));
            }
            // (a screw hung in its hole may be plain above its thread)
            if k.what == What::Screw && m.thread_from_to[1] < -SAME {
                v.out.lines.push(across(dia / 2.0, m.thread_from_to[1]));
            }
        }
    }

    // each width once, the one at the top above the part and the others below it
    let mut told: Vec<f64> = Vec::new();
    let widths = [("d", None), ("head_d", Some("head_h")), ("flange_d", Some("flange_h")), ("collar_d", Some("collar_h")), ("foot", Some("foot_h"))];
    let widths = widths.into_iter().chain([("od", None), ("pilot_d", Some("pilot_h"))]);
    for (key, height) in widths {
        let Some(r) = has(key).map(|wide| wide / 2.0) else { continue };
        let Some([_, from, to]) = stack.iter().rev().find(|s| (s[0] - r).abs() < SAME) else { continue };
        let named = v.placed.iter().any(|(_, dim)| dim.key == key);
        if named || told.iter().any(|t| (t - r).abs() < SAME) {
            continue;
        }
        told.push(r);
        if bore.is_none() && (last[0] - r).abs() < SAME {
            v.wide(Place::Above, key, [-r, r], high, true);
        } else {
            v.wide(Place::Below, key, [-r, r], *from, true);
        }
        if let Some(height) = height.filter(|height| has(height).is_some()) {
            v.high(height, r, [*from, *to]);
        }
    }
    if k.what != What::Screw
        && let Some(under) = has("under")
    {
        v.high("under", first[0], [0.0, under]);
    }
    match m.len {
        // (a screw under its head is measured from its end, a stud welded with tip ignition from where its tip was)
        Some(len) if low < -SAME => v.high("len", first[0], [low, low + len]),
        Some(len) => v.high("len", last[0], [high - len, high]),
        None => v.high("height", last[0], [low.max(0.0), high]),
    }
}

/// `names`: the keys of the nut's width and its flange's, each with whether it is a diameter.
fn side_of_nut(
    v: &mut Drawing,
    m: &Made,
    names: [(&'static str, bool); 2],
    [af, h, bore]: [f64; 3],
    sides: u32,
    flange: Option<[f64; 2]>,
    pilot: Option<[f64; 2]>,
) {
    let [(nut, nut_round), (disc, disc_round)] = names;
    let from = flange.map_or(0.0, |f| f[1]);
    let low = pilot.map_or(0.0, |p| -p[1]);
    if let Some([wide, high]) = flange {
        v.out.pieces.push((WeldPartInk::Part, rect([-wide / 2.0, wide / 2.0], [0.0, high])));
        v.out.lines.push(across(wide / 2.0, high));
        v.wide(Place::Below, disc, [-wide / 2.0, wide / 2.0], 0.0, disc_round);
        v.high("flange_h", wide / 2.0, [0.0, high]);
    }
    if let Some([wide, deep]) = pilot {
        v.out.pieces.push((WeldPartInk::Part, rect([-wide / 2.0, wide / 2.0], [-deep, 0.0])));
        v.out.lines.push(across(wide / 2.0, 0.0));
        v.wide(Place::Below, "pilot_d", [-wide / 2.0, wide / 2.0], -deep, true);
        v.high("pilot_h", wide / 2.0, [-deep, 0.0]);
    }
    v.out.pieces.push((WeldPartInk::Part, rect([-af / 2.0, af / 2.0], [from, h])));
    if sides == 6 {
        v.out.lines.push([[0.0, from], [0.0, h]]);
    }
    v.out.hidden.extend(both_sides(bore / 2.0, [low, h]));
    let dia = m.thread.map_or(bore, |(dia, _)| dia);
    if let Some((_, pitch)) = m.thread {
        // (the hole is as wide as its thread, or as the core it is made with)
        let other = if bore < dia - SAME { dia / 2.0 } else { dia / 2.0 - DEEP[1] * pitch };
        v.out.hidden.extend(both_sides(other, [low, h]));
    }
    v.wide(Place::Above, "d", [-dia / 2.0, dia / 2.0], h, true);
    v.wide(Place::Above, nut, [-af / 2.0, af / 2.0], h, nut_round);
    v.high("height", af / 2.0, [low, h]);
}

/// The convex pieces of a tab for the picture and the see-through part: corners (x, z), each with how wide the tab is there.
fn tab_pieces(tab: &Tab) -> Vec<Vec<([f64; 2], f64)>> {
    /// The pieces a bend is drawn in.
    const BEND: u32 = 6;
    let (t, long, from) = (tab.t, tab.long, tab.long - tab.tab_l);
    let bar = |side: Vec<[f64; 2]>, wide: f64| -> Vec<([f64; 2], f64)> { side.into_iter().map(|p| (p, wide)).collect() };
    let mut out = vec![bar(rect(tab.foot, [0.0, t]), tab.wide)];
    let whole = if tab.leaning { std::f64::consts::FRAC_PI_4 } else { std::f64::consts::FRAC_PI_2 };
    for &way in tab.ways() {
        let end = tab.foot[usize::from(way > 0.0)];
        // (a point of the bend, `turn` of its parts from the foot, on its outside or its inside)
        let on = |turn: u32, radius: f64| {
            let (sin, cos) = (whole * f64::from(turn) / f64::from(BEND)).det_sin_cos();
            [end + way * radius * sin, tab.bend() - radius * cos]
        };
        out.extend((0..BEND).map(|i| bar(vec![on(i, tab.bend()), on(i + 1, tab.bend()), on(i + 1, tab.r), on(i, tab.r)], tab.wide)));
        let across = |along: f64| [tab.blade(way, along, 0.0), tab.blade(way, along, t)];
        for ([a, b], [low, high]) in
            [([0.0, from], [tab.wide; 2]), ([from, long - tab.tip], [tab.tab_w; 2]), ([long - tab.tip, long], [tab.tab_w, tab.tab_w - 2.0 * tab.tip])]
        {
            if b > a + SAME {
                let ([p, q], [r, s]) = (across(a), across(b));
                out.push(vec![(p, low), (q, low), (s, high), (r, high)]);
            }
        }
    }
    if let Some((x, z, wide)) = tab_pilot(tab) {
        out.push(bar(rect(x, z), wide));
    }
    out
}

/// Where the collar of a corner nut lies, along x and upwards, and how wide it is.
fn tab_pilot(tab: &Tab) -> Option<([f64; 2], [f64; 2], f64)> {
    let ([wide, high], [_, at]) = (tab.pilot?, tab.hole?);
    let [x, z] = tab.blade(1.0, tab.long - at, tab.t);
    Some(([x - high, x], [z - wide / 2.0, z + wide / 2.0], wide))
}

fn side_of_tab(v: &mut Drawing, m: &Made, tab: &Tab) {
    let pieces = tab_pieces(tab).into_iter().map(|piece| piece.into_iter().map(|(p, _)| p).collect());
    v.out.pieces.extend(pieces.map(|piece| (WeldPartInk::Part, piece)));
    let (t, long) = (tab.t, tab.long);
    for &way in tab.ways() {
        let across = |along: f64| [tab.blade(way, along, 0.0), tab.blade(way, along, t)];
        if tab.tab_w < tab.wide - SAME {
            v.out.lines.push(across(long - tab.tab_l));
        }
        if tab.tip > SAME {
            v.out.lines.push(across(long - tab.tip));
        }
        if let Some([hole, at]) = tab.hole {
            v.out.hidden.extend([-0.5, 0.5].map(|side| across(long - at + side * hole)));
        }
    }
    let ([left, right], bend, high) = (tab.foot, tab.bend(), tab.blade(1.0, long, t)[1]);
    if tab.leaning {
        // (its blade is told by its height: no dimension here runs aslant)
        v.wide(Place::Below, "foot_l", [left, right], 0.0, false);
        v.high("t", right, [0.0, t]);
        v.high("height", tab.blade(1.0, long, 0.0)[0], [0.0, high]);
        return;
    }
    let end = right + bend;
    v.wide(Place::Below, "foot_l", [if tab.both { left - bend } else { left }, end], 0.0, false);
    v.wide(Place::Above, "t", [end - t, end], high, false);
    v.high("height", end, [0.0, high]);
    if let Some([_, at]) = tab.hole {
        v.high("hole_at", end, [high - at, high]);
    }
    let (Some((dia, pitch)), Some([_, at])) = (m.thread, tab.hole) else {
        v.high("tab_l", end, [high - tab.tab_l, high]);
        return;
    };
    // (a corner nut: its thread lies along the plate)
    let middle = high - at;
    v.high("d", end, [middle - dia / 2.0, middle + dia / 2.0]);
    let mut from = end - tab.t;
    if let Some((x, z, _)) = tab_pilot(tab) {
        v.high("pilot_d", end, z);
        v.wide(Place::Above, "pilot_h", x, high, false);
        v.out.hidden.extend([-0.5, 0.5].map(|side| [[x[0], middle + side * dia], [x[1], middle + side * dia]]));
        from = x[0];
    }
    let core = dia / 2.0 - DEEP[1] * pitch;
    v.out.hidden.extend([-core, core].map(|z| [[from, middle + z], [end, middle + z]]));
    v.placed.iter_mut().filter(|(_, dim)| matches!(dim.key, "d" | "pilot_d")).for_each(|(_, dim)| dim.round = true);
}

/// Where a plate begins and ends on x.
fn ends_of(slab: &Slab) -> [f64; 2] {
    [-0.5, 0.5].map(|side| slab.middle + side * slab.size[0])
}

fn side_of_slab(v: &mut Drawing, k: &WeldKind, m: &Made, slab: &Slab) {
    let (x, high) = (ends_of(slab), slab.size[2]);
    v.out.pieces.push((WeldPartInk::Part, rect(x, [0.0, high])));
    let low = slab.pilot.map_or(0.0, |p| -p[1]);
    if let Some([wide, deep]) = slab.pilot {
        v.out.pieces.push((WeldPartInk::Part, rect([-wide / 2.0, wide / 2.0], [-deep, 0.0])));
        v.out.lines.push(across(wide / 2.0, 0.0));
        v.wide(Place::Below, "pilot_d", [-wide / 2.0, wide / 2.0], -deep, true);
        v.high("pilot_h", wide / 2.0, [-deep, 0.0]);
    }
    let r = slab.bore / 2.0;
    let mut at: Vec<f64> = slab.at.iter().map(|p| p[0]).collect();
    at.sort_by(f64::total_cmp);
    // (threads behind one another are seen as one)
    at.dedup_by(|a, b| (*a - *b).abs() < SAME);
    let core = m.thread.map(|(dia, pitch)| dia / 2.0 - DEEP[1] * pitch);
    for middle in &at {
        let sides = [Some(r), core].into_iter().flatten().flat_map(|r| both_sides(r, [low, high]));
        v.out.hidden.extend(sides.map(|line| line.map(|[x, z]| [middle + x, z])));
    }
    let (Some(first), Some(last)) = (at.first(), at.last()) else { return };
    v.wide(Place::Above, "d", [last - r, last + r], high, true);
    if last > first {
        v.wide(Place::Above, "holes_apart", [*first, *last], high, false);
    }
    if slab.ends == Ends::Arcs {
        v.wide(Place::Above, "hole_at", [x[0], 0.0], high, false);
    }
    v.wide(Place::Below, if k.what == What::Nut { "plate_l" } else { "width" }, x, 0.0, false);
    v.high("t", x[1], [0.0, high]);
}

/// The convex pieces of a block from the side: one, or that below its slit and one on each side of it, or those round its slot.
fn block_pieces(block: &Block) -> Vec<Vec<[f64; 2]>> {
    let [long, _, high] = block.size;
    let x = long / 2.0;
    match block.slit {
        Some([open, deep]) => {
            let (half, from) = (open / 2.0, high - deep);
            vec![rect([-x, x], [0.0, from]), rect([-x, -half], [from, high]), rect([half, x], [from, high])]
        }
        None => match &block.slot {
            Some(slot) => {
                let (half, [from, low, up, to]) = (slot.wide / 2.0, slot.levels(high));
                vec![
                    rect([-x, x], [0.0, from]),
                    rect([-x, -half], [from, to]),
                    rect([half, x], [from, low]),
                    rect([half, x], [up, to]),
                    rect([-x, x], [to, high]),
                ]
            }
            None => vec![rect([-x, x], [0.0, high])],
        },
    }
}

fn side_of_block(v: &mut Drawing, m: &Made, block: &Block) {
    let ([long, _, high], x) = (block.size, block.size[0] / 2.0);
    v.out.pieces.extend(block_pieces(block).into_iter().map(|piece| (WeldPartInk::Part, piece)));
    if let Some([open, deep]) = block.slit {
        v.wide(Place::Above, "slit", [-open / 2.0, open / 2.0], high, false);
        v.high("slit_l", x, [high - deep, high]);
    }
    if let Some([hole, at]) = block.hole {
        v.out.lines.extend(closed(&round([0.0, high - at], hole / 2.0)));
        v.wide(Place::Above, "hole", [-hole / 2.0, hole / 2.0], high, true);
        v.high("hole_at", x, [high - at, high]);
    }
    if let Some(slot) = &block.slot {
        let [from, low, up, to] = slot.levels(high);
        v.wide(Place::Above, "slot_w", [-slot.wide / 2.0, slot.wide / 2.0], high, false);
        v.high("slot_h", x, [from, to]);
        v.high("slot_at", x, [from, high]);
        v.high("mouth", x, [low, up]);
    }
    let Some(bosses) = &block.bosses else {
        v.wide(Place::Below, "width", [-x, x], 0.0, false);
        v.high("len", x, [0.0, m.len.unwrap_or(high)]);
        return;
    };
    let (r, top) = (bosses.wide / 2.0, high + bosses.high);
    let thread = m.thread.map(|(dia, pitch)| dia / 2.0 - DEEP[1] * pitch);
    for at in bosses.at {
        v.out.pieces.push((WeldPartInk::Part, rect([at - r, at + r], [high, top])));
        v.out.lines.push([[at - r, high], [at + r, high]]);
        let sides = [Some(bosses.bore / 2.0), thread].into_iter().flatten().flat_map(|r| both_sides(r, [0.0, top]));
        v.out.hidden.extend(sides.map(|line| line.map(|[x, z]| [at + x, z])));
    }
    let [first, last] = bosses.at;
    v.wide(Place::Above, "d", [last - bosses.bore / 2.0, last + bosses.bore / 2.0], top, true);
    v.wide(Place::Above, "boss_d", [last - r, last + r], top, true);
    v.wide(Place::Above, "apart", [first, last], top, false);
    v.wide(Place::Below, "plate_l", [-long / 2.0, long / 2.0], 0.0, false);
    v.high("t", x, [0.0, high]);
    v.high("boss_h", last + r, [high, top]);
}

/// A circle about `middle`.
fn round(middle: [f64; 2], radius: f64) -> Vec<[f64; 2]> {
    corners(middle, radius, CIRCLE, 0.0)
}

/// `count` corners on a circle about `middle`, the first `start` degrees round.
fn corners([x, y]: [f64; 2], radius: f64, count: usize, start: f64) -> Vec<[f64; 2]> {
    let places = circle(Vec3::new(x, y, 0.0), [Vec3::X, Vec3::Y], radius, count, start).unwrap_or_default();
    places.into_iter().map(|p| [p.x, p.y]).collect()
}

/// The lines round an outline.
fn closed(outline: &[[f64; 2]]) -> Vec<[[f64; 2]; 2]> {
    outline.iter().zip(outline.iter().cycle().skip(1)).map(|(a, b)| [*a, *b]).collect()
}

impl WeldPartTop {
    fn part(&mut self, outline: Vec<[f64; 2]>) {
        self.pieces.push((WeldPartInk::Part, outline));
    }

    /// Three quarters of a circle: a thread as drawings have it.
    fn thread(&mut self, middle: [f64; 2], radius: f64) {
        self.lines.extend(closed(&round(middle, radius)).into_iter().take(CIRCLE / 4 * 3));
    }

    /// A bore of `hole`, with the part's thread in it if it has one, open at the top; `through`: down to the plate.
    fn bore(&mut self, m: &Made, middle: [f64; 2], hole: f64, through: bool) {
        // (it is as wide as its thread, or as the core it is made with)
        let core = m.thread.filter(|(dia, _)| hole > dia - SAME).map_or(hole / 2.0, |(dia, pitch)| dia / 2.0 - DEEP[1] * pitch);
        let core = round(middle, core);
        if through {
            self.pieces.push((WeldPartInk::Plate, core));
        } else {
            self.lines.extend(closed(&core));
        }
        if let Some((dia, _)) = m.thread {
            self.thread(middle, dia / 2.0);
        }
    }
}

/// The part from above, its weld `ring` wide round its foot, on a square of plate reaching `half` from its middle.
fn top_view(m: &Made, ring: Option<f64>, half: f64) -> WeldPartTop {
    let mut top = WeldPartTop::default();
    top.pieces.push((WeldPartInk::Plate, rect([-half, half], [-half, half])));
    if let Some(ring) = ring {
        let grown = |x: [f64; 2], wide: f64| rect(x, [-wide / 2.0 - ring, wide / 2.0 + ring]);
        let weld = match &m.solid {
            // (none where it bends up)
            Solid::Tab(tab) => grown([if tab.both { tab.foot[0] } else { tab.foot[0] - ring }, tab.foot[1]], tab.wide),
            Solid::Block(Block { size: [long, wide, _], .. }) => grown([-long / 2.0 - ring, long / 2.0 + ring], *wide),
            Solid::Slab(slab) => {
                let [from, to] = ends_of(slab);
                grown([from - ring, to + ring], slab.size[1])
            }
            Solid::Turned { .. } | Solid::Prism { .. } | Solid::Oval { .. } => round([0.0; 2], m.foot / 2.0 + ring),
        };
        top.pieces.push((WeldPartInk::Weld, weld));
    }
    match &m.solid {
        Solid::Turned { outline, bore } => top_of_turned(&mut top, m, outline, *bore),
        Solid::Prism { sides, af, bore, flange, pilot, .. } => {
            // (a flat side to the left and to the right, as in the side view)
            let across_corners = cad_geom::point_layout::across_corners(*af, *sides);
            let nut = corners([0.0; 2], across_corners / 2.0, *sides as usize, 180.0 / f64::from(*sides));
            if let Some([wide, _]) = flange {
                top.part(round([0.0; 2], wide / 2.0));
                top.lines.extend(closed(&nut));
            } else {
                top.part(nut);
            }
            if let Some([wide, _]) = pilot {
                top.hidden.extend(closed(&round([0.0; 2], wide / 2.0)));
            }
            top.bore(m, [0.0; 2], *bore, true);
        }
        Solid::Oval { flange: [long, wide, _], od, bore, .. } => {
            let mut flange = round([0.0; 2], long / 2.0);
            flange.iter_mut().for_each(|p| p[1] = p[1].clamp(-wide / 2.0, wide / 2.0));
            top.part(flange);
            top.lines.extend(closed(&round([0.0; 2], od / 2.0)));
            top.bore(m, [0.0; 2], *bore, true);
        }
        Solid::Tab(tab) => top_of_tab(&mut top, tab),
        Solid::Block(block) => top_of_block(&mut top, m, block),
        Solid::Slab(slab) => {
            top.part(slab_outline(slab));
            top.hidden.extend(slab.pilot.into_iter().flat_map(|[wide, _]| closed(&round([0.0; 2], wide / 2.0))));
            slab.at.iter().for_each(|at| top.bore(m, *at, slab.bore, true));
        }
    }
    top
}

/// A plate from above, its round corners or ends drawn in straight pieces.
fn slab_outline(slab: &Slab) -> Vec<[f64; 2]> {
    let [x, y] = [slab.size[0] / 2.0, slab.size[1] / 2.0];
    let mut outline: Vec<[f64; 2]> = match slab.ends {
        Ends::Corners(r) if r > SAME => {
            // (a quarter of the circle in each corner)
            let (a, b, quarter) = (x - r, y - r, CIRCLE / 4);
            let corner =
                |(i, middle): (usize, [f64; 2])| round(middle, r).into_iter().cycle().skip(i * quarter).take(quarter + 1).collect::<Vec<_>>();
            [[a, b], [-a, b], [-a, -b], [a, -b]].into_iter().enumerate().flat_map(corner).collect()
        }
        Ends::Corners(_) => rect([-x, x], [-y, y]),
        Ends::Arcs => {
            let mut disc = round([0.0; 2], x);
            disc.iter_mut().for_each(|p| p[1] = p[1].clamp(-y, y));
            disc
        }
    };
    outline.iter_mut().for_each(|p| p[0] += slab.middle);
    outline
}

fn top_of_turned(top: &mut WeldPartTop, m: &Made, outline: &[[f64; 2]], bore: Option<[f64; 2]>) {
    let stack = stack(outline);
    let (Some(first), Some(last)) = (stack.first(), stack.last()) else { return };
    let widest = stack.iter().map(|s| s[0]).fold(0.0, f64::max);
    top.part(round([0.0; 2], widest));
    for (i, [r, ..]) in stack.iter().enumerate().filter(|(_, s)| s[0] < widest - SAME) {
        let covered = stack.iter().skip(i + 1).any(|above| above[0] > r - SAME);
        let edge = closed(&round([0.0; 2], *r));
        if covered { top.hidden.extend(edge) } else { top.lines.extend(edge) }
    }
    if let Some([hole, deep]) = bore {
        top.bore(m, [0.0; 2], hole, deep > last[2] - first[1] - SAME);
    }
    if let Some((dia, pitch)) = m.thread.filter(|_| !m.inside && m.thread_from_to[1] > last[2] - SAME) {
        top.thread([0.0; 2], dia / 2.0 - DEEP[0] * pitch);
    }
    // (a closed nut's hole)
    if let Some([r, _]) = outline.last().filter(|p| p[0] > SAME) {
        top.hidden.extend(closed(&round([0.0; 2], *r)));
    }
}

fn top_of_tab(top: &mut WeldPartTop, tab: &Tab) {
    for piece in tab_pieces(tab) {
        let sides: Vec<[f64; 2]> = piece.into_iter().flat_map(|([x, _], wide)| [[x, -wide / 2.0], [x, wide / 2.0]]).collect();
        top.part(cad_geom::point_layout::convex_round(&sides));
    }
    let over = |x: f64, wide: f64| [[x, -wide / 2.0], [x, wide / 2.0]];
    let (t, long, end) = (tab.t, tab.long, tab.tab_w - 2.0 * tab.tip);
    if let Some((x, _, wide)) = tab_pilot(tab) {
        top.lines.push(over(x[0], wide));
        top.lines.extend([-0.5, 0.5].map(|side| [[x[0], side * wide], [x[1], side * wide]]));
    }
    for &way in tab.ways() {
        // where it begins to bend, and where its inside is straight again
        let inside = tab.blade(way, 0.0, t)[0];
        top.lines.extend([over(tab.foot[usize::from(way > 0.0)], tab.wide), over(inside, tab.wide)]);
        if tab.leaning {
            // (its end looks up a little, and its hole is seen aslant)
            top.lines.push(over(tab.blade(way, long, t)[0], end));
            if let Some([hole, at]) = tab.hole {
                let (middle, short) = (tab.blade(way, long - at, t)[0], tab.turn()[1]);
                let hole: Vec<[f64; 2]> = round([0.0; 2], hole / 2.0).into_iter().map(|[x, y]| [middle + short * x, y]).collect();
                top.lines.extend(closed(&hole));
            }
        } else {
            // (upright: its sides, the corners of its end and its hole run down across its sheet)
            let sheet = [inside, tab.blade(way, 0.0, 0.0)[0]];
            let down = |wide: f64| both_sides(wide / 2.0, sheet).map(|line| line.map(|[y, x]| [x, y]));
            let steps = [tab.tab_w, end].into_iter().filter(|wide| *wide < tab.wide - SAME);
            top.lines.extend(steps.flat_map(down));
            top.hidden.extend(tab.hole.into_iter().flat_map(|[hole, _]| down(hole)));
        }
    }
}

fn top_of_block(top: &mut WeldPartTop, m: &Made, block: &Block) {
    let [long, wide, _] = block.size;
    top.part(rect([-long / 2.0, long / 2.0], [-wide / 2.0, wide / 2.0]));
    let ends = [-wide / 2.0, wide / 2.0];
    top.lines.extend(block.slit.into_iter().flat_map(|[open, _]| both_sides(open / 2.0, ends)));
    top.hidden.extend(block.slot.into_iter().flat_map(|slot| both_sides(slot.wide / 2.0, ends)));
    top.hidden.extend(block.hole.into_iter().flat_map(|[hole, _]| both_sides(hole / 2.0, ends)));
    if let Some(bosses) = &block.bosses {
        for at in bosses.at {
            top.lines.extend(closed(&round([at, 0.0], bosses.wide / 2.0)));
            top.bore(m, [at, 0.0], bosses.bore, true);
        }
    }
}

/// The weld round a foot from `left` to `right`, but not at an end that `bends` up, no smaller than `least`: a ring of 0.2 mm would
/// not be seen. How wide it is drawn, if there is one.
fn welded(v: &mut Drawing, k: &WeldKind, m: &Made, ([left, right], bends): ([f64; 2], [bool; 2]), least: f64) -> Option<f64> {
    let process = k.processes.first().copied().unwrap_or_default();
    let (outside, under) = weld::look(k.what, m, process);
    let ring = match outside {
        Outside::Ring(ring) => Some(ring),
        Outside::Collar([wide, high]) => Some([wide / 2.0 - right, high]),
        Outside::Usual => {
            let process = match process {
                "783" => StudProcess::DrawnArc,
                "786" => StudProcess::TipIgnition,
                _ => StudProcess::ShortCycle,
            };
            let collar = proposed_collar(m.foot, process);
            Some([collar.outer / 2.0 - right, collar.height])
        }
        Outside::None => None,
    };
    let ring = ring.map(|ring| ring.map(|size| size.max(least)));
    if let Some([wide, high]) = ring {
        // (a tab's runs along its foot, in front of it)
        if bends[1] {
            v.out.pieces.push((WeldPartInk::Weld, rect([left, right], [0.0, high])));
        }
        for (x, way, _) in [(left, -1.0, bends[0]), (right, 1.0, bends[1])].into_iter().filter(|(.., bent)| !bent) {
            v.out.pieces.push((WeldPartInk::Weld, vec![[x, 0.0], [x + way * wide, 0.0], [x, high]]));
        }
    }
    if let Some(Under::Spots(spots)) = under {
        let [wide, thick] = spots.size.map(|size| size.max(least));
        // (one alone is in the tab, away from the thread)
        let at = match &m.solid {
            Solid::Slab(slab) if spots.count == 1 => vec![slab.middle + spots.circle / 2.0],
            _ => vec![-spots.circle / 2.0, spots.circle / 2.0],
        };
        for x in at {
            v.out.pieces.push((WeldPartInk::Weld, rect([x - wide / 2.0, x + wide / 2.0], [-thick / 2.0, thick / 2.0])));
        }
    }
    // the collar its table gives
    if let Some([wide, high]) = m.collar {
        v.wide(Place::Below, "collar_d", [-wide / 2.0, wide / 2.0], 0.0, !matches!(m.solid, Solid::Block(_)));
        v.high("collar_h", wide / 2.0, [0.0, high]);
    }
    ring.map(|[wide, _]| wide)
}

/// One see-through part of the preview at the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct WeldPartGhost {
    /// Its convex pieces, each by its corners, in the world.
    pub pieces: Vec<Vec<Vec3>>,
    /// It can stand there.
    pub fits: bool,
}

/// What a click at the pointer would place.
#[derive(Clone, Debug, PartialEq)]
pub struct WeldPartGhosts {
    /// The parts, the one at the pointer first (of a circle, its first).
    pub parts: Vec<WeldPartGhost>,
    /// The middle of the one at the pointer, or of the circle.
    pub at: Vec3,
    /// The nearest points of the face's nearest edge and of the nearest one another way, each with how far it is, mm.
    pub edges: Vec<(Vec3, f64)>,
}

/// What a click at `at` on `face` of the body `on` would place of the part `asked`, `picked` being the places clicked before
/// it. `None` for a part that cannot be made or a face that is not there. It asks the body about the face, its holes and what
/// stands near: not for the window thread.
#[must_use]
pub fn weld_part_ghosts(world: &ModelState, asked: &WeldPartAsked, on: (&str, usize), at: Vec3, picked: &[Vec3]) -> Option<WeldPartGhosts> {
    let (k, _, m) = asked.made()?;
    // ("single" is no layout)
    let layout: Option<Layout> = asked.layout.clone().and_then(|layout| serde_json::from_value(layout).ok());
    let hover = seat::hover(world, (k, &m), on, at, picked, layout.as_ref())?;
    let pieces = blocks(&m);
    let host = *world.body(on.0)?.source_transform;
    let part = |place: &seat::Hovered| {
        let pose = seated(&host, place.up, place.at)?;
        let laid = |p: &[f64; 3]| apply_point(&pose, Vec3::from(*p));
        Some(WeldPartGhost { pieces: pieces.iter().map(|piece| piece.iter().map(laid).collect()).collect(), fits: place.fits })
    };
    Some(WeldPartGhosts { parts: hover.places.iter().filter_map(part).collect(), at: hover.at, edges: hover.edges })
}

/// The placement of a part whose foot stands at `at` on a face of a part placed by `host`, `up` out of that face, as the rigid joint `keep` seats
/// it by turns it: the frame the joint takes on each side has the x that `frame_of` gives for its z, in that part's own coordinates,
/// and the two look at each other (`flip_of`: a half turn about x). The part's own side looks down, so its x there is the part's -y.
/// Of that turn and the one half round from it the joint takes the lesser from how the part was made (`least_turn_angle`).
pub(super) fn seated(host: &Mat, up: Vec3, at: Vec3) -> Option<Mat> {
    let [x, y, _, _] = frame_of(Vec3::ZERO, apply_vector(&mat_inverse(host)?, up), None)?;
    let [x, y] = [x, y].map(|row| apply_vector(host, Vec3::new(row[0], row[1], row[2])));
    let placed = |axes: [Vec3; 3]| -> Mat {
        let row = |v: Vec3, last: f64| {
            let [a, b, c] = <[f64; 3]>::from(v);
            [a, b, c, last]
        };
        let [x, y, z] = axes.map(|axis| row(axis, 0.0));
        [x, y, z, row(at, 1.0)]
    };
    let [one, other] = [[y, -x, up], [-y, x, up]].map(placed);
    let turn = |to: &Mat| transform_mismatch(to, &IDENTITY).1;
    Some(if turn(&other) + 1e-9 < turn(&one) { other } else { one })
}

/// The convex pieces of a part in its own frame, by their corners.
fn blocks(m: &Made) -> Vec<Vec<[f64; 3]>> {
    let prism = |wide: f64, corners: usize, start: f64, z: [f64; 2]| -> Vec<[f64; 3]> {
        let ring = |z: f64| circle(Vec3::Z * z, [Vec3::X, Vec3::Y], wide / 2.0, corners, start).unwrap_or_default();
        z.into_iter().flat_map(ring).map(Into::into).collect()
    };
    let bar = |side: Vec<([f64; 2], f64)>| -> Vec<[f64; 3]> {
        side.into_iter().flat_map(|([x, z], wide)| [-wide / 2.0, wide / 2.0].map(|y| [x, y, z])).collect()
    };
    match &m.solid {
        Solid::Turned { outline, .. } => stack(outline).into_iter().map(|[r, from, to]| prism(2.0 * r, ROUND, 0.0, [from, to])).collect(),
        Solid::Prism { sides, af, h, flange, pilot, .. } => {
            // (its corners where `sketch.polygon.circumscribed` has them)
            let corners = cad_geom::point_layout::across_corners(*af, *sides);
            let nut = prism(corners, *sides as usize, 90.0 + 180.0 / f64::from(*sides), [flange.map_or(0.0, |f| f[1]), *h]);
            let flange = flange.map(|[wide, high]| prism(wide, ROUND, 0.0, [0.0, high]));
            let pilot = pilot.map(|[wide, deep]| prism(wide, ROUND, 0.0, [-deep, 0.0]));
            [Some(nut), flange, pilot].into_iter().flatten().collect()
        }
        Solid::Oval { flange: [long, wide, high], od, h, .. } => {
            // (what a disc has past the straight sides laid back onto them)
            let mut flange = prism(*long, ROUND, 0.0, [0.0, *high]);
            flange.iter_mut().for_each(|p| p[0] = p[0].clamp(-wide / 2.0, wide / 2.0));
            vec![flange, prism(*od, ROUND, 0.0, [*high, *h])]
        }
        Solid::Tab(tab) => tab_pieces(tab).into_iter().map(bar).collect(),
        Solid::Slab(slab) => {
            let outline = slab_outline(slab);
            let plate = [0.0, slab.size[2]].into_iter().flat_map(|z| outline.iter().map(move |[x, y]| [*x, *y, z])).collect();
            let pilot = slab.pilot.map(|[wide, deep]| prism(wide, ROUND, 0.0, [-deep, 0.0]));
            [Some(plate), pilot].into_iter().flatten().collect()
        }
        Solid::Block(block) => {
            let [_, wide, high] = block.size;
            let mut out: Vec<_> = block_pieces(block).into_iter().map(|side| bar(side.into_iter().map(|p| (p, wide)).collect())).collect();
            for (at, bosses) in block.bosses.iter().flat_map(|bosses| bosses.at.map(|at| (at, bosses))) {
                let mut boss = prism(bosses.wide, ROUND, 0.0, [high, high + bosses.high]);
                boss.iter_mut().for_each(|p| p[0] += at);
                out.push(boss);
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(kind: &str, size: &str, length: Option<f64>) -> WeldPartAsked {
        WeldPartAsked { kind: kind.into(), size: Some(size.into()), length, ..Default::default() }
    }

    fn view(kind: &str, size: &str, length: Option<f64>) -> WeldPartOutline {
        weld_part_outline(&asked(kind, size, length)).unwrap()
    }

    /// The part's own pieces: its width, its lowest and its highest point.
    fn extent(v: &WeldPartOutline) -> [f64; 3] {
        let points = || v.pieces.iter().filter(|(ink, _)| *ink == WeldPartInk::Part).flat_map(|(_, piece)| piece);
        let most = |axis: usize| points().map(|p| p[axis]).fold(f64::NEG_INFINITY, f64::max);
        let least = |axis: usize| points().map(|p| p[axis]).fold(f64::INFINITY, f64::min);
        [most(0) - least(0), least(1), most(1)]
    }

    #[track_caller]
    fn is(v: &WeldPartOutline, want: [f64; 3]) {
        let got = extent(v);
        assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{got:?}, by hand {want:?}");
    }

    #[track_caller]
    fn told(v: &WeldPartOutline, want: &[(&str, f64)]) {
        for (key, mm) in want {
            let dim = v.dims.iter().find(|dim| dim.key == *key);
            assert!(dim.is_some_and(|dim| (dim.mm - mm).abs() < 1e-9), "{key} is {mm} by hand: {dim:?}");
        }
    }

    /// FD M8x20 is one shaft 8 wide and 20 high with the collar of its table, 11 x 4. PT M8x20 loses 0.3 of its 20 and has a
    /// flange of 9 x 1.1; it is still told as 20 long.
    #[test]
    fn weld_on_the_side_view_of_studs() {
        let v = view("stud_fd", "M8", Some(20.0));
        is(&v, [8.0, 0.0, 20.0]);
        told(&v, &[("d", 8.0), ("len", 20.0), ("collar_d", 11.0), ("collar_h", 4.0)]);
        let d = v.dims.iter().find(|dim| dim.key == "d").unwrap();
        assert!(d.lane > 0 && d.thread.as_deref().is_some_and(|name| name.starts_with("M8")), "{d:?}");
        let v = view("stud_pt", "M8", Some(20.0));
        is(&v, [9.0, 0.0, 19.7]);
        told(&v, &[("flange_d", 9.0), ("flange_h", 1.1), ("len", 20.0)]);
    }

    /// Flanged M8: 22.5 wide on the plate, 10 high, 13 across its flats.
    #[test]
    fn weld_on_the_side_view_of_a_nut() {
        let v = view("nut_flanged", "M8", None);
        is(&v, [22.5, 0.0, 10.0]);
        told(&v, &[("af", 13.0), ("height", 10.0), ("flange_d", 22.5), ("d", 8.0)]);
        assert!(!v.hidden.is_empty(), "its bore");
    }

    /// Oval flange M8, across its long side: 26 wide on the plate and 10 high, a barrel of 10.1; nothing of its weld outside. The
    /// see-through part is 18 by 26.
    #[test]
    fn weld_on_the_side_view_of_a_nut_with_an_oval_flange() {
        let v = view("nut_flange_oval", "M8", None);
        is(&v, [26.0, 0.0, 10.0]);
        told(&v, &[("flange_l", 26.0), ("flange_h", 1.8), ("od", 10.1), ("height", 10.0), ("d", 8.0)]);
        assert!(v.dims.iter().any(|dim| dim.key == "d" && dim.thread.is_some()));
        let weld = v.pieces.iter().filter(|(ink, _)| *ink == WeldPartInk::Weld).flat_map(|(_, piece)| piece);
        assert!(weld.fold(0.0_f64, |far, p| far.max(p[0].abs())) < 13.0);
        let (_, _, m) = asked("nut_flange_oval", "M8", None).made().unwrap();
        let far = |axis: usize| blocks(&m).iter().flatten().map(|p| p[axis].abs()).fold(0.0, f64::max);
        assert!((far(0) - 9.0).abs() < 1e-9 && (far(1) - 13.0).abs() < 1e-9 && (far(2) - 10.0).abs() < 1e-9);
    }

    /// Weld screw M8x50: its head 16 wide lies on the plate, 3 high, its shank 50 long goes down through it, plain for the last 9.
    #[test]
    fn weld_on_the_side_view_of_a_weld_screw() {
        let v = view("screw_weld", "M8", Some(50.0));
        is(&v, [16.0, -50.0, 3.0]);
        told(&v, &[("d", 8.0), ("head_d", 16.0), ("head_h", 3.0), ("len", 50.0)]);
        assert!(v.lines.iter().any(|[a, b]| (a[1] + 9.0).abs() < 1e-9 && a[1] == b[1]), "where the thread ends");
    }

    /// One blade: 9.3 along the plate, 11.3 high. Two: 10.1. Leaning: a foot of 8.4, the bend 1.3 x 0.707107 on, the blade 10.540916 x
    /// 0.707107: 8.4 + 0.919239 + 7.453554 = 16.772793 along the plate, 8.4 high. Two leaning: a foot of 9.8 and blades of 11.460155 x
    /// 0.707107 + 0.919239 on both sides, 27.845584. On each blade a step and the cut end; no weld is
    /// drawn past the bend.
    #[test]
    fn weld_on_the_side_view_of_the_earth_tabs() {
        for (kind, long, high, foot, blades) in [
            ("earth_tab", 9.3, 11.3, 9.3, 1),
            ("earth_tab_double", 10.1, 11.3, 10.1, 2),
            ("earth_tab_135", 16.772_793, 8.4, 8.4, 1),
            ("earth_tab_double_135", 27.845_584, 9.05, 9.8, 2),
        ] {
            let v = view(kind, "6.3", None);
            let got = extent(&v);
            assert!(got.iter().zip([long, 0.0, high]).all(|(a, b)| (a - b).abs() < 1e-5), "{kind}: {got:?}");
            told(&v, &[("t", 0.8), ("foot_l", foot), ("height", high)]);
            assert_eq!((v.lines.len(), v.hidden.len()), (2 * blades, 2 * blades), "{kind}");
            let weld = v.pieces.iter().filter(|(ink, _)| *ink == WeldPartInk::Weld).flat_map(|(_, piece)| piece);
            let flat = match kind {
                "earth_tab_135" => 4.15,
                "earth_tab_double_135" => 4.9,
                _ => 3.75,
            };
            assert!(weld.map(|p| p[0]).fold(0.0, f64::max) < flat + 1e-9, "{kind}");
        }
    }

    /// Every kind in the size and length its tile shows, as the panel's `choose` takes them.
    fn tiles() -> impl Iterator<Item = (&'static WeldKind, WeldPartAsked)> {
        super::super::kinds().map(|k| {
            let row = k.rows.iter().find(|row| row.size == "M8").unwrap_or(&k.rows[0]);
            (k, asked(k.id, row.size, super::super::default_length(row).filter(|_| !row.lengths.is_empty())))
        })
    }

    /// The box round the part's own pieces: least and greatest x, then the same upwards.
    fn room(pieces: &[(WeldPartInk, Vec<[f64; 2]>)]) -> [f64; 4] {
        let points = pieces.iter().filter(|(ink, _)| *ink == WeldPartInk::Part).flat_map(|(_, piece)| piece);
        points.fold([f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY], |[a, b, c, d], [x, y]| {
            [a.min(*x), b.max(*x), c.min(*y), d.max(*y)]
        })
    }

    /// Both drawings are as large as the solid, to 0.01 mm. A hexagon and an oval flange lie with their flats and their round ends along
    /// the part's y, which both drawings have from left to right.
    #[test]
    fn weld_on_the_drawings_have_the_box_of_the_solid() {
        for (k, asked) in tiles() {
            let (_, _, m) = asked.made().unwrap();
            let mut s = crate::Session::default();
            build::build(&mut s, &m, None).unwrap();
            let st = s.model.state();
            assert_eq!(st.bodies.len(), 1, "{}", k.id);
            let b = st.bodies[0].body.exact_bounds().unwrap();
            let [x, y] = if matches!(m.solid, Solid::Prism { .. } | Solid::Oval { .. }) {
                [[b.min.y, b.max.y], [-b.max.x, -b.min.x]]
            } else {
                [[b.min.x, b.max.x], [b.min.y, b.max.y]]
            };
            let v = weld_part_outline(&asked).unwrap();
            for (view, got, want) in
                [("side", room(&v.pieces), [x[0], x[1], b.min.z, b.max.z]), ("top", room(&v.top.pieces), [x[0], x[1], y[0], y[1]])]
            {
                assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01), "{} {view}: {got:?}, the solid {want:?}", k.id);
            }
        }
    }

    /// Half a millimetre apart nowhere: the part's pieces and all lines, from the side and from above.
    fn alike(a: &WeldPartOutline, b: &WeldPartOutline) -> bool {
        let drawn = |v: &WeldPartOutline| -> Vec<Vec<[f64; 2]>> {
            let part = |pieces: &[(WeldPartInk, Vec<[f64; 2]>)]| -> Vec<Vec<[f64; 2]>> {
                pieces.iter().filter(|(ink, _)| *ink == WeldPartInk::Part).map(|(_, piece)| piece.clone()).collect()
            };
            let lines = |lines: &[[[f64; 2]; 2]]| lines.iter().map(|line| line.to_vec()).collect::<Vec<_>>();
            // (an empty one between them, so that a line is not taken for a hidden one)
            [
                part(&v.pieces),
                lines(&v.lines),
                vec![vec![]],
                lines(&v.hidden),
                part(&v.top.pieces),
                lines(&v.top.lines),
                vec![vec![]],
                lines(&v.top.hidden),
            ]
            .concat()
        };
        let near = |(p, q): (&Vec<[f64; 2]>, &Vec<[f64; 2]>)| {
            p.len() == q.len() && p.iter().zip(q).all(|(p, q)| (p[0] - q[0]).abs() < 0.5 && (p[1] - q[1]).abs() < 0.5)
        };
        let (a, b) = (drawn(a), drawn(b));
        a.len() == b.len() && a.iter().zip(&b).all(near)
    }

    /// No two tiles show the same part but three pairs, which are the same part for two welding processes. At M8x20 a PS has a flange of
    /// 9 x 1.1 and is 20 high, a PT 9 x 1.1 and 19.7; US 3 has 4 x 1.05, UT 3 has 4.5 x 1.05; IS M3 on 5 has 6 x 1.05, IT 6.5 x 1.05.
    #[test]
    fn weld_on_no_two_kinds_are_drawn_alike() {
        let views: Vec<_> = tiles().map(|(k, asked)| (k.id, weld_part_outline(&asked).unwrap())).collect();
        let mut same = Vec::new();
        for (i, (one, a)) in views.iter().enumerate() {
            same.extend(views.iter().skip(i + 1).filter(|(_, b)| alike(a, b)).map(|(two, _)| (*one, *two)));
        }
        assert_eq!(same, [("stud_ps", "stud_pt"), ("stud_us", "stud_ut"), ("stud_is", "stud_it")]);
    }

    /// A locking nut's bore from above is pressed in to 0.72 of its radius at three places, the plain nut's is round; an insulated pin has its
    /// sleeve and its paper, within its shank's length and its head's width, and no dimension for them.
    #[test]
    fn weld_on_a_locking_nut_and_an_insulated_pin_show_what_they_are() {
        let bore = |kind: &str| -> Vec<f64> {
            let v = view(kind, "M8", None);
            v.top.pieces.last().unwrap().1.iter().map(|p| cad_geom::det::hypot(p[0], p[1])).collect()
        };
        let (plain, lock) = (bore("nut_hexagon"), bore("nut_hexagon_lock"));
        let least = |r: &[f64]| r.iter().copied().fold(f64::INFINITY, f64::min);
        let most = |r: &[f64]| r.iter().copied().fold(0.0, f64::max);
        assert!(most(&plain) - least(&plain) < 1e-9 && (most(&lock) - most(&plain)).abs() < 1e-9);
        assert!((least(&lock) / most(&lock) - 0.72).abs() < 1e-9, "{lock:?}");
        assert_eq!(lock.iter().filter(|r| (**r - least(&lock)).abs() < 1e-9).count(), 3);
        let [plain, insulated] = [("pin_cup", "2.7"), ("pin_cup_insulated", "2.7 head 30")].map(|(kind, size)| view(kind, size, Some(50.8)));
        assert_eq!((insulated.lines.len(), insulated.dims.len()), (plain.lines.len() + 6, plain.dims.len()));
        let inside = |p: &[f64; 2]| p[0].abs() <= 15.0 && (0.0..=50.8).contains(&p[1]);
        assert!(insulated.lines.iter().flatten().all(inside), "{:?}", insulated.lines);
    }

    /// The single and the double earth tab 6.3 by hand. From the side one has a blade at x = 3.75 + 1.3 = 5.05 only, the other one at
    /// -5.05 too. From above one is 4.25 + 5.05 = 9.3 long, the other 10.1, both 8 wide, each blade a strip 0.8 thick with six lines.
    #[test]
    fn weld_on_the_single_and_the_double_earth_tab_differ() {
        let [one, two] = ["earth_tab", "earth_tab_double"].map(|kind| view(kind, "6.3", None));
        let near = |got: [f64; 4], want: [f64; 4]| got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9);
        assert!(near(room(&one.pieces), [-4.25, 5.05, 0.0, 11.3]) && near(room(&two.pieces), [-5.05, 5.05, 0.0, 11.3]));
        assert!(near(room(&one.top.pieces), [-4.25, 5.05, -4.0, 4.0]) && near(room(&two.top.pieces), [-5.05, 5.05, -4.0, 4.0]));
        assert_eq!((one.top.lines.len(), two.top.lines.len()), (6, 12));
        assert_eq!((one.top.hidden.len(), two.top.hidden.len()), (2, 4));
        // the one that leans: its hole is seen, 1.65 wide and 1.65 x 0.7071 along it
        let leaning = view("earth_tab_135", "6.3", None);
        assert!(!alike(&one, &leaning) && leaning.top.hidden.is_empty() && leaning.top.lines.len() == 3 + CIRCLE);
    }

    /// A hexagon nut M8 from above: 14 from flat to flat, 16.166 from corner to corner; the plate shows through its bore, 8 less twice
    /// 0.54127 x 1.25 = 6.647 wide, and its pilot is hidden. A flat bar with a hole has 2 hidden lines, a slit one 2 seen ones.
    #[test]
    fn weld_on_the_view_from_above_of_a_nut_and_a_bar() {
        let top = view("nut_hexagon", "M8", None).top;
        let [left, right, low, high] = room(&top.pieces);
        assert!((right - left - 14.0).abs() < 1e-9 && (high - low - 16.1658).abs() < 1e-4);
        let (ink, core) = top.pieces.last().unwrap();
        let wide = core.iter().map(|p| p[0]).fold(0.0, f64::max);
        assert!(*ink == WeldPartInk::Plate && (2.0 * wide - 6.646_825).abs() < 1e-6, "{wide}");
        assert_eq!((top.lines.len(), top.hidden.len()), (CIRCLE / 4 * 3, CIRCLE));
        let [hole, slit] = ["stud_flat_hole", "stud_flat_split"].map(|kind| view(kind, "15x3", Some(50.0)).top);
        assert_eq!((hole.lines.len(), hole.hidden.len(), slit.lines.len(), slit.hidden.len()), (0, 2, 2, 0));
    }

    /// A closed nut M8: 23 wide, 25 high, its thread 14.3 deep in a hole of 14.3 + 2.5 = 16.8 from the plate. Flat stud 15x3x50 with a slit:
    /// 94 high, told as 50. Clamp plate: 74 long, 8 thick, its bosses 8 higher.
    #[test]
    fn weld_on_the_side_views_of_the_new_solids() {
        let v = view("nut_closed", "M8", None);
        is(&v, [23.0, 0.0, 25.0]);
        told(&v, &[("d", 8.0), ("od", 11.3), ("flange_d", 23.0), ("bore_l", 14.3), ("height", 25.0)]);
        assert!(v.hidden.iter().any(|[a, b]| (a[1] - 16.8).abs() < 1e-9 && a[1] == b[1]), "{:?}", v.hidden);
        let v = view("stud_flat_split", "15x3", Some(50.0));
        is(&v, [15.0, 0.0, 94.0]);
        told(&v, &[("width", 15.0), ("len", 50.0), ("slit", 3.5), ("slit_l", 44.0), ("collar_d", 18.0)]);
        let v = view("plate_clamp", "M10 heavy 1", None);
        is(&v, [74.0, 0.0, 16.0]);
        told(&v, &[("plate_l", 74.0), ("t", 8.0), ("boss_h", 8.0), ("boss_d", 18.0), ("apart", 33.0), ("d", 10.0)]);
    }

    /// Nuts of plate: one tab M8, 25 long, its thread 7.14 from one end, so from -7.14 to 17.86, its one projection 11.23 out; two tabs, 38
    /// long. Both 3.6 thick with a pilot 2 deep. Plate 150: seen once for each two of its threads, 100 apart. Corner nut M8: a leg of 25.4 on
    /// the plate, 25.4 high, its thread 15.9 up, told as M8. Flat stud with a slot: from 35 to 45 of 50, its mouth from 38 to 42.
    #[test]
    fn weld_on_the_side_views_of_plate_nuts_and_a_slot() {
        let v = view("nut_tab_single", "M8", None);
        is(&v, [25.0, -2.0, 3.6]);
        told(&v, &[("plate_l", 25.0), ("t", 3.6), ("hole_at", 7.14), ("pilot_d", 9.2), ("pilot_h", 2.0), ("d", 8.0)]);
        let weld: Vec<f64> = v.pieces.iter().filter(|(ink, _)| *ink == WeldPartInk::Weld).flat_map(|(_, piece)| piece).map(|p| p[0]).collect();
        let [low, high] = [weld.iter().copied().fold(f64::INFINITY, f64::min), weld.iter().copied().fold(f64::NEG_INFINITY, f64::max)];
        assert!(weld.len() == 4 && ((low + high) / 2.0 - 11.23).abs() < 1e-9, "{weld:?}");
        let v = view("nut_tab_double", "M8", None);
        is(&v, [38.0, -2.0, 3.6]);
        told(&v, &[("plate_l", 38.0), ("pilot_d", 9.2), ("d", 8.0)]);
        let v = view("plate_threaded", "150 M10", None);
        is(&v, [150.0, 0.0, 20.0]);
        told(&v, &[("width", 150.0), ("t", 20.0), ("holes_apart", 100.0), ("d", 10.0)]);
        assert_eq!(v.hidden.len(), 8, "two sides and two cores for each of two");
        let v = view("nut_angle", "M8", None);
        is(&v, [25.4, 0.0, 25.4]);
        told(&v, &[("foot_l", 25.4), ("height", 25.4), ("t", 3.6), ("hole_at", 9.5), ("pilot_d", 9.2), ("pilot_h", 2.0), ("d", 8.0)]);
        assert!(v.dims.iter().any(|dim| dim.key == "d" && dim.thread.is_some() && dim.round && (dim.from[1] - 11.9).abs() < 1e-9));
        let v = view("stud_flat_slot", "15x3", Some(50.0));
        is(&v, [15.0, 0.0, 50.0]);
        told(&v, &[("width", 15.0), ("len", 50.0), ("slot_w", 5.0), ("slot_h", 10.0), ("slot_at", 15.0), ("mouth", 4.0)]);
        let mouth = v.dims.iter().find(|dim| dim.key == "mouth").unwrap();
        assert!((mouth.from[1] - 38.0).abs() < 1e-9 && (mouth.to[1] - 42.0).abs() < 1e-9, "{mouth:?}");
    }

    /// Writes one sheet of all kinds, from the side and from above, into the file `WELD_ON_DRAWINGS` names.
    #[test]
    #[ignore = "writes a sheet to look through"]
    fn weld_on_all_drawings() {
        use std::fmt::Write;
        const CELL: [f64; 2] = [340.0, 230.0];
        const ACROSS: usize = 4;
        let path = std::env::var("WELD_ON_DRAWINGS").expect("WELD_ON_DRAWINGS names the file");
        let all: Vec<_> = tiles().collect();
        let (wide, high) = (CELL[0] * ACROSS as f64, CELL[1] * all.len().div_ceil(ACROSS) as f64);
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{wide}\" height=\"{high}\" font-family=\"sans-serif\" font-size=\"10\"><rect width=\"100%\" height=\"100%\" fill=\"white\"/>"
        );
        let colour = |ink: WeldPartInk| match ink {
            WeldPartInk::Part => "#c9ced6",
            WeldPartInk::Plate => "#eceef1",
            WeldPartInk::Weld => "#4a86d8",
        };
        for (i, (k, asked)) in all.iter().enumerate() {
            let v = weld_part_outline(asked).unwrap();
            let [x, y] = [CELL[0] * (i % ACROSS) as f64, CELL[1] * (i / ACROSS) as f64];
            for (j, (pieces, lines, hidden)) in
                [(&v.pieces, &v.lines, &v.hidden), (&v.top.pieces, &v.top.lines, &v.top.hidden)].into_iter().enumerate()
            {
                // (each view fits its half of the cell, and the plate is cut off round it)
                let [a, b, c, d] = room(pieces);
                let scale = 120.0 / (b - a).max(d - c);
                let middle = [x + CELL[0] * (0.25 + 0.5 * j as f64), y + 95.0];
                let at = |p: &[f64; 2]| [middle[0] + scale * (p[0] - (a + b) / 2.0), middle[1] - scale * (p[1] - (c + d) / 2.0)];
                let _ = write!(
                    svg,
                    "<svg x=\"{}\" y=\"{}\" width=\"160\" height=\"160\" viewBox=\"{} {} 160 160\">",
                    middle[0] - 80.0,
                    middle[1] - 80.0,
                    middle[0] - 80.0,
                    middle[1] - 80.0
                );
                let outline = |piece: &[[f64; 2]]| piece.iter().map(|p| at(p).map(|v| format!("{v:.2}")).join(",")).collect::<Vec<_>>().join(" ");
                for run in pieces.chunk_by(|a, b| a.0 == b.0) {
                    for (_, piece) in run {
                        let _ = write!(svg, "<polygon points=\"{}\" fill=\"none\" stroke=\"black\" stroke-width=\"2\"/>", outline(piece));
                    }
                    for (ink, piece) in run {
                        let _ = write!(svg, "<polygon points=\"{}\" fill=\"{}\"/>", outline(piece), colour(*ink));
                    }
                }
                for (lines, dash) in [(lines, ""), (hidden, " stroke-dasharray=\"3 2\"")] {
                    for line in lines {
                        let _ = write!(svg, "<polyline points=\"{}\" stroke=\"black\" stroke-width=\"0.7\"{dash}/>", outline(line));
                    }
                }
                svg.push_str("</svg>");
            }
            let length = asked.length.map_or(String::new(), |length| format!(" x {length}"));
            let _ = write!(
                svg,
                "<text x=\"{0}\" y=\"{1}\">{2}</text><text x=\"{0}\" y=\"{3}\">{4}: {5}{length}</text>",
                x + 10.0,
                y + 195.0,
                k.label,
                y + 210.0,
                k.id,
                asked.size.as_deref().unwrap_or_default()
            );
        }
        svg.push_str("</svg>");
        std::fs::write(path, svg).unwrap();
    }

    /// Every listed size draws, and no two dimensions on one line lie beside the same stretch.
    #[test]
    fn weld_on_every_listed_size_has_a_side_view() {
        let up = |dim: &WeldPartDim| usize::from((dim.from[0] - dim.to[0]).abs() < SAME);
        for k in super::super::kinds() {
            for row in k.rows {
                let v = view(k.id, row.size, super::super::default_length(row).filter(|_| !row.lengths.is_empty()));
                assert!(v.dims.len() >= 2 && v.pieces.iter().any(|(ink, _)| *ink == WeldPartInk::Weld), "{} {}", k.id, row.size);
                for (i, a) in v.dims.iter().enumerate() {
                    assert!(a.lane != 0 && a.mm > 0.0, "{} {}: {a:?}", k.id, row.size);
                    let axis = up(a);
                    for b in v.dims.iter().skip(i + 1).filter(|b| b.lane == a.lane && up(b) == axis) {
                        assert!(a.to[axis] <= b.from[axis] + SAME || b.to[axis] <= a.from[axis] + SAME, "{} {}: {a:?} {b:?}", k.id, row.size);
                    }
                }
            }
        }
        assert!(weld_part_outline(&asked("stud_fd", "M9", None)).is_none());
    }
}

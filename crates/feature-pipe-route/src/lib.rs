//! The pipe route planner behind the `pipe_route.*` commands: a route is a 3D centreline of
//! straight segments plus the fittings named on it, and the plan is the pieces a butt-welded
//! line is built from, the way a routing tool builds a route assembly:
//! - a 90° elbow at every square corner, a tee where three segments meet (two of them in line);
//! - a reducer, a valve, a cap or a weld where the route names one;
//! - one pipe per straight span between fitting ports, cut to the span's length.
//!
//! Sizes: Sch 10S, Sch 40 and Sch 80 pipe by NPS, ASME B16.9 butt-weld fittings (long and short
//! radius elbows, straight and reducing tees, concentric reducers, caps). Pipe outside diameters
//! and walls are ASME B36.10 and B36.19; the stainless tube is EN 10253-4 and the copper tube is
//! EN 1057 metric tube with EN 1254 end-feed fittings. A tube size goes by the NPS of its nominal
//! bore: 22 mm copper is NPS 3/4 (DN 20), 28 mm copper NPS 1 (DN 25).
//!
//! Fitting frames (mm), the ports a fitting is placed by:
//! - elbow: port A at the origin, the pipe coming in along +X, the bend turning to +Y; port B at
//!   (A, A, 0) going out along +Y;
//! - tee: centre at the origin, run ports at (∓C, 0, 0), branch port at (0, M, 0) along +Y;
//! - reducer: large port at the origin, small port at (H, 0, 0);
//! - cap: weld end at the origin, the closed end at (E, 0, 0).
//!
//! This crate chooses: which fitting a node takes, its size, what it leaves of each pipe. The
//! geometry it needs (frames, rigid motions, bend angles and setbacks) is solidcore's (`cad-geom`).
//! No kernel and no session: the engine turns the pieces into components, bodies and joints.

use cad_geom::arc_fit::corner_setback;
use cad_geom::frame::{frame, proper_axes};
use cad_geom::rigid::Rigid3;
use cad_geom::vec_geom::line_point_distance;
use cad_geom::vector::{EFF_ZERO_SQ, angle_between, direction_between, direction_cosine, directions_aligned, distance_along};
use cad_values::Vec3;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_math::Vec3Geom;
use std::collections::{BTreeMap, BTreeSet};

/// A rigid placement as the spec and the replies write it, row-major 3 × 4: p' = R p + t.
pub type M34 = [f64; 12];

/// Points closer than this are one route node (mm).
const TOL: f64 = 1e-3;
/// A fitting's point names the node within this distance (mm).
const FIND: f64 = 0.05;
/// The most segments and fittings a route takes.
pub const MAX_SEGMENTS: usize = 2000;
pub const MAX_FITTINGS: usize = 2000;
pub const MAX_VALVES: usize = 200;
/// Two segments run straight on when their directions' cosine is within this of -1.
const STRAIGHT: f64 = 1e-9;
/// Coordinates beyond this are refused (mm).
const MAX_COORD: f64 = 1e7;

// ---- sizes ----------------------------------------------------------------------------------

/// NPS, the library OD (mm), the Sch 10S, Sch 40 and Sch 80 walls (mm).
const PIPE: &[(f64, f64, f64, f64, f64)] = &[
    (0.5, 21.34, 2.11, 2.77, 3.73),
    (0.75, 26.67, 2.11, 2.87, 3.91),
    (1.0, 33.401, 2.77, 3.378, 4.55),
    (1.25, 42.16, 2.77, 3.56, 4.85),
    (1.5, 48.26, 2.77, 3.68, 5.08),
    (2.0, 60.325, 2.77, 3.911, 5.54),
    (2.5, 73.03, 3.05, 5.16, 7.01),
    (3.0, 88.90, 3.05, 5.49, 7.62),
    (4.0, 114.30, 3.05, 6.02, 8.56),
];
/// EN 10253-4 stainless tube ODs and walls where they differ from the NPS steel table
/// (1 in tube is 33.7 x 1.6, not 33.401 Sch 10S).
const EN_TUBE: &[(f64, f64, f64)] = &[(1.0, 33.7, 1.6), (2.5, 63.5, 1.65)];

/// An EN 1057 copper tube size and its EN 1254 end-feed fittings (mm).
struct Copper {
    nps: f64,
    od: f64,
    wall: f64,
    /// The 90° bend, centre to end.
    bend: f64,
    /// The equal tee, centre to end.
    tee: Option<f64>,
}

/// 22 x 1.0 and 28 x 1.0 mm tube.
const COPPER: &[Copper] =
    &[Copper { nps: 0.75, od: 22.0, wall: 1.0, bend: 13.0, tee: None }, Copper { nps: 1.0, od: 28.0, wall: 1.0, bend: 17.0, tee: Some(15.0) }];
/// EN 1254 reducing tee, centre to end of outlet: 28 x 28 x 22 mm.
const COPPER_RTEE_M: &[((f64, f64), f64)] = &[((1.0, 0.75), 15.0)];
/// B16.9 90° long radius elbow, centre to end A.
const ELBOW_LR: &[(f64, f64)] =
    &[(0.5, 38.1), (0.75, 38.1), (1.0, 38.1), (1.25, 47.6), (1.5, 57.2), (2.0, 76.2), (2.5, 95.3), (3.0, 114.3), (4.0, 152.4)];
/// B16.9 straight tee, centre to end of run and outlet C.
const TEE_C: &[(f64, f64)] =
    &[(0.5, 25.4), (0.75, 28.6), (1.0, 38.1), (1.25, 47.6), (1.5, 57.2), (2.0, 63.5), (2.5, 76.2), (3.0, 85.9), (4.0, 104.6)];
/// B16.9 reducing outlet tee, centre to end of outlet M.
const RTEE_M: &[((f64, f64), f64)] = &[((1.0, 0.75), 38.1), ((1.0, 0.5), 38.1), ((2.0, 1.0), 50.8), ((2.0, 1.5), 60.3)];
/// B16.9 concentric reducer, end to end H.
const RED_H: &[((f64, f64), f64)] = &[
    ((1.0, 0.75), 50.8),
    ((1.0, 0.5), 50.8),
    ((1.25, 1.0), 50.8),
    ((2.0, 1.0), 76.2),
    ((2.0, 1.5), 76.2),
    ((1.5, 1.0), 63.5),
    ((1.5, 1.25), 63.5),
    ((2.0, 1.25), 76.2),
    ((3.0, 2.0), 88.9),
    ((2.5, 2.0), 88.9),
];
/// B16.9 cap, length E.
const CAP_E: &[(f64, f64)] = &[(0.5, 25.4), (0.75, 25.4), (1.0, 38.1), (1.5, 38.1), (2.0, 38.1), (2.5, 38.1), (3.0, 50.8)];

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

/// Whether `n` can name a route: its pieces are `<n>_<kind>_<i>`, so it is one component name.
pub fn name_ok(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn look(t: &[(f64, f64)], n: f64) -> Option<f64> {
    t.iter().find(|(k, _)| same(*k, n)).map(|(_, v)| *v)
}

fn look2(t: &[((f64, f64), f64)], n: f64, m: f64) -> Option<f64> {
    t.iter().find(|((a, b), _)| same(*a, n) && same(*b, m)).map(|(_, v)| *v)
}

fn look3(t: &[(f64, f64, f64)], n: f64) -> Option<(f64, f64, f64)> {
    t.iter().find(|r| same(r.0, n)).copied()
}

/// The pipe schedule a route is built in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Schedule {
    #[default]
    #[serde(rename = "40")]
    S40,
    #[serde(rename = "80")]
    S80,
    #[serde(rename = "10S")]
    S10S,
    /// B36.19 Schedule 40S stainless pipe.
    #[serde(rename = "40S")]
    S40S,
    /// EN 1057 copper tube with EN 1254 fittings: 22 x 1.0 mm (NPS 3/4) and 28 x 1.0 mm (NPS 1).
    #[serde(rename = "EN1057")]
    En1057,
    /// EN 10253-4 stainless tube (the sizes in `EN_TUBE`).
    #[serde(rename = "EN")]
    En,
}

/// The elbow a square corner takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Elbow {
    #[default]
    LongRadius,
    ShortRadius,
}

fn copper(n: f64) -> Option<&'static Copper> {
    COPPER.iter().find(|c| same(c.nps, n))
}

/// The pipe OD of NPS `n` in schedule `s`: the library size, except the EN tube sizes, whose OD
/// differs from the NPS table.
pub fn od(n: f64, s: Schedule) -> Option<f64> {
    match s {
        Schedule::En1057 => copper(n).map(|c| c.od),
        Schedule::En => look3(EN_TUBE, n).map(|r| r.1),
        Schedule::S10S | Schedule::S40 | Schedule::S80 | Schedule::S40S => PIPE.iter().find(|r| same(r.0, n)).map(|r| r.1),
    }
}

/// The ASME B36.10/B36.19 OD of NPS `n` (reducers and caps).
pub fn od_b3610(n: f64) -> Option<f64> {
    od(n, Schedule::S10S)
}

pub fn wall(n: f64, s: Schedule) -> Option<f64> {
    let pipe = || PIPE.iter().find(|r| same(r.0, n));
    match s {
        Schedule::En1057 => copper(n).map(|c| c.wall),
        Schedule::En => look3(EN_TUBE, n).map(|r| r.2),
        Schedule::S10S => pipe().map(|r| r.2),
        Schedule::S40 | Schedule::S40S => pipe().map(|r| r.3),
        Schedule::S80 => pipe().map(|r| r.4),
    }
}

/// Bore of the library OD, and of the B36.10 OD.
pub fn bore(n: f64, s: Schedule) -> Option<f64> {
    Some(od(n, s)? - 2.0 * wall(n, s)?)
}

pub fn bore_b3610(n: f64, s: Schedule) -> Option<f64> {
    Some(od_b3610(n)? - 2.0 * wall(n, s)?)
}

/// An elbow's centre to end: B16.9 long radius (1.5 D), short radius (1.0 D, from 1 in up); a
/// copper tube's EN 1254 bend, which has no short radius.
pub fn elbow_a(n: f64, e: Elbow, s: Schedule) -> Option<f64> {
    match (s, e) {
        (Schedule::En1057, Elbow::LongRadius) => copper(n).map(|c| c.bend),
        (Schedule::En1057, Elbow::ShortRadius) => None,
        (_, Elbow::LongRadius) => look(ELBOW_LR, n),
        (_, Elbow::ShortRadius) => (n >= 1.0 && od_b3610(n).is_some()).then_some(n * 25.4),
    }
}

/// A straight tee's centre to end.
pub fn tee_c(n: f64, s: Schedule) -> Option<f64> {
    if s == Schedule::En1057 { copper(n)?.tee } else { look(TEE_C, n) }
}

/// A tee's outlet length: C for a straight tee, M for a reducing outlet.
pub fn tee_m(n: f64, nb: f64, s: Schedule) -> Option<f64> {
    if same(n, nb) {
        return tee_c(n, s);
    }
    look2(if s == Schedule::En1057 { COPPER_RTEE_M } else { RTEE_M }, n, nb)
}

/// A B16.9 reducer's length. No copper reducer is in the tables.
pub fn reducer_h(n1: f64, n2: f64, s: Schedule) -> Option<f64> {
    if s == Schedule::En1057 { None } else { look2(RED_H, n1, n2) }
}

/// A B16.9 cap's length. No copper cap is in the tables.
pub fn cap_e(n: f64, s: Schedule) -> Option<f64> {
    if s == Schedule::En1057 { None } else { look(CAP_E, n) }
}

/// `1`, `0_75`, `2_5`: an NPS in a name.
pub fn nps_s(n: f64) -> String {
    let t = format!("{n}");
    t.replace('.', "_")
}

/// The size tables, as `pipe_route.fittings` lists them.
pub fn library() -> Value {
    let steel = Schedule::S40;
    let pipes: Vec<Value> = PIPE
        .iter()
        .map(|&(n, o, w10s, w40, w80)| {
            json!({"nps": n, "od": o, "od_b3610": od_b3610(n), "od_en": od(n, Schedule::En),
                   "wall": {"10S": w10s, "40": w40, "80": w80, "EN": wall(n, Schedule::En)},
                   "elbow_long_radius": elbow_a(n, Elbow::LongRadius, steel), "elbow_short_radius": elbow_a(n, Elbow::ShortRadius, steel),
                   "tee": tee_c(n, steel), "cap": cap_e(n, steel)})
        })
        .collect();
    let copper: Vec<Value> = COPPER.iter().map(|c| json!({"nps": c.nps, "od": c.od, "wall": c.wall, "elbow": c.bend, "tee": c.tee})).collect();
    let tees = |t: &[((f64, f64), f64)]| -> Vec<Value> { t.iter().map(|((a, b), m)| json!({"nps": a, "nps_branch": b, "m": m})).collect() };
    let red: Vec<Value> = RED_H.iter().map(|((a, b), h)| json!({"nps": a, "nps_small": b, "h": h})).collect();
    json!({"pipes": pipes, "reducing_tees": tees(RTEE_M), "reducers": red, "copper_tubes": copper, "copper_reducing_tees": tees(COPPER_RTEE_M),
           "schedules": ["10S", "40", "40S", "80", "EN", "EN1057"], "elbows": ["long_radius", "short_radius"]})
}

// ---- placements -----------------------------------------------------------------------------

/// The unit direction from `a` to `b`; `None` for one point.
pub fn direction(a: Vec3, b: Vec3) -> Option<Vec3> {
    direction_between(a.into(), b.into()).map(Vec3::from)
}

fn near(a: Vec3, b: Vec3, t: f64) -> bool {
    a.dist(b) < t
}

/// Whether a line runs straight on through a node its two segments leave along `a` and `b`.
fn straight(a: Vec3, b: Vec3) -> bool {
    directions_aligned(a.into(), (-b).into(), 1.0 - STRAIGHT, false)
}

/// The placement of a fitting frame at `origin` with its x along `x` and its y toward `side`;
/// `None` when `side` runs along `x`.
fn placed(origin: Vec3, x: Vec3, side: Vec3) -> Option<Rigid3> {
    let [x, y, z] = frame(x.into(), side.into())?.map(Vec3::from);
    Some(Rigid3 { x, y, z, shift: origin })
}

/// The rigid motion `m` writes; `None` for a scale, shear or mirror (within 1e-6).
pub fn rigid(m: &M34) -> Option<Rigid3> {
    let [xx, yx, zx, px, xy, yy, zy, py, xz, yz, zz, pz] = *m;
    let (axes, shift) = ([[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]], Vec3::new(px, py, pz));
    let [x, y, z] = axes.map(Vec3::from);
    (proper_axes(axes, 1e-6) && shift.is_finite()).then_some(Rigid3 { x, y, z, shift })
}

/// `r` as the replies and `occurrence.move` write it.
fn matrix(r: &Rigid3) -> M34 {
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz], [px, py, pz]] = [r.x, r.y, r.z, r.shift].map(<[f64; 3]>::from);
    [xx, yx, zx, px, xy, yy, zy, py, xz, yz, zz, pz]
}

/// How far a reducer's large end runs past the outlet `joint` it is fitted onto, when that outlet
/// is on the reducer's own line between its ends.
fn joint_overlap(large: Vec3, small: Vec3, joint: Vec3) -> Option<f64> {
    let d = direction(large, small)?;
    let along = distance_along(joint.into(), large.into(), d.into());
    (line_point_distance(large, d, joint) <= FIND && along > FIND && along < large.dist(small) - FIND).then_some(along)
}

// ---- the spec -------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub a: Vec3,
    pub b: Vec3,
    /// The segment's NPS (default: the route's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nps: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Fitting {
    /// Spans the segment between its two points.
    Reducer {
        large: Vec3,
        small: Vec3,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nps: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        nps_small: Option<f64>,
        /// The upstream fitting outlet the reducer is fitted onto when its large end runs past
        /// that outlet (a route built with an overlap). The reducer is held there and the
        /// overlap is recorded, not refused.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        joint: Option<Vec3>,
    },
    /// Its ports on a and b, its spindle along up; `overlap` lets its body run past the next pipe
    /// end (a route built that way), recorded instead of refused.
    Valve {
        lib: String,
        a: Vec3,
        b: Vec3,
        up: Vec3,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        overlap: bool,
    },
    /// Closes an end node.
    Cap { at: Vec3 },
    /// A butt weld between two straight pipes: the pipe is cut there.
    Weld { at: Vec3 },
    /// An end left open (a tee outlet, a weld end).
    Open { at: Vec3 },
}

/// A valve in the route's valve library: its STEP file, its ports and spindle in its part frame;
/// `pre` takes the STEP file's own frame to that part frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Valve {
    pub step: String,
    pub port_a: Vec3,
    pub port_b: Vec3,
    pub up: Vec3,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre: Option<M34>,
    /// Kept as given (a catalogue match, a size): not read.
    #[serde(flatten)]
    pub other: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub name: String,
    /// The route's NPS: segments without their own take it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nps: Option<f64>,
    #[serde(default)]
    pub schedule: Schedule,
    #[serde(default)]
    pub elbow: Elbow,
    /// A polyline: each point to the next is a segment at the route's NPS.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<Vec3>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<Segment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fittings: Vec<Fitting>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub valves: BTreeMap<String, Valve>,
    /// The end a point move holds still (default: the first segment's start).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Vec3>,
    /// The display colours of pipe, fittings and valves (`#rrggbb`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub colours: Option<BTreeMap<String, String>>,
}

impl Spec {
    /// The segments with their NPS filled in: the polyline's, then the listed ones.
    pub fn all_segments(&self) -> Result<Vec<(Vec3, Vec3, f64)>, String> {
        let mut out = Vec::new();
        for w in self.points.windows(2) {
            if let [a, b] = w {
                let n = self.nps.ok_or("`points` need the route's `nps`")?;
                out.push((*a, *b, n));
            }
        }
        for s in &self.segments {
            let n = s.nps.or(self.nps).ok_or("a segment without `nps` needs the route's `nps`")?;
            out.push((s.a, s.b, n));
        }
        Ok(out)
    }

    /// Hostile input first: names, counts, sizes, finite coordinates.
    pub fn check(&self) -> Result<(), String> {
        if !name_ok(&self.name) {
            return Err("`name` must be 1…64 letters, digits, `-` or `_`".into());
        }
        if self.points.len() == 1 {
            return Err("`points` needs at least two points".into());
        }
        let segs = self.points.len().saturating_sub(1) + self.segments.len();
        if segs == 0 {
            return Err("give `points` (a polyline) or `segments`".into());
        }
        if segs > MAX_SEGMENTS || self.fittings.len() > MAX_FITTINGS || self.valves.len() > MAX_VALVES {
            return Err(format!("a route takes at most {MAX_SEGMENTS} segments, {MAX_FITTINGS} fittings and {MAX_VALVES} valves"));
        }
        let fin = |p: &Vec3| <[f64; 3]>::from(*p).iter().all(|v| v.is_finite() && v.abs() <= MAX_COORD);
        let mut pts: Vec<&Vec3> = self.points.iter().collect();
        pts.extend(self.segments.iter().flat_map(|s| [&s.a, &s.b]));
        pts.extend(self.start.iter());
        for f in &self.fittings {
            match f {
                Fitting::Reducer { large, small, joint, .. } => {
                    pts.extend([large, small]);
                    pts.extend(joint.iter());
                }
                Fitting::Valve { a, b, up, .. } => pts.extend([a, b, up]),
                Fitting::Cap { at } | Fitting::Weld { at } | Fitting::Open { at } => pts.push(at),
            }
        }
        for v in self.valves.values() {
            pts.extend([&v.port_a, &v.port_b, &v.up]);
            if v.step.is_empty() || v.step.len() > 4096 {
                return Err("a valve's `step` must be the path of its STEP file".into());
            }
            if let Some(m) = &v.pre
                && rigid(m).is_none()
            {
                return Err("a valve's `pre` must be a rigid 3 × 4 matrix".into());
            }
        }
        if let Some(p) = pts.iter().find(|p| !fin(p)) {
            return Err(format!("{p}: coordinates must be finite and within {MAX_COORD} mm"));
        }
        for (_, _, n) in self.all_segments()? {
            if od(n, self.schedule).is_none() {
                return Err(format!("NPS {n} is not in the pipe table (pipe_route.fittings lists the sizes)"));
            }
        }
        if let Some(c) = &self.colours
            && (c.len() > 8 || c.values().any(|v| v.len() != 7 || !v.starts_with('#') || !v.bytes().skip(1).all(|b| b.is_ascii_hexdigit())))
        {
            return Err("`colours` maps pipe, fitting and valve to #rrggbb".into());
        }
        Ok(())
    }

    /// The spec with every point and direction taken through `m`.
    pub fn transformed(&self, m: &Rigid3) -> Spec {
        let mut s = self.clone();
        let p = |v: &mut Vec3| *v = m.point(*v);
        s.points.iter_mut().for_each(p);
        for g in &mut s.segments {
            g.a = m.point(g.a);
            g.b = m.point(g.b);
        }
        if let Some(st) = &mut s.start {
            *st = m.point(*st);
        }
        for f in &mut s.fittings {
            match f {
                Fitting::Reducer { large, small, joint, .. } => {
                    *large = m.point(*large);
                    *small = m.point(*small);
                    if let Some(j) = joint {
                        *j = m.point(*j);
                    }
                }
                Fitting::Valve { a, b, up, .. } => {
                    *a = m.point(*a);
                    *b = m.point(*b);
                    *up = m.vector(*up);
                }
                Fitting::Cap { at } | Fitting::Weld { at } | Fitting::Open { at } => *at = m.point(*at),
            }
        }
        s
    }

    /// Every point of the spec that a move of `old` (route nodes) takes along `delta`.
    fn moved(&self, old: &[Vec3], delta: Vec3) -> Spec {
        let mv = |p: &mut Vec3| {
            if old.iter().any(|q| near(*p, *q, TOL)) {
                *p += delta;
            }
        };
        let mut s = self.clone();
        s.points.iter_mut().for_each(mv);
        for g in &mut s.segments {
            mv(&mut g.a);
            mv(&mut g.b);
        }
        for f in &mut s.fittings {
            match f {
                Fitting::Reducer { large, small, joint, .. } => {
                    mv(large);
                    mv(small);
                    if let Some(j) = joint {
                        mv(j);
                    }
                }
                Fitting::Valve { a, b, .. } => {
                    mv(a);
                    mv(b);
                }
                Fitting::Cap { at } | Fitting::Weld { at } | Fitting::Open { at } => mv(at),
            }
        }
        // The anchor is a route node too: when the move takes it, it goes with the points so the
        // next carried move still finds it.
        if let Some(start) = &mut s.start {
            mv(start);
        }
        s
    }
}

// ---- the route graph ------------------------------------------------------------------------

struct Graph {
    pts: Vec<Vec3>,
    /// [i, j, nps]
    edges: Vec<(usize, usize, f64)>,
}

impl Graph {
    fn new(segs: &[(Vec3, Vec3, f64)]) -> Graph {
        let mut g = Graph { pts: Vec::new(), edges: Vec::new() };
        for &(a, b, n) in segs {
            let (i, j) = (g.node(a), g.node(b));
            if i != j {
                g.edges.push((i, j, n));
            }
        }
        g
    }
    fn node(&mut self, p: Vec3) -> usize {
        if let Some(k) = self.pts.iter().position(|q| near(p, *q, TOL)) {
            return k;
        }
        self.pts.push(p);
        self.pts.len() - 1
    }
    fn find(&self, p: Vec3) -> Result<usize, String> {
        self.pts.iter().position(|q| near(p, *q, FIND)).ok_or_else(|| format!("no route node at {p}"))
    }
    fn pt(&self, k: usize) -> Vec3 {
        self.pts.get(k).copied().unwrap_or_default()
    }
    fn nps(&self, e: usize) -> f64 {
        self.edges.get(e).map_or(0.0, |x| x.2)
    }
    /// The edges at node k: (edge, unit direction away from k, the other node).
    fn inc(&self, k: usize) -> Vec<(usize, Vec3, usize)> {
        let mut out = Vec::new();
        for (e, &(i, j, _)) in self.edges.iter().enumerate() {
            let other = if i == k {
                j
            } else if j == k {
                i
            } else {
                continue;
            };
            // An edge's two nodes are apart, so it always has a direction.
            if let Some(d) = direction(self.pt(k), self.pt(other)) {
                out.push((e, d, other));
            }
        }
        out
    }
}

// ---- the plan -------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Pipe,
    Elbow,
    Tee,
    Reducer,
    Cap,
    Valve,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Pipe => "pipe",
            Kind::Elbow => "elbow",
            Kind::Tee => "tee",
            Kind::Reducer => "reducer",
            Kind::Cap => "cap",
            Kind::Valve => "valve",
        }
    }
}

/// One piece of the route: a fitting placed by `matrix` (from its frame), or a pipe from `a` to
/// `b`; `ports` are where it is welded to its neighbours.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub name: String,
    pub kind: Kind,
    /// The fitting's size key (`elbow90_2`, `tee_1x0_75`) or the valve's library key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lib: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matrix: Option<M34>,
    pub ports: Vec<Vec3>,
    pub nps: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nps_small: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<Vec3>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<Vec3>,
    /// A pipe's cut length (mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// How far a valve's body runs past its span (mm), when the route allows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap: Option<f64>,
    /// An elbow's corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner: Option<Vec3>,
    /// An elbow's bend angle in degrees (90 for a square corner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
}

impl Piece {
    fn new(kind: Kind, nps: f64, ports: Vec<Vec3>) -> Piece {
        Piece {
            name: String::new(),
            kind,
            lib: None,
            matrix: None,
            ports,
            nps,
            nps_small: None,
            a: None,
            b: None,
            length: None,
            step: None,
            overlap: None,
            corner: None,
            angle: None,
        }
    }
}

fn round4(x: f64) -> f64 {
    (x * 1e4).round() / 1e4
}

/// A fitting's "up" when the route gives none: world Z, or world X for a vertical run.
fn default_up(d: Vec3) -> Vec3 {
    if d.z.abs() < 0.9 { Vec3::Z } else { Vec3::X }
}

/// The pieces of the route, in build order: the spec's reducers and valves, then the node
/// fittings (caps, elbows, tees), then the pipes; each named `<route>_<kind>_<n>`.
pub fn plan(spec: &Spec) -> Result<Vec<Piece>, String> {
    spec.check()?;
    let segs = spec.all_segments()?;
    let sch = spec.schedule;
    let g = Graph::new(&segs);
    // (node, edge) → the length of the edge the fitting at that node takes; None: the whole edge.
    let mut occ: BTreeMap<(usize, usize), Option<f64>> = BTreeMap::new();
    let mut pieces = Vec::new();
    let mut used: BTreeSet<usize> = BTreeSet::new();
    let mut named: BTreeMap<usize, &Fitting> = BTreeMap::new();
    for f in &spec.fittings {
        let (a, b) = match f {
            Fitting::Cap { at } | Fitting::Weld { at } | Fitting::Open { at } => {
                named.insert(g.find(*at)?, f);
                continue;
            }
            Fitting::Reducer { large, small, .. } => (*large, *small),
            Fitting::Valve { a, b, .. } => (*a, *b),
        };
        let (ia, ib) = (g.find(a)?, g.find(b)?);
        let e =
            g.inc(ia).into_iter().find(|x| x.2 == ib).map(|x| x.0).ok_or_else(|| format!("fitting ports {a} {b} are not the ends of one segment"))?;
        occ.insert((ia, e), None);
        occ.insert((ib, e), None);
        used.insert(e);
        let (pa, pb) = (g.pt(ia), g.pt(ib));
        let d = direction(pa, pb).ok_or_else(|| format!("fitting ports {a} {b} are one point"))?;
        let span = pa.dist(pb);
        match f {
            Fitting::Reducer { nps, nps_small, joint, .. } => {
                let other = |k: usize| g.inc(k).into_iter().find(|x| x.0 != e).map(|x| g.nps(x.0));
                let n1 = nps.or_else(|| other(ia)).ok_or("a reducer at an open end needs its `nps`")?;
                let n2 = nps_small.or_else(|| other(ib)).ok_or("a reducer at an open end needs its `nps_small`")?;
                if let (Some(given), Some(pipe)) = (*nps, other(ia))
                    && !same(given, pipe)
                {
                    return Err(format!("the reducer at {pa}: its large end is NPS {given} but the pipe there is NPS {pipe}"));
                }
                if let (Some(given), Some(pipe)) = (*nps_small, other(ib))
                    && !same(given, pipe)
                {
                    return Err(format!("the reducer at {pb}: its small end is NPS {given} but the pipe there is NPS {pipe}"));
                }
                let h = reducer_h(n1, n2, sch).ok_or_else(|| format!("no {n1} × {n2} reducer in the library"))?;
                if (span - h).abs() > FIND {
                    return Err(format!("reducer {n1} × {n2}: its span {span:.2} mm is not its length H {h} mm"));
                }
                let mut pc = Piece::new(Kind::Reducer, n1, vec![pa, pb]);
                pc.matrix = placed(pa, d, default_up(d)).map(|r| matrix(&r));
                pc.lib = Some(format!("reducer_{}x{}", nps_s(n1), nps_s(n2)));
                pc.nps_small = Some(n2);
                // A reducer fitted straight onto a fitting's outlet: its large end runs past
                // that outlet, so the outlet is inside the reducer's body. Add the outlet as a
                // contact port (the weld the route really makes) and record the overlap.
                if let Some(j) = joint
                    && let Some(along) = joint_overlap(pa, pb, *j)
                {
                    pc.overlap = Some(round4(along));
                    pc.ports.push(*j);
                }
                pieces.push(pc);
            }
            Fitting::Valve { lib, up, overlap, .. } => {
                let v = spec.valves.get(lib).ok_or_else(|| format!("valve `{lib}` is not in the route's `valves`"))?;
                let ln = v.port_a.dist(v.port_b);
                let ax = direction(v.port_a, v.port_b).filter(|_| ln >= TOL).ok_or_else(|| format!("valve `{lib}`: its ports are one point"))?;
                // From the valve's own ports and spindle to the route's, after `pre`.
                let (Some(own), Some(world)) = (placed(v.port_a, ax, v.up), placed(pa, d, *up)) else {
                    return Err(format!("valve `{lib}`: its spindle (`up`) runs along its ports"));
                };
                let mut m = own.inverse().then(&world);
                if let Some(pre) = &v.pre {
                    m = rigid(pre).ok_or("a valve's `pre` must be a rigid 3 × 4 matrix")?.then(&m);
                }
                let mut pc = Piece::new(Kind::Valve, g.nps(e), vec![pa, pb]);
                pc.matrix = Some(matrix(&m));
                pc.lib = Some(lib.clone());
                pc.step = Some(v.step.clone());
                if (span - ln).abs() > FIND {
                    if !(*overlap && ln > span) {
                        return Err(format!("valve `{lib}` is {ln:.2} mm port to port on a {span:.2} mm span"));
                    }
                    pc.overlap = Some(round4(ln - span));
                }
                pieces.push(pc);
            }
            _ => {}
        }
    }
    for k in 0..g.pts.len() {
        let p = g.pt(k);
        let all = g.inc(k);
        if let Some(f) = named.get(&k) {
            if let Fitting::Weld { .. } = f {
                let in_line = matches!(all.as_slice(), [x, y] if straight(x.1, y.1));
                if !in_line {
                    return Err(format!("the weld at {p} is not between two straight segments"));
                }
                if let [x, y] = all.as_slice()
                    && !same(g.nps(x.0), g.nps(y.0))
                {
                    return Err(format!("the weld at {p} joins NPS {} and {}: a weld joins pipes of one size", g.nps(x.0), g.nps(y.0)));
                }
                continue;
            }
            let [(e, d, _)] = all.as_slice() else {
                return Err(format!("the cap or open end at {p} is not on an end node"));
            };
            if let Fitting::Cap { .. } = f {
                let n = g.nps(*e);
                let mut pc = Piece::new(Kind::Cap, n, vec![p]);
                pc.matrix = placed(p, -*d, default_up(*d)).map(|r| matrix(&r));
                pc.lib = Some(format!("cap_{}", nps_s(n)));
                cap_e(n, sch).ok_or_else(|| format!("no NPS {n} cap in the library"))?;
                pieces.push(pc);
            }
            occ.entry((k, *e)).or_insert(Some(0.0));
            continue;
        }
        let free: Vec<_> = all.iter().filter(|x| !used.contains(&x.0)).cloned().collect();
        if all.len() == 2 && free.len() == 2 {
            let ((e1, d1, o1), (e2, d2, o2)) = match free.as_slice() {
                [x, y] => (*x, *y),
                _ => continue,
            };
            if straight(d1, d2) {
                continue;
            }
            // The turn the line makes there, from the first leg's way in to the second's way out.
            let turn = angle_between((-d1).into(), d2.into(), EFF_ZERO_SQ).filter(|t| *t > 1e-6 && *t < std::f64::consts::PI - 1e-6);
            let (Some(turn), Some(setback)) = (turn, corner_setback(g.pt(o1), p, g.pt(o2))) else {
                return Err(format!("the corner at {p} has no bend angle: the line folds back on itself"));
            };
            let n = g.nps(e1);
            if !same(g.nps(e2), n) {
                return Err(format!("the elbow at {p} joins NPS {n} and {}", g.nps(e2)));
            }
            let r = elbow_a(n, spec.elbow, sch).ok_or_else(|| format!("no NPS {n} {:?} elbow in the library", spec.elbow))?;
            // The bend's ends sit at its tangent points: t = R tan(A/2) from the corner. For a
            // 90 deg elbow t = R, the B16.9 centre-to-end; a sloped leg takes the same bend cut
            // to its own angle.
            let t = r * setback;
            if !t.is_finite() {
                return Err(format!("the bend at {p} needs a tangent length beyond the library's {r} mm radius"));
            }
            let mut pc = Piece::new(Kind::Elbow, n, vec![p + d1 * t, p + d2 * t]);
            pc.matrix = placed(p + d1 * t, -d1, d2).map(|r| matrix(&r));
            pc.lib = Some(format!("elbow90_{}{}", nps_s(n), if spec.elbow == Elbow::ShortRadius { "_sr" } else { "" }));
            pc.corner = Some(p);
            pc.angle = Some(round4(turn.to_degrees()));
            occ.insert((k, e1), Some(t));
            occ.insert((k, e2), Some(t));
            pieces.push(pc);
        } else if all.len() == 3 && free.len() == 3 {
            let pair = free.iter().flat_map(|x| free.iter().map(move |y| (x, y))).find(|(x, y)| x.0 < y.0 && straight(x.1, y.1));
            let Some((r1, r2)) = pair else {
                return Err(format!("the tee at {p} has no straight run"));
            };
            let Some(br) = free.iter().find(|x| x.0 != r1.0 && x.0 != r2.0) else { continue };
            if direction_cosine(br.1.into(), r1.1.into(), 0.0).is_none_or(|c| c.abs() > 1e-6) {
                return Err(format!("the tee at {p}: its branch is not square to its run"));
            }
            let (n, nb) = (g.nps(r1.0), g.nps(br.0));
            if !same(g.nps(r2.0), n) {
                return Err(format!("the tee at {p} joins NPS {n} and {} on its run", g.nps(r2.0)));
            }
            let c = tee_c(n, sch).ok_or_else(|| format!("no NPS {n} tee in the library"))?;
            let m = tee_m(n, nb, sch).ok_or_else(|| format!("no {n} × {nb} tee in the library"))?;
            let mut pc = Piece::new(Kind::Tee, n, vec![p + r1.1 * c, p + r2.1 * c, p + br.1 * m]);
            pc.matrix = placed(p, r2.1, br.1).map(|r| matrix(&r));
            pc.lib = Some(format!("tee_{}{}", nps_s(n), if same(nb, n) { String::new() } else { format!("x{}", nps_s(nb)) }));
            if !same(nb, n) {
                pc.nps_small = Some(nb);
            }
            occ.insert((k, r1.0), Some(c));
            occ.insert((k, r2.0), Some(c));
            occ.insert((k, br.0), Some(m));
            pieces.push(pc);
        } else if all.len() == 3 {
            // A fitting (a valve or a reducer) owns one of the three arms: no free span is left
            // for a tee, so the junction cannot be connected.
            return Err(format!("a fitting occupies an arm of the junction at {p}: no tee fits there"));
        } else if all.len() == 2 && free.len() == 1 {
            // One arm is a fitting's port: a pipe can only run straight into it.
            let Some(f) = free.first() else { continue };
            let Some(o) = all.iter().find(|x| x.0 != f.0) else { continue };
            if !straight(f.1, o.1) {
                return Err(format!("the fitting at {p} meets a pipe at an angle: no elbow fits between them"));
            }
        } else if all.len() == 2 && free.is_empty() {
            // Two fittings meet at the node: their ports must be in line.
            let (Some(a), Some(b)) = (all.first(), all.get(1)) else { continue };
            if !straight(a.1, b.1) {
                return Err(format!("the fittings at {p} meet at an angle: no elbow fits between them"));
            }
        } else if all.len() > 3 {
            return Err(format!("{} segments meet at {p}", all.len()));
        }
    }
    // Pipes: each chain of free edges through straight-through nodes.
    let through = |k: usize| {
        let inc = g.inc(k);
        let free: Vec<_> = inc.iter().filter(|x| !used.contains(&x.0)).collect();
        !named.contains_key(&k) && inc.len() == 2 && matches!(free.as_slice(), [x, y] if straight(x.1, y.1))
    };
    let mut seen = BTreeSet::new();
    for (e0, &(i0, j0, n)) in g.edges.iter().enumerate() {
        if used.contains(&e0) || seen.contains(&e0) {
            continue;
        }
        seen.insert(e0);
        let mut ends = Vec::new();
        for (start, _) in [(i0, j0), (j0, i0)] {
            let (mut k, mut prev) = (start, e0);
            let mut steps = 0;
            while through(k) && steps <= g.edges.len() {
                steps += 1;
                let Some(e2) = g.inc(k).into_iter().find(|x| x.0 != prev && !used.contains(&x.0)).map(|x| x.0) else { break };
                if !same(g.nps(e2), n) {
                    return Err(format!("the NPS changes at {} without a reducer", g.pt(k)));
                }
                seen.insert(e2);
                prev = e2;
                let Some(&(ii, jj, _)) = g.edges.get(e2) else { break };
                k = if ii == k { jj } else { ii };
            }
            ends.push((k, prev));
        }
        let [(ka, ea), (kb, eb)] = ends.as_slice() else { continue };
        let Some(d) = direction(g.pt(*ka), g.pt(*kb)) else { continue };
        let take = |k: usize, e: usize| occ.get(&(k, e)).copied().flatten().unwrap_or(0.0);
        let pa = g.pt(*ka) + d * take(*ka, *ea);
        let pb = g.pt(*kb) - d * take(*kb, *eb);
        let ln = distance_along(pb.into(), pa.into(), d.into());
        if ln < -0.01 {
            // A reducer fitted onto a fitting's outlet overlaps that outlet; the short edge
            // between the fitting's centre and the reducer's large end is the overlap, not a pipe.
            let overlap = spec.fittings.iter().any(|f| {
                let Fitting::Reducer { large, small, joint: Some(j), .. } = f else { return false };
                (near(*large, g.pt(*ka), FIND) || near(*large, g.pt(*kb), FIND)) && joint_overlap(*large, *small, *j).is_some()
            });
            if !overlap {
                return Err(format!("fittings overlap by {:.2} mm between {} and {}", -ln, g.pt(*ka), g.pt(*kb)));
            }
        }
        if ln > 0.01 {
            let mut pc = Piece::new(Kind::Pipe, n, vec![pa, pb]);
            pc.a = Some(pa);
            pc.b = Some(pb);
            pc.length = Some(round4(ln));
            pieces.push(pc);
        }
    }
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for p in &mut pieces {
        let base = if p.kind == Kind::Pipe { format!("pipe_{}", nps_s(p.nps)) } else { p.kind.word().to_string() };
        let c = count.entry(base.clone()).or_insert(0);
        *c += 1;
        p.name = format!("{}_{base}_{c}", spec.name);
    }
    Ok(pieces)
}

/// Move the route node at `at` by `delta`. With `carry`, every node beyond it (away from the
/// route's start) moves with it, as a dragged leg does; the fittings named by those points
/// follow. Returns the new spec and how many nodes moved.
pub fn move_point(spec: &Spec, at: Vec3, delta: Vec3, carry: bool) -> Result<(Spec, usize), String> {
    let segs = spec.all_segments()?;
    let g = Graph::new(&segs);
    let k0 = g.find(at)?;
    let mut moved: BTreeSet<usize> = BTreeSet::from([k0]);
    if carry {
        let first = segs.first().map(|s| s.0).ok_or("the route has no segments")?;
        let start = g.find(spec.start.unwrap_or(first))?;
        // The path from k0 back to the start: those nodes stay.
        let mut prev: BTreeMap<usize, Option<usize>> = BTreeMap::from([(k0, None)]);
        let mut stack = vec![k0];
        while let Some(x) = stack.pop() {
            for (_, _, o) in g.inc(x) {
                if let std::collections::btree_map::Entry::Vacant(v) = prev.entry(o) {
                    v.insert(Some(x));
                    stack.push(o);
                }
            }
        }
        let mut back = BTreeSet::new();
        let mut p = Some(start);
        while let Some(x) = p {
            if x == k0 {
                break;
            }
            back.insert(x);
            p = prev.get(&x).copied().flatten();
        }
        let mut stack = vec![k0];
        while let Some(x) = stack.pop() {
            for (_, _, o) in g.inc(x) {
                if moved.contains(&o) || back.contains(&o) {
                    continue;
                }
                moved.insert(o);
                stack.push(o);
            }
        }
    }
    let old: Vec<Vec3> = moved.iter().map(|&k| g.pt(k)).collect();
    Ok((spec.moved(&old, delta), moved.len()))
}

/// The route's nodes: every point segments meet at or end on, in order.
pub fn nodes(spec: &Spec) -> Result<Vec<Vec3>, String> {
    Ok(Graph::new(&spec.all_segments()?).pts)
}

// ---- the welds ------------------------------------------------------------------------------

/// Which piece each piece is welded to, so that every piece is held once by one already held:
/// (holder, piece) index pairs, the first pipe the root. Pieces touching nothing held come back
/// in the second list.
pub fn welds(pieces: &[Piece]) -> (Vec<(usize, usize)>, Vec<usize>) {
    let Some(root) = pieces.iter().position(|p| p.kind == Kind::Pipe).or(if pieces.is_empty() { None } else { Some(0) }) else {
        return (Vec::new(), Vec::new());
    };
    let mut held = vec![root];
    let mut rest: Vec<usize> = (0..pieces.len()).filter(|&i| i != root).collect();
    let mut out = Vec::new();
    'outer: while !rest.is_empty() {
        for (ri, &i) in rest.iter().enumerate() {
            let Some(p) = pieces.get(i) else { continue };
            let q =
                held.iter().copied().find(|&h| pieces.get(h).is_some_and(|hp| p.ports.iter().any(|a| hp.ports.iter().any(|b| near(*a, *b, FIND)))));
            if let Some(h) = q {
                out.push((h, i));
                held.push(i);
                rest.remove(ri);
                continue 'outer;
            }
        }
        break;
    }
    (out, rest)
}

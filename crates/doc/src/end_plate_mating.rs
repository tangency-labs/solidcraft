//! An Endplate Connector's Mating Surface: per end, the member face its end plate bolts to
//! ([`mating_face`]), what the kernel's wall scan finds across that face (one query per end: the
//! holes, the plate and scan lines across it), the ends grouped into kinds of mating face and
//! their check lines ([`mating_kinds`]). Nothing is stored: it is all found again from the model.
use crate::end_plate::{EndFrame, HoleAt, PlateNums, along, end_frame, holes_at, misfit, nums, seg_dist, slot_ends};
use crate::expr::{Kind, Value};
use crate::{Document, Feature, FeatureKind, ModelBody, ModelState, frame};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3, WallQuery, WallRun, WallScan, WallVerdict};
use solidcraft_kernel::{self as kernel, BoolOp};
use std::collections::BTreeMap;

/// The farthest a plate stands off its mating face and still finds it, mm.
pub const MAX_GAP: f64 = 10.0;
/// How far the scan lines reach past the plate, mm.
const MARGIN: f64 = 30.0;
/// The widest spacing of the scan lines, mm (wider only when [`MAX_LINES`] would not cover).
const SPACING: f64 = 2.0;
/// The most scan lines one end gets (the kernel's cap).
const MAX_LINES: usize = 256;
/// Points round each hole's rim.
const RIM: usize = 16;
/// Points along each side of the grid over the plate.
const GRID: usize = 32;
/// The deepest the scan looks past the face, mm (the kernel's cap).
const MAX_REACH: f64 = 2000.0;
/// How nearly a face's outward normal must point against the plate's to face it (cosine).
const FACING: f64 = 1.0 - 1e-6;

/// The face an end plate bolts to: its body, its index in the body's record, how far the plate
/// stands off it (mm) and whether the body is an Endplate Connector's plate.
#[derive(Clone, Debug, PartialEq)]
pub struct MatingFace {
    pub body: String,
    pub face: usize,
    pub gap: f64,
    pub plate_body: bool,
}

/// What a mating hole meets ([`HoleVerdict`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoleState {
    /// Its centre and rim all on flat plate.
    Clear,
    /// An existing hole of the face at least its size: one bolt through both.
    Shared,
    OnRoot,
    OnCorner,
    /// Structure behind the wall (a web, a stiffener) or standing in front of it.
    Behind,
    Off,
    /// Plate to plate: the other plate has no hole here.
    NoPartner,
    /// Partly over an existing hole of the face.
    Overlap,
}

/// A mating hole's state, and for a clear one its clearance (mm) to the nearest area that is not
/// flat plate (none when the scan found none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoleVerdict {
    pub state: HoleState,
    pub clearance: Option<f64>,
}

/// One kind of mating face: the ends whose scans match, relative to the plate. Coordinates are
/// plate coordinates (the end plate's plane, `hand` applied: the type's own hole coordinates).
#[derive(Clone, Debug, PartialEq)]
pub struct MatingKind {
    pub label: String,
    /// The ends' numbers.
    pub ends: Vec<u32>,
    /// The first wall's thickness, mm.
    pub thickness: f64,
    pub tube: bool,
    pub taper: bool,
    /// The face's loops, outer first then its holes, per region.
    pub outline: Vec<Vec<[f64; 2]>>,
    /// Each scan line, from its first point to its second, with its runs.
    pub lines: Vec<(([f64; 2], [f64; 2]), Vec<WallRun>)>,
    /// One per hole of the type.
    pub holes: Vec<HoleVerdict>,
    /// The verdicts at a grid of points over the plate.
    pub plate_on: Vec<WallVerdict>,
    pub gap: f64,
    /// The Endplate Connector plate the ends bolt to, by body name.
    pub plate_to_plate: Option<String>,
}

/// The face the plate of `fr` bolts to: a planar face of a body of `st` lying in the plate's
/// outer face `outer` (plate coordinates: `fr.plane`'s x and y), or up to `max_gap` beyond it
/// along the plate's outward normal, facing the plate and overlapping its `outline`. The nearest
/// wins, then the largest overlap. Candidates are the bodies of the feature's component but the
/// end's member; the end's own plate never qualifies, its faces there facing away.
pub fn mating_face(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    fr: &EndFrame,
    outer: Plane,
    outline: &[[f64; 2]],
    max_gap: f64,
) -> Option<MatingFace> {
    let n = fr.plane.normal() * f64::from(fr.hand);
    let corners: Vec<Vec2> = outline.iter().map(|q| Vec2::new(q[0], q[1])).collect();
    let plate = [Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }];
    let mut best: Option<(f64, f64, MatingFace)> = None;
    // ponytail: bodies placed in another component or with an offset are not candidates (their
    // frame isn't mapped); map them when a frame bolts across components.
    let candidates =
        st.bodies.iter().filter(|b| b.name != fr.body && doc.model_body_component(b) == f.component && doc.model_body_offset(b).is_none());
    for b in candidates {
        let tol = tolerance(b);
        for i in 0..b.body.face_count() {
            let Some(p) = b.body.planar_face(i) else { continue };
            let gap = along(outer.origin, n, p.origin);
            let parallel = along(Vec3::ZERO, n, p.normal()).abs() > FACING;
            if !(parallel && gap > -tol && gap <= max_gap + tol) || best.as_ref().is_some_and(|(g, ..)| gap > g + tol) {
                continue;
            }
            let Some(regions) = face_regions(b, i, &outer, n, gap, tol) else { continue };
            let overlap = kernel::planar_regions_boolean(&regions, &plate, BoolOp::Intersect, tol).map_or(0.0, |r| r.iter().map(area).sum());
            if overlap > tol && best.as_ref().is_none_or(|(g, a, _)| gap < g - tol || overlap > *a) {
                let plate_body = doc.feature(b.feature).is_some_and(|s| matches!(s.kind, FeatureKind::FrameEndPlate { .. }));
                best = Some((gap, overlap, MatingFace { body: b.name.clone(), face: i, gap, plate_body }));
            }
        }
    }
    best.map(|(.., m)| m)
}

/// Face `face` of `b` as regions in plate coordinates, when it lies `gap` beyond `outer` along `n`
/// and faces against `n`.
fn face_regions(b: &ModelBody, face: usize, outer: &Plane, n: Vec3, gap: f64, tol: f64) -> Option<Vec<Region2>> {
    let at = Plane::new(outer.origin + n * gap, outer.x, outer.y)?;
    let regions: Vec<Region2> = kernel::planar_faces_on(&b.body, &at, tol)
        .ok()?
        .into_iter()
        .filter(|g| g.face == face && along(Vec3::ZERO, n, g.outward) < -FACING)
        .flat_map(|g| g.regions)
        .collect();
    (!regions.is_empty()).then_some(regions)
}

/// The kernel's zone tolerance for a body of `b`'s size.
fn tolerance(b: &ModelBody) -> f64 {
    let size = b.body.exact_bounds().map_or(1000.0, |bb| (bb.max - bb.min).len());
    kernel::affine::zone_tolerance_for_size(if size.is_finite() { size } else { 1000.0 })
}

fn area(r: &Region2) -> f64 {
    let a = |lp: &Loop2| kernel::affine::loop_signed_area(lp).map_or(0.0, |s| s.value.abs());
    a(&r.outer) - r.holes.iter().map(a).sum::<f64>()
}

/// The points every end is asked about, in plate coordinates: per hole its centre and rim, then
/// a grid over the plate.
struct Asked {
    points: Vec<[f64; 2]>,
    /// Each hole's points, by range in `points`.
    holes: Vec<std::ops::Range<usize>>,
    /// The grid's.
    plate: std::ops::Range<usize>,
    /// The plate's outline (corner chamfers cut).
    outline: Vec<[f64; 2]>,
    /// Each hole's slot ends and radius, for clearances.
    capsules: Vec<(Vec2, Vec2, f64)>,
}

fn asked(p: &PlateNums, holes: &[HoleAt], hole: f64, slot: f64) -> Asked {
    let r = hole / 2.0;
    let mut points = Vec::new();
    let mut ranges = Vec::with_capacity(holes.len());
    let mut capsules = Vec::with_capacity(holes.len());
    for h in holes {
        let start = points.len();
        let (a, b) = slot_ends(h, slot);
        points.push([h.x, h.y]);
        for i in 0..RIM {
            let t = std::f64::consts::TAU * i as f64 / RIM as f64;
            let (c, s) = (t.cos(), t.sin());
            // The half circle round the slot end the direction points to.
            let end = if (if h.vertical { s } else { c }) >= 0.0 { b } else { a };
            points.push([end.x + r * c, end.y + r * s]);
        }
        if slot > 0.0 {
            // The middles of the slot's straight sides.
            let side = if h.vertical { [r, 0.0] } else { [0.0, r] };
            points.push([h.x + side[0], h.y + side[1]]);
            points.push([h.x - side[0], h.y - side[1]]);
        }
        ranges.push(start..points.len());
        capsules.push((a, b, r));
    }
    let start = points.len();
    for i in 0..GRID {
        for j in 0..GRID {
            let at = |lo: f64, hi: f64, k: usize| lo + (hi - lo) * (k as f64 + 0.5) / GRID as f64;
            points.push([at(p.x0, p.x1, i), at(p.y0, p.y1, j)]);
        }
    }
    let plate = start..points.len();
    let c = p.ch[0].max(0.0);
    let outline = if c > 0.0 {
        vec![
            [p.x0 + c, p.y0],
            [p.x1 - c, p.y0],
            [p.x1, p.y0 + c],
            [p.x1, p.y1 - c],
            [p.x1 - c, p.y1],
            [p.x0 + c, p.y1],
            [p.x0, p.y1 - c],
            [p.x0, p.y0 + c],
        ]
    } else {
        vec![[p.x0, p.y0], [p.x1, p.y0], [p.x1, p.y1], [p.x0, p.y1]]
    };
    Asked { points, holes: ranges, plate, outline, capsules }
}

/// The scan lines over the plate's bounds and [`MARGIN`] round them, at most [`SPACING`] apart:
/// along x, stepped along y, when `along_x` (the face runs along y), else the other way.
fn scan_lines(p: &PlateNums, along_x: bool) -> Vec<([f64; 2], [f64; 2])> {
    let (lo, hi) = ([p.x0 - MARGIN, p.y0 - MARGIN], [p.x1 + MARGIN, p.y1 + MARGIN]);
    let (k, l) = if along_x { (1, 0) } else { (0, 1) };
    let span = hi[k] - lo[k];
    let count = ((span / SPACING).ceil() as usize + 1).clamp(2, MAX_LINES);
    (0..count)
        .map(|i| {
            let s = lo[k] + span * i as f64 / (count - 1) as f64;
            let (mut a, mut b) = ([0.0; 2], [0.0; 2]);
            (a[k], b[k], a[l], b[l]) = (s, s, lo[l], hi[l]);
            (a, b)
        })
        .collect()
}

/// What one end's scan found.
struct Read {
    number: u32,
    face: MatingFace,
    label: String,
    outline: Vec<Vec<[f64; 2]>>,
    lines: Vec<([f64; 2], [f64; 2])>,
    scan: WallScan,
    tol: f64,
}

/// The kinds of mating face of the ends of `f`, the state `before` it was evaluated on giving the
/// ends' frames and the state `after` it holding its plates and the candidate bodies (those that
/// exist at its evaluation), with their check lines. Empty for a connector without a Mating
/// Surface or whose numbers don't evaluate.
pub fn mating_kinds(doc: &Document, f: &Feature, before: &ModelState, after: &ModelState) -> (Vec<MatingKind>, Vec<String>) {
    let FeatureKind::FrameEndPlate { variant, ends, .. } = &f.kind else { return Default::default() };
    let vals = doc.evaluation_values();
    let frames: Vec<(u32, EndFrame)> = ends
        .iter()
        .filter_map(|e| {
            end_frame(doc, &vals, f.component, before, e).ok().filter(|fr| misfit(variant, &fr.variant).is_none()).map(|fr| (e.number, fr))
        })
        .collect();
    kinds(doc, &vals, f, after, &frames)
}

/// [`mating_kinds`] for the ends of `f` fitted at `ends` (number and frame), in `st`, the state
/// after `f` placed its plates.
pub(crate) fn kinds(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    ends: &[(u32, EndFrame)],
) -> (Vec<MatingKind>, Vec<String>) {
    let FeatureKind::FrameEndPlate { mark, ends: all, plate, holes, bolt, slot, mating: Some(m), direction, .. } = &f.kind else {
        return Default::default();
    };
    let len = |e: &crate::Expr| crate::eval::val(vals, e, Kind::Length);
    let Ok((ep, at)) = nums(vals, plate, bolt, slot).and_then(|ep| Ok((ep, holes_at(vals, holes)?))) else { return Default::default() };
    let (Ok(hole), Ok(mslot)) = (m.hole.as_ref().map_or(Ok(ep.hole), len), len(&m.slot)) else { return Default::default() };
    let finite =
        [ep.x0, ep.x1, ep.y0, ep.y1, ep.t, hole, mslot].iter().all(|v| v.is_finite()) && at.iter().all(|h| h.x.is_finite() && h.y.is_finite());
    if !(finite && hole > 0.0 && mslot >= 0.0 && ep.x1 > ep.x0 && ep.y1 > ep.y0) {
        return Default::default();
    }
    let ask = asked(&ep, &at, hole, mslot);
    let outer_z = if *direction == crate::end_cap::Direction::Inward { 0.0 } else { ep.t };
    let gap_of = |number: u32| {
        let end = all.iter().find(|e| e.number == number)?;
        let FeatureKind::FrameMember { gap: Some(g), .. } = &doc.feature(end.member.feature.0)?.kind else { return None };
        len(g).ok().filter(|g| g.is_finite() && *g > 0.0)
    };
    let mut reads: Vec<Read> = Vec::new();
    let mut nothing: Vec<u32> = Vec::new();
    for (number, fr) in ends {
        match read_end(doc, vals, f, st, fr, &ep, &ask, outer_z, gap_of(*number).unwrap_or(0.0).min(MAX_GAP)) {
            Some(r) => reads.push(Read { number: *number, ..r }),
            None => nothing.push(*number),
        }
    }
    // Group the ends whose scans match; most ends first.
    let mut groups: Vec<(usize, Vec<u32>)> = Vec::new();
    for (i, r) in reads.iter().enumerate() {
        match groups.iter_mut().find(|(k, _)| reads.get(*k).is_some_and(|g| same(g, r))) {
            Some((_, ends)) => ends.push(r.number),
            None => groups.push((i, vec![r.number])),
        }
    }
    groups.sort_by_key(|(_, ends)| std::cmp::Reverse(ends.len()));
    let names = |ends: &[u32]| ends.iter().map(|n| format!("{mark}.{n}")).collect::<Vec<_>>().join(", ");
    let (mut lines, mut info) = (Vec::new(), Vec::new());
    let mut out = Vec::with_capacity(groups.len());
    for (k, ends) in groups {
        let Some(r) = reads.get(k) else { continue };
        let kind = kind_of(r, ends, &ask);
        let who = names(&kind.ends);
        for (i, h) in kind.holes.iter().enumerate() {
            let on = match h.state {
                HoleState::OnRoot => "on the root radius",
                HoleState::OnCorner => "on the corner radius",
                HoleState::Behind => "on structure behind",
                HoleState::Off => "off the member",
                _ => continue,
            };
            lines.push(format!("{who}: hole {} sits {on}", i + 1));
        }
        for on in plate_conflicts(&kind, &ep) {
            lines.push(format!("{who}: the plate runs onto the {on}, so it can't sit flat"));
        }
        if kind.gap > r.tol {
            lines.push(format!("{who}: plate is {} mm off the face", frame::short((kind.gap * 10.0).round() / 10.0)));
        }
        if kind.taper {
            info.push(format!("{who}: taper washers needed"));
        }
        out.push(kind);
    }
    if !nothing.is_empty() {
        info.push(format!("{}: nothing behind this plate", names(&nothing)));
    }
    lines.extend(info);
    (out, lines)
}

/// One end's mating face and its scan; `None` when nothing lies behind its plate or the kernel
/// refuses the scan.
#[allow(clippy::too_many_arguments)]
fn read_end(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    fr: &EndFrame,
    ep: &PlateNums,
    ask: &Asked,
    outer_z: f64,
    max_gap: f64,
) -> Option<Read> {
    let h = f64::from(fr.hand);
    let n = fr.plane.normal() * h;
    let outer = Plane::new(fr.plane.origin + n * outer_z, fr.plane.x, fr.plane.y)?;
    let face = mating_face(doc, st, f, fr, outer, &ask.outline, max_gap)?;
    let b = st.body(&face.body)?;
    let regions = face_regions(b, face.face, &outer, n, face.gap, tolerance(b))?;
    // The face's long way: the member's axis, across which the tube test looks.
    let extent = |d: Vec2| {
        let (lo, hi) = regions
            .iter()
            .filter_map(|r| kernel::affine::region_extent_along(r, d, 1e-6))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| (lo.min(a), hi.max(b)));
        hi - lo
    };
    let long_x = extent(Vec2::new(1.0, 0.0)) > extent(Vec2::new(0.0, 1.0));
    let lines = scan_lines(ep, !long_x);
    // The query's frame has its z into the face: the plate's x turned with the hand.
    let flip = |q: [f64; 2]| [q[0] * h, q[1]];
    let size = b.body.exact_bounds().map_or(MAX_REACH, |bb| (bb.max - bb.min).len());
    let q = WallQuery {
        face: face.face,
        origin: (outer.origin + n * face.gap).into(),
        x: (fr.plane.x * h).into(),
        y: fr.plane.y.into(),
        section_axis: (if long_x { fr.plane.x } else { fr.plane.y }).into(),
        reach: if size.is_finite() { size.clamp(1.0, MAX_REACH) } else { MAX_REACH },
        front: (ep.x1 - ep.x0).max(ep.y1 - ep.y0).clamp(1.0, MAX_REACH),
        points: ask.points.iter().map(|&p| flip(p)).collect(),
        lines: lines.iter().map(|&(a, b)| (flip(a), flip(b))).collect(),
    };
    let (tol, scan) = kernel::probe::probe(&b.body, "wall scan", |p| (p.zone_tolerance(), p.wall_scan(&q))).ok()?;
    let scan = scan?;
    let outline = regions
        .iter()
        .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
        .map(|lp| lp.polyline(0.05).iter().map(|v| [v.x, v.y]).collect())
        .collect();
    Some(Read { number: 0, label: label(doc, vals, b, scan.thickness, long_x), face, outline, lines, scan, tol })
}

/// The kind's label: the mating body's library profile and the face's role (`I-Beam 200x200x8
/// flange`), `, turned 90°` when the face runs along the plate's x; else `face of <body>`.
fn label(doc: &Document, vals: &BTreeMap<String, Value>, b: &ModelBody, thickness: f64, long_x: bool) -> String {
    let spec = match doc.feature(b.feature).map(|s| &s.kind) {
        Some(FeatureKind::FrameMember { profile: frame::MemberProfile::Library { profile }, .. }) => profile,
        _ => return format!("face of {}", b.name),
    };
    let Ok(profile) = spec.resolve(|_, e, kind| crate::eval::val(vals, e, kind)) else { return format!("face of {}", b.name) };
    // ponytail: the role is the profile thickness nearest the wall's; a section with equal web and
    // flange reads web. Read it from the section's axes if that misleads.
    let role = match profile {
        frame::Profile::IBeam { web, flange, .. } | frame::Profile::Channel { web, flange, .. } => {
            if (thickness - flange).abs() < (thickness - web).abs() { "flange" } else { "web" }
        }
        _ => "face",
    };
    let name = spec.size.clone().unwrap_or_else(|| profile.description());
    format!("{name} {role}{}", if long_x { ", turned 90°" } else { "" })
}

/// Whether two ends' scans match relative to the plate: wall, tube, taper, gap, the plate bolted
/// to, every point's verdict and the scan lines' runs within the zone tolerance.
fn same(a: &Read, b: &Read) -> bool {
    let tol = 2.0 * a.tol.max(b.tol);
    let (s, t) = (&a.scan, &b.scan);
    let runs = |(x, y): (&Vec<WallRun>, &Vec<WallRun>), l: &([f64; 2], [f64; 2])| {
        let len = (l.1[0] - l.0[0]).abs() + (l.1[1] - l.0[1]).abs();
        x.len() == y.len() && x.iter().zip(y).all(|(p, q)| p.verdict == q.verdict && (p.from - q.from).abs() * len <= tol)
    };
    (s.thickness - t.thickness).abs() <= tol
        && s.tube == t.tube
        && s.taper == t.taper
        && (a.face.gap - b.face.gap).abs() <= tol
        && a.face.plate_body == b.face.plate_body
        && (!a.face.plate_body || a.face.body == b.face.body)
        && s.points == t.points
        && a.lines == b.lines
        && s.lines.len() == t.lines.len()
        && s.lines.iter().zip(&t.lines).zip(&a.lines).all(|(pair, l)| runs(pair, l))
}

/// The kind `r` stands for, for `ends`.
fn kind_of(r: &Read, ends: Vec<u32>, ask: &Asked) -> MatingKind {
    let lines: Vec<(([f64; 2], [f64; 2]), Vec<WallRun>)> = r.lines.iter().copied().zip(r.scan.lines.iter().cloned()).collect();
    let rough = non_flat(&lines);
    let holes = ask
        .holes
        .iter()
        .zip(&ask.capsules)
        .map(|(range, &(a, b, rad))| {
            let seen = r.scan.points.get(range.clone()).unwrap_or_default();
            let state = [
                (WallVerdict::RootRadius, HoleState::OnRoot),
                (WallVerdict::CornerRadius, HoleState::OnCorner),
                (WallVerdict::Behind, HoleState::Behind),
                (WallVerdict::Proud, HoleState::Behind),
                (WallVerdict::Off, HoleState::Off),
                // ponytail: any existing hole under ours reads as an overlap; a shared bolt needs
                // the cut's rule (an existing hole at least our size).
                (WallVerdict::Open, HoleState::Overlap),
            ]
            .into_iter()
            .find(|(v, _)| seen.contains(v))
            .map_or(HoleState::Clear, |(_, s)| s);
            let clearance =
                (state == HoleState::Clear).then(|| rough.iter().map(|(_, p, q)| (seg_dist(a, b, *p, *q) - rad).max(0.0)).reduce(f64::min)).flatten();
            HoleVerdict { state, clearance }
        })
        .collect();
    MatingKind {
        label: r.label.clone(),
        ends,
        thickness: r.scan.thickness,
        tube: r.scan.tube,
        taper: r.scan.taper,
        outline: r.outline.clone(),
        lines,
        holes,
        plate_on: r.scan.points.get(ask.plate.clone()).unwrap_or_default().to_vec(),
        gap: r.face.gap.max(0.0),
        plate_to_plate: r.face.plate_body.then(|| r.face.body.clone()),
    }
}

/// The runs that are not flat plate, as segments in plate coordinates, with their verdicts.
fn non_flat(lines: &[(([f64; 2], [f64; 2]), Vec<WallRun>)]) -> Vec<(WallVerdict, Vec2, Vec2)> {
    let mut out = Vec::new();
    for ((a, b), runs) in lines {
        let at = |t: f64| Vec2::new(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
        for (i, run) in runs.iter().enumerate() {
            if run.verdict != WallVerdict::Flat {
                out.push((run.verdict, at(run.from), at(runs.get(i + 1).map_or(1.0, |r| r.from))));
            }
        }
    }
    out
}

/// What the plate of `kind` runs onto that stops it sitting flat ("root radius", "corner
/// radius", "flange"), each once: any point of the grid over it, or any scan run across it.
fn plate_conflicts(kind: &MatingKind, ep: &PlateNums) -> Vec<&'static str> {
    let across = non_flat(&kind.lines)
        .into_iter()
        .filter(|(_, p, q)| p.x.min(q.x) < ep.x1 && p.x.max(q.x) > ep.x0 && p.y.min(q.y) < ep.y1 && p.y.max(q.y) > ep.y0)
        .map(|(v, ..)| v);
    let seen: Vec<WallVerdict> = kind.plate_on.iter().copied().chain(across).collect();
    [(WallVerdict::RootRadius, "root radius"), (WallVerdict::CornerRadius, "corner radius"), (WallVerdict::Proud, "flange")]
        .into_iter()
        .filter(|(v, _)| seen.contains(v))
        .map(|(_, s)| s)
        .collect()
}

#[cfg(test)]
#[path = "end_plate_mating_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;

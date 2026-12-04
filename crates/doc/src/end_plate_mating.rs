//! An Endplate Connector's Mating Surface: per end, the member face its end plate bolts to
//! ([`mating_face`]), what the kernel's wall scan finds across that face (one query per end: its
//! holes, a coarse grid over the plate and a few lines across it), and the ends grouped into
//! kinds of mating face with their check lines ([`MatingReport`]). The connector finds them as it
//! places its plates, before it cuts anything, and keeps them in its result
//! ([`crate::ModelState::mating_report`]); nothing is saved in the document. The editor asks for
//! one kind's scan lines on demand ([`MatingReport::scanned`]).
use crate::end_plate::{EndFrame, HoleAt, PlateNums, along, holes_at, nums, seg_dist, slot_ends};
use crate::expr::{Kind, Value};
use crate::{Document, Feature, FeatureKind, ModelBody, ModelState, frame};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3, WallQuery, WallRun, WallScan, WallVerdict};
use solidcraft_kernel::{self as kernel, BoolOp};
use std::collections::BTreeMap;

/// The farthest a plate stands off its mating face and still finds it, mm.
pub const MAX_GAP: f64 = 10.0;
/// How far the editor's scan lines reach past the plate, mm.
const MARGIN: f64 = 30.0;
/// The closest the editor's scan lines lie, mm.
const SPACING: f64 = 2.0;
/// The most scan lines the editor gets each way.
const LINES: usize = 32;
/// Points round each hole's rim.
const RIM: usize = 16;
/// The widest spacing of the grid over the plate, mm.
const GRID_SPACING: f64 = 20.0;
/// The most grid intervals along each side of the plate (16 x 16 points at most).
const GRID: usize = 15;
/// The plate's own scan lines each way, evenly through it.
const PLATE_LINES: usize = 4;
/// The most points the kernel's wall scan judges in one query.
const MAX_POINTS: usize = 4096;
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
/// flat plate: only from [`MatingReport::scanned`], none when its lines found none.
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
    /// Each scan line, from its first point to its second, with its runs: empty but from
    /// [`MatingReport::scanned`].
    pub lines: Vec<(([f64; 2], [f64; 2]), Vec<WallRun>)>,
    /// One per hole of the type.
    pub holes: Vec<HoleVerdict>,
    /// The verdicts at a grid of points over the plate.
    pub plate_on: Vec<WallVerdict>,
    /// The verdicts of the runs along each of the plate's own scan lines (across it, then up it),
    /// which see a radius narrower than the grid.
    pub plate_lines: Vec<Vec<WallVerdict>>,
    pub gap: f64,
    /// The Endplate Connector plate the ends bolt to, by body name.
    pub plate_to_plate: Option<String>,
}

/// The face the plate of `fr` bolts to: a planar face of a body of `st` lying in the plate's
/// outer face `outer` (plate coordinates: `fr.plane`'s x and y), or up to `max_gap` beyond it
/// along the plate's outward normal, facing the plate and overlapping its `outline`. The nearest
/// wins, then the largest overlap. Candidates are the bodies of the feature's component but the
/// end's member; the end's own plate never qualifies, its faces there facing away. An error when
/// the kernel won't read a candidate face's regions or their overlap with the plate.
pub fn mating_face(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    fr: &EndFrame,
    outer: Plane,
    outline: &[[f64; 2]],
    max_gap: f64,
) -> kernel::Result<Option<MatingFace>> {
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
            let regions = face_regions(b, i, &outer, n, gap, tol)?;
            if regions.is_empty() {
                continue;
            }
            let overlap: f64 = kernel::planar_regions_boolean(&regions, &plate, BoolOp::Intersect, tol)?.iter().map(area).sum();
            if overlap > tol && best.as_ref().is_none_or(|(g, a, _)| gap < g - tol || overlap > *a) {
                let plate_body = doc.feature(b.feature).is_some_and(|s| matches!(s.kind, FeatureKind::FrameEndPlate { .. }));
                best = Some((gap, overlap, MatingFace { body: b.name.clone(), face: i, gap, plate_body }));
            }
        }
    }
    Ok(best.map(|(.., m)| m))
}

/// Face `face` of `b` as regions in plate coordinates, when it lies `gap` beyond `outer` along `n`
/// and faces against `n`; none when it doesn't.
fn face_regions(b: &ModelBody, face: usize, outer: &Plane, n: Vec3, gap: f64, tol: f64) -> kernel::Result<Vec<Region2>> {
    let Some(at) = Plane::new(outer.origin + n * gap, outer.x, outer.y) else { return Ok(Vec::new()) };
    Ok(kernel::planar_faces_on(&b.body, &at, tol)?
        .into_iter()
        .filter(|g| g.face == face && along(Vec3::ZERO, n, g.outward) < -FACING)
        .flat_map(|g| g.regions)
        .collect())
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
/// a grid over the plate; and the plate's own scan lines.
struct Asked {
    points: Vec<[f64; 2]>,
    /// Each hole's points, by range in `points`.
    holes: Vec<std::ops::Range<usize>>,
    /// The grid's.
    plate: std::ops::Range<usize>,
    /// The plate's outline (corner chamfers cut).
    outline: Vec<[f64; 2]>,
    /// Lines across and up the plate, inside its outline.
    lines: Vec<([f64; 2], [f64; 2])>,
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
    // A grid at most GRID_SPACING apart, its edges on the plate's, the chamfered corners left out.
    let c = p.ch[0].max(0.0);
    let steps = |span: f64| ((span / GRID_SPACING).ceil() as usize).clamp(1, GRID);
    let (nx, ny) = (steps(p.x1 - p.x0), steps(p.y1 - p.y0));
    let start = points.len();
    for i in 0..=nx {
        for j in 0..=ny {
            let (x, y) = (p.x0 + (p.x1 - p.x0) * i as f64 / nx as f64, p.y0 + (p.y1 - p.y0) * j as f64 / ny as f64);
            let corner = [x - p.x0, p.x1 - x].iter().any(|dx| [y - p.y0, p.y1 - y].iter().any(|dy| dx + dy < c));
            if !corner {
                points.push([x, y]);
            }
        }
    }
    let plate = start..points.len();
    // Lines evenly through the plate each way, short of the chamfered corners.
    let mut lines = Vec::with_capacity(2 * PLATE_LINES);
    for (k, l) in [(1, 0), (0, 1)] {
        let (lo, hi) = ([p.x0, p.y0], [p.x1, p.y1]);
        for i in 0..PLATE_LINES {
            let s = lo[k] + (hi[k] - lo[k]) * (2 * i + 1) as f64 / (2 * PLATE_LINES) as f64;
            let cut = (c - (s - lo[k]).min(hi[k] - s)).max(0.0);
            let (mut a, mut b) = ([0.0; 2], [0.0; 2]);
            (a[k], b[k], a[l], b[l]) = (s, s, lo[l] + cut, hi[l] - cut);
            lines.push((a, b));
        }
    }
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
    Asked { points, holes: ranges, plate, outline, lines, capsules }
}

/// What a kind's scan lines need again: the mating body as it was before the connector cut it,
/// the query of the kind's first end without its points, its hand, the plate's bounds
/// `[x0, y0, x1, y1]` and each hole's slot ends and radius.
#[derive(Clone, Debug)]
struct Source {
    body: kernel::Body,
    query: WallQuery,
    hand: f64,
    bounds: [f64; 4],
    capsules: Vec<(Vec2, Vec2, f64)>,
}

impl PartialEq for Source {
    fn eq(&self, o: &Source) -> bool {
        self.body.same(&o.body) && self.query == o.query && self.hand == o.hand && self.bounds == o.bounds && self.capsules == o.capsules
    }
}

/// What an Endplate Connector with a Mating Surface found of its mating faces as it placed its
/// plates, before it cut anything: the kinds, most ends first, and the check lines (warnings
/// first, the info lines last).
#[derive(Clone, Debug, PartialEq)]
pub struct MatingReport {
    pub kinds: Vec<MatingKind>,
    pub lines: Vec<String>,
    /// One per kind.
    sources: Vec<Source>,
}

impl MatingReport {
    /// Kind `k` with its scan lines (across the plate and 30 mm round it, each way, at most 32,
    /// at least 2 mm apart) and its clear holes' clearances, scanned on the kind's first end.
    /// Asks the kernel: for the editor, on demand. `None` for no such kind or a scan the kernel
    /// refuses.
    pub fn scanned(&self, k: usize) -> Option<MatingKind> {
        let (kind, src) = (self.kinds.get(k)?, self.sources.get(k)?);
        let [x0, y0, x1, y1] = src.bounds;
        let (lo, hi) = ([x0 - MARGIN, y0 - MARGIN], [x1 + MARGIN, y1 + MARGIN]);
        let mut lines: Vec<([f64; 2], [f64; 2])> = Vec::new();
        for (k, l) in [(1, 0), (0, 1)] {
            let span = hi[k] - lo[k];
            let count = ((span / SPACING).floor().min(LINES as f64) as usize + 1).clamp(2, LINES);
            for i in 0..count {
                let s = lo[k] + span * i as f64 / (count - 1) as f64;
                let (mut a, mut b) = ([0.0; 2], [0.0; 2]);
                (a[k], b[k], a[l], b[l]) = (s, s, lo[l], hi[l]);
                lines.push((a, b));
            }
        }
        let flip = |q: [f64; 2]| [q[0] * src.hand, q[1]];
        let q = WallQuery { points: Vec::new(), lines: lines.iter().map(|&(a, b)| (flip(a), flip(b))).collect(), ..src.query.clone() };
        let scan = kernel::probe::probe(&src.body, "wall scan", |p| p.wall_scan(&q)).ok()??;
        let lines: Vec<(([f64; 2], [f64; 2]), Vec<WallRun>)> = lines.into_iter().zip(scan.lines).collect();
        let rough = non_flat(&lines);
        let holes = kind
            .holes
            .iter()
            .zip(&src.capsules)
            .map(|(h, &(a, b, r))| {
                let clear = h.state == HoleState::Clear;
                let clearance = clear.then(|| rough.iter().map(|(_, p, q)| (seg_dist(a, b, *p, *q) - r).max(0.0)).reduce(f64::min)).flatten();
                HoleVerdict { clearance, ..*h }
            })
            .collect();
        Some(MatingKind { lines, holes, ..kind.clone() })
    }
}

/// What one end's scan found.
struct Read {
    number: u32,
    face: MatingFace,
    label: String,
    outline: Vec<Vec<[f64; 2]>>,
    scan: WallScan,
    tol: f64,
    source: Source,
}

/// One end: its mating face read, nothing behind its plate, or a face the kernel would not scan.
enum Outcome {
    Read(Box<Read>),
    Nothing,
    Refused,
}

/// The mating faces of the ends of `f` fitted at `ends` (number and frame), in `st`: the state
/// with `f`'s plates placed (members cut back for Inward) and nothing cut for the mating holes
/// yet, its bodies the candidates (those that exist at `f`'s evaluation).
pub(crate) fn report(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState, ends: &[(u32, EndFrame)]) -> MatingReport {
    let empty = MatingReport { kinds: Vec::new(), lines: Vec::new(), sources: Vec::new() };
    let FeatureKind::FrameEndPlate { mark, ends: all, plate, holes, bolt, slot, mating: Some(m), direction, .. } = &f.kind else {
        return empty;
    };
    let len = |e: &crate::Expr| crate::eval::val(vals, e, Kind::Length);
    let Ok((ep, at)) = nums(vals, plate, bolt, slot).and_then(|ep| Ok((ep, holes_at(vals, holes)?))) else { return empty };
    let (Ok(hole), Ok(mslot)) = (m.hole.as_ref().map_or(Ok(ep.hole), len), len(&m.slot)) else { return empty };
    let finite =
        [ep.x0, ep.x1, ep.y0, ep.y1, ep.t, hole, mslot].iter().all(|v| v.is_finite()) && at.iter().all(|h| h.x.is_finite() && h.y.is_finite());
    if !(finite && hole > 0.0 && mslot >= 0.0 && ep.x1 > ep.x0 && ep.y1 > ep.y0) {
        return empty;
    }
    let ask = asked(&ep, &at, hole, mslot);
    let outer_z = if *direction == crate::end_cap::Direction::Inward { 0.0 } else { ep.t };
    let gap_of = |number: u32| {
        let end = all.iter().find(|e| e.number == number)?;
        let FeatureKind::FrameMember { gap: Some(g), .. } = &doc.feature(end.member.feature.0)?.kind else { return None };
        len(g).ok().filter(|g| g.is_finite() && *g > 0.0)
    };
    let mut reads: Vec<Read> = Vec::new();
    let (mut nothing, mut refused): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
    for (number, fr) in ends {
        let max_gap = gap_of(*number).unwrap_or(0.0).min(MAX_GAP);
        match read_end(doc, vals, f, st, fr, &ep, &ask, outer_z, max_gap) {
            Outcome::Read(r) => reads.push(Read { number: *number, ..*r }),
            Outcome::Nothing => nothing.push(*number),
            Outcome::Refused => refused.push(*number),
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
    let (mut kinds, mut sources) = (Vec::with_capacity(groups.len()), Vec::with_capacity(groups.len()));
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
        for on in plate_conflicts(&kind) {
            lines.push(format!("{who}: the plate runs onto the {on}, so it can't sit flat"));
        }
        if kind.gap > r.tol {
            lines.push(format!("{who}: plate is {} mm off the face", frame::short((kind.gap * 10.0).round() / 10.0)));
        }
        if kind.taper {
            info.push(format!("{who}: taper washers needed"));
        }
        kinds.push(kind);
        sources.push(r.source.clone());
    }
    if !refused.is_empty() {
        lines.push(format!("{}: couldn't check the mating face", names(&refused)));
    }
    if !nothing.is_empty() {
        info.push(format!("{}: nothing behind this plate", names(&nothing)));
    }
    lines.extend(info);
    MatingReport { kinds, lines, sources }
}

/// One end's mating face and its scan: [`Outcome::Nothing`] when no face lies behind its plate,
/// [`Outcome::Refused`] when the kernel won't read the faces it searches, or one lies there but
/// the kernel won't scan it (or the points asked pass its cap).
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
) -> Outcome {
    let h = f64::from(fr.hand);
    let n = fr.plane.normal() * h;
    let Some(outer) = Plane::new(fr.plane.origin + n * outer_z, fr.plane.x, fr.plane.y) else { return Outcome::Refused };
    let face = match mating_face(doc, st, f, fr, outer, &ask.outline, max_gap) {
        Ok(Some(face)) => face,
        Ok(None) => return Outcome::Nothing,
        Err(_) => return Outcome::Refused,
    };
    let Some(b) = st.body(&face.body) else { return Outcome::Refused };
    let regions = match face_regions(b, face.face, &outer, n, face.gap, tolerance(b)) {
        Ok(r) if !r.is_empty() => r,
        _ => return Outcome::Refused,
    };
    if ask.points.len() > MAX_POINTS {
        return Outcome::Refused;
    }
    // The face's long way: the member's axis, across which the tube test looks.
    let extent = |d: Vec2| {
        let (lo, hi) = regions
            .iter()
            .filter_map(|r| kernel::affine::region_extent_along(r, d, 1e-6))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (a, b)| (lo.min(a), hi.max(b)));
        hi - lo
    };
    let long_x = extent(Vec2::new(1.0, 0.0)) > extent(Vec2::new(0.0, 1.0));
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
        lines: ask.lines.iter().map(|&(a, b)| (flip(a), flip(b))).collect(),
    };
    let Ok((tol, Some(scan))) = kernel::probe::probe(&b.body, "wall scan", |p| (p.zone_tolerance(), p.wall_scan(&q))) else {
        return Outcome::Refused;
    };
    let outline = regions
        .iter()
        .flat_map(|r| std::iter::once(&r.outer).chain(&r.holes))
        .map(|lp| lp.polyline(0.05).iter().map(|v| [v.x, v.y]).collect())
        .collect();
    let source = Source {
        body: b.body.clone(),
        query: WallQuery { points: Vec::new(), lines: Vec::new(), ..q },
        hand: h,
        bounds: [ep.x0, ep.y0, ep.x1, ep.y1],
        capsules: ask.capsules.clone(),
    };
    let label = label(doc, vals, b, scan.thickness, long_x);
    Outcome::Read(Box::new(Read { number: 0, label, face, outline, scan, tol, source }))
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

/// Whether two ends' scans match relative to the plate: wall, tube, taper, gap and the plate
/// bolted to within the zone tolerance, every hole and grid point's verdict, and the verdicts
/// along the plate's lines.
fn same(a: &Read, b: &Read) -> bool {
    let tol = 2.0 * a.tol.max(b.tol);
    let (s, t) = (&a.scan, &b.scan);
    (s.thickness - t.thickness).abs() <= tol
        && s.tube == t.tube
        && s.taper == t.taper
        && (a.face.gap - b.face.gap).abs() <= tol
        && a.face.plate_body == b.face.plate_body
        && (!a.face.plate_body || a.face.body == b.face.body)
        && s.points == t.points
        && run_verdicts(s) == run_verdicts(t)
}

/// The verdicts of each scan line's runs.
fn run_verdicts(s: &WallScan) -> Vec<Vec<WallVerdict>> {
    s.lines.iter().map(|runs| runs.iter().map(|r| r.verdict).collect()).collect()
}

/// The kind `r` stands for, for `ends`.
fn kind_of(r: &Read, ends: Vec<u32>, ask: &Asked) -> MatingKind {
    let holes = ask
        .holes
        .iter()
        .map(|range| {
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
            HoleVerdict { state, clearance: None }
        })
        .collect();
    MatingKind {
        label: r.label.clone(),
        ends,
        thickness: r.scan.thickness,
        tube: r.scan.tube,
        taper: r.scan.taper,
        outline: r.outline.clone(),
        lines: Vec::new(),
        holes,
        plate_on: r.scan.points.get(ask.plate.clone()).unwrap_or_default().to_vec(),
        plate_lines: run_verdicts(&r.scan),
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
/// radius", "flange"), each once, at any point of the grid over it or along its lines.
fn plate_conflicts(kind: &MatingKind) -> Vec<&'static str> {
    [(WallVerdict::RootRadius, "root radius"), (WallVerdict::CornerRadius, "corner radius"), (WallVerdict::Proud, "flange")]
        .into_iter()
        .filter(|(v, _)| kind.plate_on.contains(v) || kind.plate_lines.iter().flatten().any(|w| w == v))
        .map(|(_, s)| s)
        .collect()
}

#[cfg(test)]
#[path = "end_plate_mating_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;

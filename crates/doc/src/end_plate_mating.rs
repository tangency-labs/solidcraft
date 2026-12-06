//! An Endplate Connector's Mating Surface: per end, the member face its end plate bolts to
//! ([`mating_face`]), what the kernel's wall scan finds across that face (one query per end: its
//! holes, a coarse grid over the plate and a few lines across it), and the ends grouped into
//! kinds of mating face with their check lines ([`MatingReport`]). The connector finds them as it
//! places its plates, before it cuts anything, keeps them in its result
//! ([`crate::ModelState::mating_report`]; nothing is saved in the document) and cuts the holes
//! through each mating body ([`mate`]). The editor asks for one kind's scan lines on demand
//! ([`MatingReport::scanned`]).
use crate::end_plate::{EndFrame, HoleAt, PlateNums, along, both_hands, holes_at, nums, place, plate_solid, seg_dist, slot_ends};
use crate::expr::{Kind, Value};
use crate::lineage::{Traced, numbered_tool};
use crate::{DocError, Document, Feature, FeatureKind, ModelBody, ModelState, frame};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3, WallQuery, WallRun, WallScan, WallVerdict};
use solidcraft_kernel::{self as kernel, BoolOp};
use std::collections::BTreeMap;

/// The farthest a plate stands off its mating face and still finds it, mm.
pub const MAX_GAP: f64 = 10.0;
/// The most loops [`beside`] gives (the editor draws at most as many).
const MAX_LOOPS: usize = 256;
/// How far the editor's scan lines reach past the plate, mm.
const MARGIN: f64 = 30.0;
/// The closest the editor's scan lines lie, mm.
const SPACING: f64 = 2.0;
/// The most scan lines the editor gets each way.
const LINES: usize = 32;
/// Points round each hole's rim.
const RIM: usize = 16;
/// The farthest apart the points along a slot's straight sides lie, mm.
const SIDE_STEP: f64 = 5.0;
/// How far inside the hole's edge its rim points lie, mm (at most half its radius), so an existing
/// hole of exactly its size reads open rather than grazing that hole's wall.
const RIM_INSET: f64 = 0.05;
/// How far the hole tool reaches past the member's faces at either end, mm, so the cut never
/// leaves a face lying in the tool's.
const OVERSHOOT: f64 = 0.5;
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
/// The most faces one mating face has (the kernel's cap).
const MAX_FACES: usize = 64;

/// The face an end plate bolts to: its body, its faces' indices in the body's record (the face
/// found first, then the body's other faces in its plane that face the plate and overlap it, such
/// as an I-section's other flange toe), how far the plate stands off it (mm) and whether the body
/// is an Endplate Connector's plate.
#[derive(Clone, Debug, PartialEq)]
pub struct MatingFace {
    pub body: String,
    pub faces: Vec<usize>,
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
    /// Its own check lines, as [`MatingReport::lines`] has them (warnings, then info).
    pub checks: Vec<String>,
}

/// How far past a face, into its own material, another body's section is taken to tell whether
/// the face lies inside that body, mm.
const INSIDE: f64 = 0.05;

/// A candidate mating face: how far it lies beyond the plate's outer face, its overlap with the
/// plate (area and regions), the face and its body.
struct Found<'a> {
    gap: f64,
    area: f64,
    overlap: Vec<Region2>,
    face: MatingFace,
    body: &'a ModelBody,
}

/// The face the plate of `fr` bolts to: a planar face of a body of `st` facing the plate and
/// overlapping its `outline` (plate coordinates: `fr.plane`'s x and y), lying in the plate's outer
/// face `outer` or up to `max_gap` beyond it along the plate's outward normal (the nearest, then
/// the largest overlap); or up to `into` (the plate's thickness) behind it, in a body the plate
/// runs into (the nearest that lies inside no other body behind, then the largest overlap). The
/// face behind wins only when most of the face in front lies inside its body: a member drawn to the
/// middle of another and not fitted runs into it, and the end of one drawn to the same point
/// from the other side lies inside it too; a plate that only clips a stiffener keeps the face
/// it sits on. Candidates are the bodies of the feature's component but the end's member; the
/// end's own plate never qualifies, its faces there facing away, nor behind the outer face any
/// of the feature's plates. The face found takes with it every other planar face of its body in
/// its plane that faces the plate and overlaps its outline (at most [`MAX_FACES`] in all): a plate
/// across both flange toes of an I-section bolts to both. An error when the kernel won't read a
/// candidate face's regions or their overlap with the plate.
#[allow(clippy::too_many_arguments)]
pub fn mating_face(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    fr: &EndFrame,
    outer: Plane,
    outline: &[[f64; 2]],
    max_gap: f64,
    into: f64,
) -> kernel::Result<Option<MatingFace>> {
    let n = fr.plane.normal() * f64::from(fr.hand);
    let corners: Vec<Vec2> = outline.iter().map(|q| Vec2::new(q[0], q[1])).collect();
    let plate = [Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }];
    // In front the nearest face; behind, each body's nearest.
    let (mut front, mut backs): (Option<Found>, Vec<Found>) = (None, Vec::new());
    // ponytail: bodies placed in another component or with an offset are not candidates (their
    // frame isn't mapped); map them when a frame bolts across components.
    let candidates =
        st.bodies.iter().filter(|b| b.name != fr.body && doc.model_body_component(b) == f.component && doc.model_body_offset(b).is_none());
    let (lo, hi) = outline
        .iter()
        .fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), q| ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])]));
    for b in candidates {
        let bounds = b.body.exact_bounds().ok();
        let tol = tolerance_for(bounds.as_ref());
        // A body whose box misses the plate's prism, from `into` behind its outer face to
        // `max_gap` in front, has no face to find: skipped before any face is read.
        let prism = [(n, -into, max_gap), (outer.x, lo[0], hi[0]), (outer.y, lo[1], hi[1])];
        if bounds.is_some_and(|bb| prism.iter().any(|&(d, from, to)| misses(&bb, outer.origin, d, from - tol, to + tol))) {
            continue;
        }
        let own = b.feature == f.id;
        let mut back: Option<Found> = None;
        for i in 0..b.body.face_count() {
            let Some(p) = b.body.planar_face(i) else { continue };
            let gap = along(outer.origin, n, p.origin);
            let parallel = along(Vec3::ZERO, n, p.normal()).abs() > FACING;
            let behind = gap <= -tol;
            if !parallel || gap > max_gap + tol || (behind && (own || gap <= -into + tol)) {
                continue;
            }
            // Nearest first either side: by distance from the outer face.
            let slot = if behind { &mut back } else { &mut front };
            if slot.as_ref().is_some_and(|s| gap.abs() > s.gap.abs() + tol) {
                continue;
            }
            let regions = face_regions(b, &[i], &outer, n, gap, tol)?;
            if regions.is_empty() {
                continue;
            }
            let overlap = kernel::planar_regions_boolean(&regions, &plate, BoolOp::Intersect, tol)?;
            let area: f64 = overlap.iter().map(area).sum();
            if area > tol && slot.as_ref().is_none_or(|s| gap.abs() < s.gap.abs() - tol || area > s.area) {
                let plate_body = doc.feature(b.feature).is_some_and(|s| matches!(s.kind, FeatureKind::FrameEndPlate { .. }));
                *slot = Some(Found { gap, area, overlap, face: MatingFace { body: b.name.clone(), faces: vec![i], gap, plate_body }, body: b });
            }
        }
        backs.extend(back);
    }
    // Behind, the nearest face that lies inside no other body behind (the end of a member inside
    // the web it runs into loses to the web); the nearest when each lies inside another.
    backs.sort_by(|a, b| b.gap.total_cmp(&a.gap));
    let free = backs.iter().enumerate().position(|(i, a)| !backs.iter().enumerate().any(|(j, b)| j != i && inside(a, b, &outer, n)));
    let first = free.unwrap_or(0);
    let back = (first < backs.len()).then(|| backs.swap_remove(first));
    let mut found = match (front, back) {
        (Some(a), Some(b)) => {
            if inside(&a, &b, &outer, n) {
                b
            } else {
                a
            }
        }
        (a, b) => match a.or(b) {
            Some(found) => found,
            None => return Ok(None),
        },
    };
    // Its coplanar siblings in its body that face the plate and overlap it.
    let tol = tolerance(found.body);
    if let Some(at) = Plane::new(outer.origin + n * found.gap, outer.x, outer.y) {
        for g in kernel::planar_faces_on(&found.body.body, &at, tol)? {
            if found.face.faces.len() >= MAX_FACES {
                break;
            }
            if found.face.faces.contains(&g.face) || along(Vec3::ZERO, n, g.outward) >= -FACING {
                continue;
            }
            let overlap = kernel::planar_regions_boolean(&g.regions, &plate, BoolOp::Intersect, tol)?;
            if overlap.iter().map(area).sum::<f64>() > tol {
                found.face.faces.push(g.face);
            }
        }
    }
    Ok(Some(found.face))
}

/// Whether most of face `a`'s overlap with the plate lies inside `b`'s body, in its section just
/// past `a` (by [`INSIDE`], into `a`'s own material); never for two faces of one body, nor when
/// the kernel won't section `b` or intersect it (then the nearer face stands, as without it).
fn inside(a: &Found, b: &Found, outer: &Plane, n: Vec3) -> bool {
    let Some(at) = Plane::new(outer.origin + n * (a.gap + INSIDE), outer.x, outer.y) else { return false };
    if a.body.name == b.body.name {
        return false;
    }
    let tol = tolerance(b.body);
    let Ok(section) = kernel::plane_section_regions(&b.body.body, &at, tol) else { return false };
    if section.is_empty() {
        return false;
    }
    let Ok(within) = kernel::planar_regions_boolean(&a.overlap, &section, BoolOp::Intersect, tol) else { return false };
    within.iter().map(area).sum::<f64>() >= a.area / 2.0
}

/// Faces `faces` of `b` as regions in plate coordinates, those that lie `gap` beyond `outer` along
/// `n` and face against `n`; none when none does.
fn face_regions(b: &ModelBody, faces: &[usize], outer: &Plane, n: Vec3, gap: f64, tol: f64) -> kernel::Result<Vec<Region2>> {
    let Some(at) = Plane::new(outer.origin + n * gap, outer.x, outer.y) else { return Ok(Vec::new()) };
    Ok(kernel::planar_faces_on(&b.body, &at, tol)?
        .into_iter()
        .filter(|g| faces.contains(&g.face) && along(Vec3::ZERO, n, g.outward) < -FACING)
        .flat_map(|g| g.regions)
        .collect())
}

/// The faces of the body the plate of `fr` faces, for the editor to draw beside the plate: the body
/// of the face [`mating_face`] finds over the plate's bounds `plate` (`[x0, y0, x1, y1]`, plate
/// coordinates) up to the plate's larger side in front of its outer face (`outer_z` along its
/// outward normal; at most 2000 mm) or `into` behind it, the nearest; and each planar face of
/// that body that faces the plate, lies as far in front or behind, and overlaps the plate's bounds
/// grown by that reach (a web far behind the plate, the flange tips beside it). Its loops in plate
/// coordinates, outer first then its holes, per region; none when nothing faces the plate within
/// reach or the kernel won't read the faces.
pub fn beside(doc: &Document, st: &ModelState, f: &Feature, fr: &EndFrame, outer_z: f64, plate: [f64; 4], into: f64) -> Vec<Vec<[f64; 2]>> {
    let [x0, y0, x1, y1] = plate;
    let reach = (x1 - x0).max(y1 - y0);
    if !(reach > 0.0 && [x0, y0, x1, y1, outer_z, into].iter().all(|v| v.is_finite())) {
        return Vec::new();
    }
    let reach = reach.min(MAX_REACH);
    let n = fr.plane.normal() * f64::from(fr.hand);
    let Some(outer) = Plane::new(fr.plane.origin + n * outer_z, fr.plane.x, fr.plane.y) else { return Vec::new() };
    let rect = |g: f64| [[x0 - g, y0 - g], [x1 + g, y0 - g], [x1 + g, y1 + g], [x0 - g, y1 + g]];
    let Ok(Some(found)) = mating_face(doc, st, f, fr, outer, &rect(0.0), reach, into) else { return Vec::new() };
    let Some(b) = st.body(&found.body) else { return Vec::new() };
    let tol = tolerance(b);
    let corners: Vec<Vec2> = rect(reach).iter().map(|q| Vec2::new(q[0], q[1])).collect();
    let window = [Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }];
    let mut faces: Vec<(f64, Vec<Region2>)> = Vec::new();
    for i in 0..b.body.face_count() {
        let Some(p) = b.body.planar_face(i) else { continue };
        let gap = along(outer.origin, n, p.origin);
        if along(Vec3::ZERO, n, p.normal()).abs() <= FACING || gap > reach + tol || gap <= -into + tol {
            continue;
        }
        let Ok(regions) = face_regions(b, &[i], &outer, n, gap, tol) else { continue };
        let near = kernel::planar_regions_boolean(&regions, &window, BoolOp::Intersect, tol).is_ok_and(|o| o.iter().map(area).sum::<f64>() > tol);
        if near {
            faces.push((gap, regions));
        }
    }
    // Nearest first, each only where no nearer face hides it: a far flange's inside behind the
    // flange the plate sits on is not an edge on it.
    faces.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut out, mut covered): (Vec<Vec<[f64; 2]>>, Vec<Region2>) = (Vec::new(), Vec::new());
    for (_, regions) in faces {
        let shown = if covered.is_empty() { Ok(regions.clone()) } else { kernel::planar_regions_boolean(&regions, &covered, BoolOp::Cut, tol) };
        let Ok(shown) = shown else { continue };
        if shown.iter().map(area).sum::<f64>() > tol {
            out.extend(loops(&shown));
        }
        covered = if covered.is_empty() {
            regions
        } else {
            kernel::planar_regions_boolean(&covered, &regions, BoolOp::Union, tol).unwrap_or_else(|_| [covered, regions].concat())
        };
        if out.len() >= MAX_LOOPS {
            break;
        }
    }
    out.truncate(MAX_LOOPS);
    out
}

/// Regions' loops as polylines, outer first then its holes, per region.
fn loops(regions: &[Region2]) -> Vec<Vec<[f64; 2]>> {
    regions.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).map(|lp| lp.polyline(0.05).iter().map(|v| [v.x, v.y]).collect()).collect()
}

/// The kernel's zone tolerance for a body of `b`'s size.
fn tolerance(b: &ModelBody) -> f64 {
    tolerance_for(b.body.exact_bounds().ok().as_ref())
}

/// The kernel's zone tolerance for a body with box `bounds` (1000 mm when none).
fn tolerance_for(bounds: Option<&solidcraft_geom::Aabb3>) -> f64 {
    let size = bounds.map_or(1000.0, |bb| (bb.max - bb.min).len());
    kernel::affine::zone_tolerance_for_size(if size.is_finite() { size } else { 1000.0 })
}

/// Whether box `bb` lies wholly outside `from..=to` along `d` from `origin`: its corners all
/// before `from` or all past `to`. Never for a box with a non-finite corner.
fn misses(bb: &solidcraft_geom::Aabb3, origin: Vec3, d: Vec3, from: f64, to: f64) -> bool {
    let (mut a, mut z) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..8 {
        let pick = |bit: usize, lo: f64, hi: f64| if k & bit == 0 { lo } else { hi };
        let c = Vec3::new(pick(1, bb.min.x, bb.max.x), pick(2, bb.min.y, bb.max.y), pick(4, bb.min.z, bb.max.z));
        let t = along(origin, d, c);
        (a, z) = (a.min(t), z.max(t));
    }
    a.is_finite() && z.is_finite() && (z < from || a > to)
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
    let rim = r - RIM_INSET.min(r / 2.0);
    let mut points = Vec::new();
    let mut ranges = Vec::with_capacity(holes.len());
    let mut capsules = Vec::with_capacity(holes.len());
    // What the slots' sides may ask, each side of each hole alike, within the kernel's cap after
    // the holes' centres and rims and the grid: long slots with many holes are sampled sparser.
    let fixed = holes.len() * (1 + RIM) + (GRID + 1) * (GRID + 1);
    let per_side = MAX_POINTS.saturating_sub(fixed) / (2 * holes.len()).max(1);
    for h in holes {
        let start = points.len();
        let (a, b) = slot_ends(h, slot);
        points.push([h.x, h.y]);
        for i in 0..RIM {
            let t = std::f64::consts::TAU * i as f64 / RIM as f64;
            let (c, s) = (t.cos(), t.sin());
            // The half circle round the slot end the direction points to.
            let end = if (if h.vertical { s } else { c }) >= 0.0 { b } else { a };
            points.push([end.x + rim * c, end.y + rim * s]);
        }
        if slot > 0.0 {
            // Along the slot's straight sides, at most SIDE_STEP apart (the rim has their ends), or
            // as many as the cap leaves.
            let side = if h.vertical { [rim, 0.0] } else { [0.0, rim] };
            let n = ((slot / SIDE_STEP).ceil().min(MAX_POINTS as f64) as usize).max(2).min(per_side + 1);
            for i in 1..n {
                let t = i as f64 / n as f64;
                let on = [a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t];
                points.push([on[0] + side[0], on[1] + side[1]]);
                points.push([on[0] - side[0], on[1] - side[1]]);
            }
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
        let flipped: Vec<([f64; 2], [f64; 2])> = lines.iter().map(|&(a, b)| (flip(a), flip(b))).collect();
        // The lines in a share per thread, each share scanned on its own copy of the body (each
        // line's runs are its own), then in order again.
        let threads = scan_threads();
        let shares: Vec<&[([f64; 2], [f64; 2])]> = flipped.chunks(flipped.len().div_ceil(threads).max(1)).collect();
        let scan_share = |share: &&[([f64; 2], [f64; 2])]| {
            let q = WallQuery { points: Vec::new(), lines: share.to_vec(), ..src.query.clone() };
            scan_wall(&src.body, &q, shares.len() > 1).map(|(_, scan)| scan.lines)
        };
        let mut runs: Vec<Vec<WallRun>> = Vec::with_capacity(flipped.len());
        for share in kernel::map_on_threads(&shares, threads, scan_share) {
            runs.extend(share.flatten()?);
        }
        if runs.len() != lines.len() {
            return None;
        }
        let lines: Vec<(([f64; 2], [f64; 2]), Vec<WallRun>)> = lines.into_iter().zip(runs).collect();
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

/// What one end's scan found, and where its holes lie.
struct Read {
    number: u32,
    face: MatingFace,
    label: String,
    outline: Vec<Vec<[f64; 2]>>,
    scan: WallScan,
    tol: f64,
    source: Source,
    /// The plate's outward normal, and each hole's slot ends, in the feature's frame.
    axis: Vec3,
    slots: Vec<(Vec3, Vec3)>,
    /// The end's origin moved onto its mating face, and how deep each hole's tool cuts from that
    /// face ([`hole_depth`]).
    face_at: Vec3,
    depths: Vec<f64>,
    /// Per hole, whether an earlier end's hole through the same body lies on its axis and its cut
    /// reaches this end's face: one bolt through both, cut once ([`through_earlier`]).
    through: Vec<bool>,
}

/// One end: its mating face read, nothing behind its plate, or a face the kernel would not scan.
enum Outcome {
    Read(Box<Read>),
    Nothing,
    Refused,
}

/// The mating holes of the ends of `f` fitted at `ends` (number and frame), cut into `st`: the
/// state with `f`'s plates placed (members cut back for Inward) and nothing cut for them yet. Per
/// kind one hole tool (each hand once), placed per end; the ends on one mating body cut it in
/// one subtraction. Nothing is cut into an Endplate Connector's plate, nor where a hole is
/// shared with an existing one. Returns what [`report`] found, with a line for a cut that failed;
/// an error when a mating number's expression won't evaluate.
pub(crate) fn mate(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &mut ModelState,
    ends: &[(u32, EndFrame)],
) -> crate::Result<MatingReport> {
    let (mut report, cuts) = report(doc, vals, f, st, ends)?;
    let failed = cuts.map(|c| cut(st, &c)).unwrap_or_default();
    // Warnings come first, the info lines last.
    report.lines.splice(0..0, failed);
    Ok(report)
}

/// What Endplate Connector `f` finds of its mating faces, evaluated again on `before` (the state
/// before it): for a model read back from a saved cache, which keeps no report until the feature
/// evaluates again. None without a Mating Surface, or when the feature fails.
pub fn report_afresh(doc: &Document, f: &Feature, before: &ModelState) -> Option<MatingReport> {
    let mut st = before.clone();
    crate::end_plate::evaluate(doc, &doc.evaluation_values(), f, &mut st, &mut None).ok()?;
    st.mating.remove(&f.id).map(std::sync::Arc::unwrap_or_clone)
}

impl MatingKind {
    /// How many conflicts the kind has: its holes that aren't clear or shared, and what its plate
    /// runs onto.
    pub fn conflicts(&self) -> usize {
        let holes = self.holes.iter().filter(|h| !matches!(h.state, HoleState::Clear | HoleState::Shared)).count();
        holes + plate_conflicts(self).len()
    }
}

/// The holes [`mate`] cuts: the mating holes' numbers, per kind the holes it cuts and how deep,
/// and per end what it cuts.
struct Cuts {
    hole: f64,
    slot: f64,
    /// The chamfers on the face against the plate and where the hole leaves the member.
    top: f64,
    bottom: f64,
    tools: Vec<Tool>,
    ends: Vec<EndCut>,
}

/// One hole tool of a kind: holes that leave the member at one depth, or that stop at one wall
/// thickness without leaving it (over structure behind, on a radius).
struct Tool {
    kind: usize,
    holes: Vec<HoleAt>,
    /// How deep it cuts, mm from the face.
    depth: f64,
    /// Whether the holes leave the member there: the tool reaches past it and takes the bottom
    /// chamfer. Otherwise it stops at `depth`, inside the structure behind.
    exit: bool,
}

/// One end's cut: its kind, its name, its mating body, its frame and how far along its outward
/// normal from the end's plane the mating face lies.
struct EndCut {
    kind: usize,
    name: String,
    body: String,
    frame: EndFrame,
    face: f64,
}

/// The mating faces of the ends of `f` fitted at `ends` (number and frame), in `st`: the state
/// with `f`'s plates placed (members cut back for Inward) and nothing cut for the mating holes
/// yet, its bodies the candidates (those that exist at `f`'s evaluation). With what to cut, when
/// the mating numbers are in range; a line saying so, and nothing to cut, when one isn't. An error
/// when one won't evaluate (a deleted parameter), as any other expression of the feature.
fn report(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    ends: &[(u32, EndFrame)],
) -> crate::Result<(MatingReport, Option<Cuts>)> {
    let only = |lines: Vec<String>| (MatingReport { kinds: Vec::new(), lines, sources: Vec::new() }, None);
    let FeatureKind::FrameEndPlate { mark, ends: all, plate, holes, bolt, slot, mating: Some(m), direction, .. } = &f.kind else {
        return Ok(only(Vec::new()));
    };
    let len = |e: &crate::Expr| crate::eval::val(vals, e, Kind::Length);
    let (ep, at) = (nums(vals, plate, bolt, slot)?, holes_at(vals, holes)?);
    let hole = m.hole.as_ref().map_or(Ok(ep.hole), len)?;
    let (mslot, top, bottom) = (len(&m.slot)?, len(&m.hole_top)?, len(&m.hole_bottom)?);
    let finite = [ep.x0, ep.x1, ep.y0, ep.y1, ep.t, hole, mslot, top, bottom].iter().all(|v| v.is_finite())
        && at.iter().all(|h| h.x.is_finite() && h.y.is_finite());
    let out_of_range = if !finite {
        Some("they must be finite numbers")
    } else if hole <= 0.0 {
        Some("the hole must be more than 0 mm")
    } else if mslot < 0.0 || top < 0.0 || bottom < 0.0 {
        Some("the slot and chamfers must be 0 mm or more")
    } else if !(ep.x1 > ep.x0 && ep.y1 > ep.y0) {
        Some("the plate has no area")
    } else {
        None
    };
    if let Some(why) = out_of_range {
        return Ok(only(vec![format!("{mark}: the mating holes' sizes don't evaluate: {why}")]));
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
    // The ends side by side, each scanning its own copy of its mating body (a probe holds the
    // body it reads, so ends on one body would wait for each other); in order after.
    let threads = scan_threads().min(ends.len());
    let read = |(number, fr): &(u32, EndFrame)| {
        let max_gap = gap_of(*number).unwrap_or(0.0).min(MAX_GAP);
        read_end(doc, vals, f, st, fr, &ep, &ask, outer_z, max_gap, threads > 1)
    };
    for ((number, _), outcome) in ends.iter().zip(kernel::map_on_threads(ends, threads, read)) {
        // An end whose reading panicked is one the kernel wouldn't scan.
        match outcome.unwrap_or(Outcome::Refused) {
            Outcome::Read(r) => reads.push(Read { number: *number, ..*r }),
            Outcome::Nothing => nothing.push(*number),
            Outcome::Refused => refused.push(*number),
        }
    }
    let through: Vec<Vec<bool>> =
        reads.iter().enumerate().map(|(i, r)| (0..r.slots.len()).map(|h| reads.iter().take(i).any(|e| through_earlier(e, r, h))).collect()).collect();
    for (r, t) in reads.iter_mut().zip(through) {
        r.through = t;
    }
    // Group the ends whose scans match; most ends first.
    let mut groups: Vec<(usize, Vec<u32>)> = Vec::new();
    for (i, r) in reads.iter().enumerate() {
        match groups.iter_mut().find(|(k, _)| reads.get(*k).is_some_and(|g| same(g, r, &ask))) {
            Some((_, ends)) => ends.push(r.number),
            None => groups.push((i, vec![r.number])),
        }
    }
    groups.sort_by_key(|(_, ends)| std::cmp::Reverse(ends.len()));
    let names = |ends: &[u32]| ends.iter().map(|n| format!("{mark}.{n}")).collect::<Vec<_>>().join(", ");
    let (mut lines, mut info) = (Vec::new(), Vec::new());
    let (mut kinds, mut sources) = (Vec::with_capacity(groups.len()), Vec::with_capacity(groups.len()));
    let mut cuts = Cuts { hole, slot: mslot, top, bottom, tools: Vec::new(), ends: Vec::new() };
    for (k, numbers) in groups {
        let Some(r) = reads.get(k) else { continue };
        let mut kind = kind_of(r, numbers, &ask);
        let (from, from_info) = (lines.len(), info.len());
        let who = names(&kind.ends);
        for (i, h) in kind.holes.iter().enumerate() {
            let what = match h.state {
                HoleState::OnRoot => "sits on the root radius",
                HoleState::OnCorner => "sits on the corner radius",
                HoleState::Behind => "sits on structure behind",
                HoleState::Off => "sits off the member",
                HoleState::Overlap => "overlaps an existing hole",
                _ => continue,
            };
            lines.push(format!("{who}: hole {} {what}", i + 1));
        }
        if let Some(other) = &kind.plate_to_plate
            && kind.holes.iter().any(|h| h.state == HoleState::NoPartner)
        {
            lines.push(format!("{who}: {other} has no hole here"));
        }
        // Plate to plate nothing is cut: the other plate's holes are its own.
        let cut: Vec<usize> = if kind.plate_to_plate.is_some() {
            Vec::new()
        } else {
            kind.holes.iter().enumerate().filter(|(_, h)| h.state != HoleState::Shared).map(|(i, _)| i).collect()
        };
        // Each hole as deep as any of its points leaves the member (a tube: the far wall's
        // outside); a hole that leaves it nowhere (over structure behind, on a radius) only
        // through the wall. Holes of one depth share a tool.
        // ponytail: a tool per distinct depth, so a tapered flange's holes can take one each; a
        // depth tolerance coarser than the zone's if that costs.
        let mut tools: Vec<Tool> = Vec::new();
        for &i in &cut {
            let (Some(range), Some(h)) = (ask.holes.get(i), at.get(i)) else { continue };
            let (depth, exit) = hole_depth(&r.scan, range, r.tol);
            if depth <= r.tol {
                continue;
            }
            match tools.iter_mut().find(|t| t.exit == exit && (t.depth - depth).abs() <= 2.0 * r.tol) {
                Some(t) => t.holes.push(*h),
                None => tools.push(Tool { kind: kinds.len(), holes: vec![*h], depth, exit }),
            }
        }
        cuts.tools.extend(tools);
        for &number in &kind.ends {
            let (Some(read), Some((_, fr))) = (reads.iter().find(|r| r.number == number), ends.iter().find(|(n, _)| *n == number)) else {
                continue;
            };
            cuts.ends.push(EndCut {
                kind: kinds.len(),
                name: format!("{mark}.{number}"),
                body: read.face.body.clone(),
                frame: fr.clone(),
                face: outer_z + read.face.gap,
            });
        }
        for on in plate_conflicts(&kind) {
            lines.push(format!("{who}: the plate runs onto the {on}, so it can't sit flat"));
        }
        if kind.gap > r.tol {
            lines.push(format!("{who}: plate is {} mm off the face", frame::short((kind.gap * 10.0).round() / 10.0)));
        }
        if r.face.gap < -r.tol {
            let into = frame::short((-r.face.gap * 10.0).round() / 10.0);
            lines.push(format!("{who}: plate runs {into} mm into {}; turn on Fit Ends", kind.label));
        }
        if kind.taper {
            info.push(format!("{who}: taper washers needed"));
        }
        kind.checks = lines.get(from..).unwrap_or_default().iter().chain(info.get(from_info..).unwrap_or_default()).cloned().collect();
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
    Ok((MatingReport { kinds, lines, sources }, Some(cuts)))
}

/// How deep the tool of the hole whose points are `range` cuts, mm from the face, and whether it
/// leaves the member there: as deep as any of its points leaves it (a tube: the far wall's
/// outside); a hole that leaves it nowhere (over structure behind, on a radius) only through the
/// wall.
fn hole_depth(scan: &WallScan, range: &std::ops::Range<usize>, tol: f64) -> (f64, bool) {
    let out = scan.exits.get(range.clone()).unwrap_or_default().iter().copied().fold(0.0, f64::max);
    if out > tol { (out, true) } else { (scan.thickness, false) }
}

/// Whether hole `h` of `later` lies on the axis of a hole of `earlier`, both through one body
/// (not an Endplate Connector's plate), and that hole's cut reaches `later`'s face: its slot ends
/// on that hole's, each within the zone tolerance of the line through it along `earlier`'s plate
/// normal, and `later`'s face no deeper from `earlier`'s than that hole cuts (the two flanges of
/// an I-section are each cut on their own).
fn through_earlier(earlier: &Read, later: &Read, h: usize) -> bool {
    let tol = 2.0 * earlier.tol.max(later.tol);
    let n = earlier.axis;
    let on_axis = |p: Vec3, q: Vec3| {
        let d = p - q;
        (d - n * along(Vec3::ZERO, n, d)).len() <= tol
    };
    let deep = along(earlier.face_at, n, later.face_at);
    let Some(&(a, b)) = later.slots.get(h) else { return false };
    earlier.face.body == later.face.body
        && !earlier.face.plate_body
        && along(Vec3::ZERO, n, later.axis).abs() > FACING
        && earlier
            .slots
            .iter()
            .zip(&earlier.depths)
            .any(|(&(p, q), &depth)| deep > -tol && deep <= depth + tol && ((on_axis(a, p) && on_axis(b, q)) || (on_axis(a, q) && on_axis(b, p))))
}

/// Cuts each kind's holes into the mating bodies of its ends, in `st`: each of its tools built
/// once per hand, placed per end, and the tools on one body cut in one subtraction. A line per
/// tool that won't build and per body the cut fails on, naming their ends.
fn cut(st: &mut ModelState, c: &Cuts) -> Vec<String> {
    let mut lines = Vec::new();
    let names = |ends: &[&EndCut]| ends.iter().map(|e| e.name.as_str()).collect::<Vec<_>>().join(", ");
    let mut placed: BTreeMap<&str, (Vec<Traced>, Vec<&EndCut>)> = BTreeMap::new();
    for t in &c.tools {
        let ends: Vec<&EndCut> = c.ends.iter().filter(|e| e.kind == t.kind).collect();
        if ends.is_empty() {
            continue;
        }
        let hands = [1, -1].map(|h| ends.iter().any(|e| e.frame.hand == h));
        let solids = match hole_tool_nums(c, t).and_then(|p| both_hands(&p, &t.holes, hands, hole_tool)) {
            Ok(s) => s,
            Err(e) => {
                lines.push(format!("{}: couldn't cut the mating holes: {e}", names(&ends)));
                continue;
            }
        };
        for e in ends {
            // The tool's z = 0 lies its reach in front of the face.
            match place(&solids, &e.frame, e.face - 2.0 * OVERSHOOT) {
                Ok(tool) => {
                    let (tools, on) = placed.entry(e.body.as_str()).or_default();
                    tools.push(numbered_tool(tool));
                    on.push(e);
                }
                Err(err) => lines.push(format!("{}: couldn't cut the mating holes: {err}", e.name)),
            }
        }
    }
    for (body, (tools, ends)) in placed {
        if let Err(e) = cut_body(st, body, &tools) {
            lines.push(format!("{}: couldn't cut the mating holes: {e}", names(&ends)));
        }
    }
    lines
}

/// Body `body` of `st` with `tools` cut from it in one subtraction.
fn cut_body(st: &mut ModelState, body: &str, tools: &[Traced]) -> crate::Result<()> {
    let gone = || DocError::Invalid("the mating body no longer exists".into());
    let i = st.bodies.iter().position(|b| b.name == body).ok_or_else(gone)?;
    let mb = st.bodies.get(i).ok_or_else(gone)?;
    let tool = match tools {
        [one] => one.clone(),
        _ => Traced::step(kernel::union_all(&tools.iter().map(|t| &t.body).collect::<Vec<_>>())?, &tools.iter().collect::<Vec<_>>()),
    };
    let cut = kernel::boolean(&mb.body, &tool.body, BoolOp::Cut)?
        .ok_or_else(|| DocError::Invalid("cutting the mating holes left nothing of the member".into()))?;
    let made = mb.remade(Traced::step(cut, &[&mb.traced(), &tool]));
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = made;
    }
    Ok(())
}

/// The plate whose holes make tool `t` ([`hole_tool`]): its holes' bounds grown past their
/// chamfers. Its z runs into the member, the face at z = 2 × [`OVERSHOOT`], so the plate's hole
/// chamfer at z = 0 (`plate_solid`'s bottom) is the mating top chamfer, grown by 2 × OVERSHOOT to
/// be its size at the face. Where the holes leave the member, z = t lies 2 × OVERSHOOT past it
/// with the mating bottom chamfer, grown the same way; where they don't, z = t lies OVERSHOOT
/// past `depth`, so the tool stops at `depth`, and there is no bottom chamfer.
fn hole_tool_nums(c: &Cuts, t: &Tool) -> crate::Result<PlateNums> {
    let (holes, depth) = (&t.holes, t.depth);
    let reach = 2.0 * OVERSHOOT;
    let grow = |d: f64| if d > 0.0 { d + reach } else { d };
    let (far, bottom) = if t.exit { (reach, grow(c.bottom)) } else { (OVERSHOOT, 0.0) };
    let margin = c.hole / 2.0 + c.slot / 2.0 + c.top.max(c.bottom) + 2.0 * reach + 1.0;
    let (lo, hi) = holes
        .iter()
        .fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), h| ([lo[0].min(h.x), lo[1].min(h.y)], [hi[0].max(h.x), hi[1].max(h.y)]));
    if !(c.top.is_finite() && c.top >= 0.0 && c.bottom.is_finite() && c.bottom >= 0.0) {
        return Err(DocError::Invalid("the mating hole chamfers must be numbers of 0 or more".into()));
    }
    if ![lo[0], lo[1], hi[0], hi[1], margin, depth].iter().all(|v| v.is_finite()) {
        return Err(DocError::Invalid("the mating holes' sizes must be finite numbers".into()));
    }
    Ok(PlateNums {
        x0: lo[0] - margin,
        x1: hi[0] + margin,
        y0: lo[1] - margin,
        y1: hi[1] + margin,
        t: reach + depth + far,
        hole: c.hole,
        slot: c.slot,
        limit: 0.0,
        ch: [0.0, 0.0, 0.0, bottom, grow(c.top)],
    })
}

/// The mating holes of `holes` as one solid in plate coordinates: a slab inside the plate of `p`
/// ([`hole_tool_nums`]), [`OVERSHOOT`] short of its faces and outline, less that plate with its
/// chamfered holes ([`plate_solid`], as the end plate's own): the holes and their chamfer cones,
/// reaching OVERSHOOT in front of the member's face. No face of the slab lies in one of the plate's.
fn hole_tool(p: &PlateNums, holes: &[HoleAt]) -> crate::Result<kernel::Body> {
    let plate = plate_solid(p, holes)?;
    let (lo, hi) = (Vec2::new(p.x0 + OVERSHOOT, p.y0 + OVERSHOOT), Vec2::new(p.x1 - OVERSHOOT, p.y1 - OVERSHOOT));
    let slab = Region2 { outer: Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]), holes: Vec::new() };
    let mut slabs = kernel::extrude(&Plane::XY, std::slice::from_ref(&slab), OVERSHOOT, p.t - OVERSHOOT)?;
    let slab = slabs.pop().filter(|_| slabs.is_empty()).ok_or_else(|| DocError::Invalid("the hole tool is not one solid".into()))?;
    kernel::boolean(&slab, &plate, BoolOp::Cut)?.ok_or_else(|| DocError::Invalid("the hole tool came out empty".into()))
}

/// One end's mating face and its scan: [`Outcome::Nothing`] when no face lies behind its plate,
/// [`Outcome::Refused`] when the kernel won't read the faces it searches, or one lies there but
/// the kernel won't scan it (or the points asked pass its cap). `copy`: scan a copy of the
/// mating body ([`scan_wall`]), for ends read side by side.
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
    copy: bool,
) -> Outcome {
    let h = f64::from(fr.hand);
    let n = fr.plane.normal() * h;
    let Some(outer) = Plane::new(fr.plane.origin + n * outer_z, fr.plane.x, fr.plane.y) else { return Outcome::Refused };
    let face = match mating_face(doc, st, f, fr, outer, &ask.outline, max_gap, ep.t) {
        Ok(Some(face)) => face,
        Ok(None) => return Outcome::Nothing,
        Err(_) => return Outcome::Refused,
    };
    let Some(b) = st.body(&face.body) else { return Outcome::Refused };
    let regions = match face_regions(b, &face.faces, &outer, n, face.gap, tolerance(b)) {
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
        faces: face.faces.clone(),
        origin: (outer.origin + n * face.gap).into(),
        x: (fr.plane.x * h).into(),
        y: fr.plane.y.into(),
        section_axis: (if long_x { fr.plane.x } else { fr.plane.y }).into(),
        reach: if size.is_finite() { size.clamp(1.0, MAX_REACH) } else { MAX_REACH },
        front: (ep.x1 - ep.x0).max(ep.y1 - ep.y0).clamp(1.0, MAX_REACH),
        points: ask.points.iter().map(|&p| flip(p)).collect(),
        lines: ask.lines.iter().map(|&(a, b)| (flip(a), flip(b))).collect(),
    };
    let Some((tol, scan)) = scan_wall(&b.body, &q, copy) else {
        return Outcome::Refused;
    };
    let outline = loops(&regions);
    let source = Source {
        body: b.body.clone(),
        query: WallQuery { points: Vec::new(), lines: Vec::new(), ..q },
        hand: h,
        bounds: [ep.x0, ep.y0, ep.x1, ep.y1],
        capsules: ask.capsules.clone(),
    };
    let label = label(doc, vals, b, scan.thickness, long_x);
    // Plate coordinates have the hand applied: the hand's x and its mirrored holes cancel.
    let at = |v: Vec2| fr.plane.origin + fr.plane.x * v.x + fr.plane.y * v.y;
    let slots = ask.capsules.iter().map(|&(a, b, _)| (at(a), at(b))).collect();
    let depths = ask.holes.iter().map(|range| hole_depth(&scan, range, tol).0).collect();
    let face_at = outer.origin + n * face.gap;
    Outcome::Read(Box::new(Read { number: 0, label, face, outline, scan, tol, source, axis: n, slots, face_at, depths, through: Vec::new() }))
}

/// The most wall scans [`scan_wall`] keeps: every end of several connectors and the editor's
/// shares, evaluated again in turn, stay kept. A scan is small; the bodies it holds are mostly
/// the same few members, shared with the model.
const SCANS_KEPT: usize = 64;

/// The wall scans asked lately: of the very same body (shared, not just equal) for the very same
/// query, with the body's zone tolerance.
#[allow(clippy::type_complexity)]
static SCANS: std::sync::Mutex<crate::end_plate::Recent<(kernel::Body, WallQuery), (f64, WallScan)>> =
    std::sync::Mutex::new(crate::end_plate::Recent::new(SCANS_KEPT));

#[cfg(test)]
thread_local! {
    /// How many wall scans [`scan_wall`] has asked the kernel for (not given again) on this thread.
    static WALL_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The most threads one connector's ends, or the editor's scan lines, are scanned on.
const SCAN_THREADS: usize = 8;

#[cfg(test)]
thread_local! {
    /// Scan one after another on this thread, to compare with side by side.
    static SERIAL_SCANS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How many threads scans run on side by side: the cores, at most [`SCAN_THREADS`] (one where
/// there are no threads, as on the web).
fn scan_threads() -> usize {
    #[cfg(test)]
    if SERIAL_SCANS.get() {
        return 1;
    }
    std::thread::available_parallelism().map_or(1, usize::from).clamp(1, SCAN_THREADS)
}

/// `body`'s wall scan for `q` and the body's zone tolerance; `None` when the kernel refuses it.
/// A scan of the very same body for the very same query is given again ([`SCANS_KEPT`]): an
/// edit evaluates the connector again with its mating body unchanged, and the editor asks for
/// the same scan lines with every preview. `copy`: scan a copy of the body ([`copy_of`]), which
/// no other scan holds, so scans of one body run side by side.
fn scan_wall(body: &kernel::Body, q: &WallQuery, copy: bool) -> Option<(f64, WallScan)> {
    let kept = |k: &(kernel::Body, WallQuery)| k.0.same_shape(body) && k.1 == *q;
    let found = SCANS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(kept);
    if found.is_some() {
        return found;
    }
    let own = if copy { copy_of(body) } else { None };
    let Ok((tol, Some(scan))) = kernel::probe::probe(own.as_ref().unwrap_or(body), "wall scan", |p| (p.zone_tolerance(), p.wall_scan(q))) else {
        return None;
    };
    #[cfg(test)]
    WALL_SCANS.set(WALL_SCANS.get() + 1);
    let (key, value) = ((body.clone(), q.clone()), (tol, scan.clone()));
    let same = |a: &(kernel::Body, WallQuery), b: &(kernel::Body, WallQuery)| a.0.same_shape(&b.0) && a.1 == b.1;
    // Dropped after the lock: a scan another thread put meanwhile, or the oldest (perhaps the
    // last hold on a member body).
    let dropped = SCANS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).put(key, value, same);
    drop(dropped);
    Some((tol, scan))
}

/// A copy of `body` that no other probe holds: its record and the faces it holds unchecked
/// (built with "Certify geometry" off), which the kernel takes as built; `None` when the kernel
/// won't take the record back.
fn copy_of(body: &kernel::Body) -> Option<kernel::Body> {
    kernel::Body::from_record(body.record().clone()).ok().map(|copy| copy.with_unchecked_faces(body.unchecked_faces()))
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
/// bolted to within the zone tolerance, every hole and grid point's verdict, the holes an earlier
/// end cuts, how deep each hole point leaves the member (one set of hole tools fits both), and
/// the verdicts along the plate's lines.
fn same(a: &Read, b: &Read, ask: &Asked) -> bool {
    let tol = 2.0 * a.tol.max(b.tol);
    let (s, t) = (&a.scan, &b.scan);
    (s.thickness - t.thickness).abs() <= tol
        && s.tube == t.tube
        && s.taper == t.taper
        && (a.face.gap - b.face.gap).abs() <= tol
        && a.face.plate_body == b.face.plate_body
        && (!a.face.plate_body || a.face.body == b.face.body)
        && s.points == t.points
        && a.through == b.through
        && ask.holes.iter().all(|range| {
            let (x, y) = (s.exits.get(range.clone()), t.exits.get(range.clone()));
            x.zip(y).is_some_and(|(x, y)| x.iter().zip(y).all(|(a, b)| (a - b).abs() <= tol))
        })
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
        .enumerate()
        .map(|(i, range)| {
            let seen = r.scan.points.get(range.clone()).unwrap_or_default();
            // An existing hole of the face round all of ours, or an earlier end's on its axis: one
            // bolt through both. Plate to plate, the other plate's holes are the only place for one.
            let shared = r.through.get(i).copied().unwrap_or(false) || (!seen.is_empty() && seen.iter().all(|v| *v == WallVerdict::Open));
            if shared || r.face.plate_body {
                let state = if shared { HoleState::Shared } else { HoleState::NoPartner };
                return HoleVerdict { state, clearance: None };
            }
            let state = [
                (WallVerdict::RootRadius, HoleState::OnRoot),
                (WallVerdict::CornerRadius, HoleState::OnCorner),
                (WallVerdict::Behind, HoleState::Behind),
                (WallVerdict::Proud, HoleState::Behind),
                (WallVerdict::Off, HoleState::Off),
                // Partly over an existing hole.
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
        checks: Vec::new(),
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

//! The flat of a sheet made from surfaces (#6748). The sheet, its panels on their surfaces where
//! they lie folded and the joints between them, is the master; its flat is derived from it by
//! `solidcraft_feature_sheet_metal::develop`. Here are the pieces the development lays out (each placed panel
//! less its trims, the bend zones, and the tabs cuts leave), and the planar booleans they are cut
//! and joined by. The flat pattern is made of these pieces, and the folded solid of the same
//! pieces carried back onto the panels' surfaces, edge for edge.

use cad_geom::det::DetMath;
use cad_values::{Loop2, Region2, Seg2, Vec2};
pub(crate) use solidcraft_feature_sheet_metal::ConvertedEdge;
use solidcraft_feature_sheet_metal::{
    Development, Joint, JointKind, Zone, crossings, join_stretches, overlap_across, shared_edge_ways, shared_sides, zone_middle, zones_cross,
};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, Ring};
use solidcraft_kernel::BoolOp;

use crate::sheet::FlatWork;
use crate::sheet_surface_cuts::{holds, near_each_other, region_holds};
use crate::{DocError, Result, SurfaceSheet};

/// Entry `index` of `list`, the `what` (say "face") an id read from a record or from a sheet's
/// own lists names: [`DocError::Missing`] where the list has no such entry, never a panic.
pub(crate) fn entry<'a, T>(list: &'a [T], index: usize, what: &'static str) -> Result<&'a T> {
    list.get(index).ok_or(DocError::Missing { what, index, count: list.len() })
}

/// A piece of a development's flat: a panel's material less its trims, a bend's zone (by its
/// place in the development's zones), or a tab: a piece of a zone that the cuts leave joined to
/// one of its panels only, which rides with that panel, flat, where the rest of the zone bends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Piece {
    Panel(usize),
    Zone(usize),
    /// A piece of zone `.0`, riding with panel `.1`.
    Tab(usize, usize),
}

/// Complete source sets aligned with a region's actual segments. None means unknown;
/// a boolean that meets an unknown boundary cannot manufacture a partial known set.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RegionOrigins {
    pub outer: Vec<Option<Vec<ConvertedEdge>>>,
    pub holes: Vec<Vec<Option<Vec<ConvertedEdge>>>>,
}

impl RegionOrigins {
    pub(crate) fn unknown(r: &Region2) -> Self {
        Self { outer: vec![None; r.outer.segs.len()], holes: r.holes.iter().map(|h| vec![None; h.segs.len()]).collect() }
    }

    pub(crate) fn loop_at(&self, k: usize) -> Option<&[Option<Vec<ConvertedEdge>>]> {
        if k == 0 { Some(&self.outer) } else { self.holes.get(k - 1).map(Vec::as_slice) }
    }

    /// Permute only metadata at a caller's existing loop-orientation event.
    pub(crate) fn oriented(&self, outer_reversed: bool, holes_reversed: &[bool]) -> Self {
        let mut out = self.clone();
        if outer_reversed {
            out.outer.reverse();
        }
        for (i, hole) in out.holes.iter_mut().enumerate() {
            if holes_reversed.get(i).copied().unwrap_or(false) {
                hole.reverse();
            }
        }
        out
    }

    /// Follow a development's own recorded parent segment or the source of a generated rip.
    fn developed(flat: &solidcraft_feature_sheet_metal::FlatPanel, own: Option<&Self>, joints: &[Joint], work: &mut FlatWork) -> Self {
        let cost = (|| {
            let mut count = 0usize;
            for lp in std::iter::once(&flat.region.outer).chain(&flat.region.holes) {
                count = count.checked_add(lp.segs.len())?;
            }
            let slots = count.checked_mul(std::mem::size_of::<Option<Vec<ConvertedEdge>>>() + std::mem::size_of::<ConvertedEdge>())?;
            slots.checked_add((flat.region.holes.len() + 1).checked_mul(std::mem::size_of::<Vec<Option<Vec<ConvertedEdge>>>>())?)
        })();
        if !work.charge_history(cost) {
            return Self::default();
        }
        let mut loops = std::iter::once(&flat.region.outer).chain(&flat.region.holes).enumerate().map(|(li, lp)| {
            lp.segs
                .iter()
                .enumerate()
                .map(|(si, _)| match flat.origins.get(li).and_then(|l| l.get(si)) {
                    Some(solidcraft_feature_sheet_metal::EdgeFrom::Own(k)) => {
                        split_sources(own.and_then(|o| o.loop_at(li)).and_then(|l| l.get(*k)).unwrap_or(&None))
                    }
                    Some(solidcraft_feature_sheet_metal::EdgeFrom::Rip(j)) => match joints.get(*j).map(|joint| &joint.kind) {
                        Some(JointKind::Rip(rip)) => rip.source.map(|e| vec![e]),
                        _ => None,
                    },
                    None => None,
                })
                .collect::<Vec<_>>()
        });
        Self { outer: loops.next().unwrap_or_default(), holes: loops.collect() }
    }
}

/// Without parameter intervals, a split child's complete contributor set is known only
/// when its parent had one source. Mixed parents remain ambiguous, never a favorite subset.
pub(crate) fn split_sources(tag: &Option<Vec<ConvertedEdge>>) -> Option<Vec<ConvertedEdge>> {
    match tag.as_deref() {
        Some([one]) => Some(vec![*one]),
        _ => None,
    }
}

/// Precharge source-reference copies, Vec storage, and comparison work before allocation.
/// This observer has no influence on the geometry work allowance or its errors.
pub(crate) fn charge_sources<'a>(
    work: &mut FlatWork,
    tags: impl IntoIterator<Item = &'a Option<Vec<ConvertedEdge>>>,
    copies: usize,
    sorting: bool,
) -> bool {
    let cost = (|| {
        let mut slots = 0usize;
        let mut refs = 0usize;
        for tag in tags {
            slots = slots.checked_add(1)?;
            refs = refs.checked_add(tag.as_ref().map_or(0, Vec::len))?;
        }
        let storage = slots
            .checked_mul(std::mem::size_of::<Option<Vec<ConvertedEdge>>>())?
            .checked_add(refs.checked_mul(std::mem::size_of::<ConvertedEdge>())?)?
            .checked_mul(copies)?;
        let comparisons = if sorting { refs.checked_mul(refs.max(1).ilog2() as usize + 1)? } else { 0 };
        storage.checked_add(comparisons)
    })();
    work.charge_history(cost)
}

/// All known parents of one constructed run; one unknown segment makes the run unknown.
pub(crate) fn union_sources<'a, I>(tags: I, work: &mut FlatWork) -> Option<Vec<ConvertedEdge>>
where
    I: IntoIterator<Item = &'a Option<Vec<ConvertedEdge>>>,
    I::IntoIter: Clone,
{
    let tags = tags.into_iter();
    if !charge_sources(work, tags.clone(), 1, true) {
        return None;
    }
    let mut all = Vec::new();
    for tag in tags {
        all.extend(tag.as_ref().filter(|s| !s.is_empty())?.iter().copied());
    }
    all.sort();
    all.dedup();
    (!all.is_empty()).then_some(all)
}

/// An explicit paired result. Geometry-only callers deliberately discard origins.
#[derive(Clone, Debug)]
pub(crate) struct Regions<T = Region2> {
    pub geometry: Vec<T>,
    pub origins: Vec<RegionOrigins>,
}

impl Regions {
    pub(crate) fn unknown(geometry: Vec<Region2>) -> Self {
        let origins = geometry.iter().map(RegionOrigins::unknown).collect();
        Self { geometry, origins }
    }
}

pub(crate) type Pieces = Regions<(Piece, Region2)>;

#[derive(Clone, Copy)]
pub(crate) struct PieceSource<'a> {
    pub geometry: &'a [(Piece, Region2)],
    pub origins: &'a [RegionOrigins],
}

impl Pieces {
    pub(crate) fn source(&self) -> PieceSource<'_> {
        PieceSource { geometry: &self.geometry, origins: &self.origins }
    }
}

/// Resolve the kernel's current-input boundary indices against complete caller source sets.
pub(crate) fn compose_regions(
    output: Vec<solidcraft_kernel::RegionWithHistory>,
    a: &[RegionOrigins],
    b: &[RegionOrigins],
    work: &mut FlatWork,
) -> Regions {
    let overhead = (|| {
        let mut slots = 0usize;
        let mut loops = 0usize;
        for out in &output {
            loops = loops.checked_add(out.holes.len().checked_add(1)?)?;
            slots = slots.checked_add(out.outer.len())?;
            for hole in &out.holes {
                slots = slots.checked_add(hole.len())?;
            }
        }
        slots
            .checked_mul(std::mem::size_of::<Option<Vec<ConvertedEdge>>>())?
            .checked_add(loops.checked_mul(std::mem::size_of::<Vec<Option<Vec<ConvertedEdge>>>>())?)
    })();
    if !work.charge_history(overhead) {
        let geometry = output.into_iter().map(|out| out.region).collect::<Vec<_>>();
        let origins = vec![RegionOrigins::default(); geometry.len()];
        return Regions { geometry, origins };
    }
    let mut geometry = Vec::with_capacity(output.len());
    let mut origins = Vec::with_capacity(output.len());
    for out in output {
        let mut compose = |source: &Option<Vec<solidcraft_kernel::InputBoundary>>| -> Option<Vec<ConvertedEdge>> {
            let source = source.as_ref().filter(|s| !s.is_empty())?;
            let lookup = |s: &solidcraft_kernel::InputBoundary| -> Option<&Option<Vec<ConvertedEdge>>> {
                let input = match s.operand {
                    0 => a,
                    1 => b,
                    _ => return None,
                };
                let region = input.get(s.region)?;
                let lp = match s.loop_kind {
                    solidcraft_kernel::BoundaryLoop::Outer => &region.outer,
                    solidcraft_kernel::BoundaryLoop::Hole(k) => region.holes.get(k)?,
                };
                lp.get(s.segment)
            };
            // Resolve every parent before allocation; never retain a partial known set.
            let mut refs = 0usize;
            for s in source {
                let parents = lookup(s)?.as_ref().filter(|s| !s.is_empty())?;
                if !s.whole && parents.len() != 1 {
                    return None;
                }
                refs = refs.checked_add(parents.len())?;
            }
            let cost = refs
                .checked_mul(std::mem::size_of::<ConvertedEdge>())
                .and_then(|n| n.checked_add(std::mem::size_of::<Vec<ConvertedEdge>>()))
                .and_then(|n| refs.checked_mul(refs.max(1).ilog2() as usize + 1).and_then(|sort| n.checked_add(sort)));
            if !work.charge_history(cost) {
                return None;
            }
            let mut all = Vec::new();
            for s in source {
                let input = match s.operand {
                    0 => a,
                    1 => b,
                    _ => return None,
                };
                let region = input.get(s.region)?;
                let lp = match s.loop_kind {
                    solidcraft_kernel::BoundaryLoop::Outer => &region.outer,
                    solidcraft_kernel::BoundaryLoop::Hole(k) => region.holes.get(k)?,
                };
                all.extend(lp.get(s.segment)?.as_ref().filter(|s| !s.is_empty())?.iter().copied());
            }
            all.sort();
            all.dedup();
            (!all.is_empty()).then_some(all)
        };
        origins.push(RegionOrigins {
            outer: out.outer.iter().map(&mut compose).collect(),
            holes: out.holes.iter().map(|h| h.iter().map(&mut compose).collect()).collect(),
        });
        geometry.push(out.region);
    }
    Regions { geometry, origins }
}

/// How near (mm) a cut may come to a piece's loops and still be a hole of it as it is: as near
/// as the sew joins points.
const CLEAR: f64 = 1e-6;

/// How far (mm) a piece's edge may lie off a zone's tangent line and still run along it.
/// Matches the kernel's planar boolean vertex-merge reach (`2e-5` mm): a cut corner within kernel
/// vertex tolerance of a tangent line can pull the shared endpoint off the exact line by more than
/// `1e-7` mm while the piece still runs along the bend (#35449).
pub(crate) const ON_LINE: f64 = 2e-5;

/// The grid (mm) the pieces are laid on (see [`on_grid`]): a corner this near a line is on it.
const ON_GRID: f64 = 1e-9;

/// Shortest edge (mm) along a zone's tangent line that still counts as running along it.
/// Kept separate from [`ON_LINE`] at the pre-#35449 `1e-7` mm threshold so short exact contacts
/// between `1e-7` and `2e-5` mm are still sorted as running along the line.
const MIN_ALONG_EDGE: f64 = 1e-7;

/// A development's pieces before they are joined: each placed panel less its trims, and the
/// zones less what their panels leave out under them, all less what the development cuts from the
/// flat (the corners' reliefs and the sheet's cuts), with each piece of a zone sorted by what still
/// holds it (see [`sort_zones`]), and their longest arcs halved (see [`halved`]). The flat pattern
/// and the folded solid are both made of them, edge for edge.
pub(crate) fn pieces(dev: &Development, seeds: &[RegionOrigins], joints: &[Joint], work: &mut FlatWork) -> Result<Pieces> {
    #[cfg(test)]
    crate::eval::cost_tests::count_flat();
    let mut pieces = Vec::new();
    let mut origins = Vec::new();
    for (i, flat) in dev.panels.iter().enumerate() {
        let Some(flat) = flat else { continue };
        let placed = on_grid(&flat.region);
        let source = RegionOrigins::developed(flat, seeds.get(i), joints, work);
        let trims: Vec<Region2> = dev.trims.iter().filter(|t| t.panel == i).map(|t| on_grid(&t.region)).collect();
        if trims.is_empty() {
            pieces.push((Piece::Panel(i), placed));
            origins.push(source);
        } else {
            // Until the kernel's planar booleans take several tools that share an edge (#6748):
            // trims of two bends can share an edge and a corner with the panel, which the
            // planar booleans take apart only one tool at a time, so join them first.
            let trims = stage(&format!("joining panel {i}'s trims"), planar_union(Regions::unknown(trims), work))?;
            let left =
                stage(&format!("trimming panel {i}"), boolean_past_holes(&[placed], &trims.geometry, BoolOp::Cut, &[source], &trims.origins, work))?;
            pieces.extend(left.geometry.into_iter().map(|r| (Piece::Panel(i), r)));
            origins.extend(left.origins);
        }
    }
    // Each zone less what its panels leave out under the bend (see `Zone::cuts`): a cut clear
    // inside the zone is a hole of it as it is, the rest are cut from it, and from no other piece.
    // What a zone and its cuts come from is not known, as for a zone left whole.
    let mut cut_zones = false;
    for (z, zone) in dev.zones.iter().enumerate() {
        let region = on_grid(&zone.region);
        if zone.cuts.is_empty() {
            origins.push(RegionOrigins::unknown(&region));
            pieces.push((Piece::Zone(z), region));
            continue;
        }
        cut_zones = true;
        let cuts = stage(
            &format!("joining what bend {}'s panels leave out under it", z + 1),
            planar_union(Regions::unknown(zone.cuts.iter().map(on_grid).collect()), work),
        )?;
        let (inside, across): (Vec<Region2>, Vec<Region2>) = cuts.geometry.into_iter().partition(|c| holds_clear(&region, c));
        let mut left = if across.is_empty() {
            Regions::unknown(vec![region])
        } else {
            let source = [RegionOrigins::unknown(&region)];
            let tools: Vec<RegionOrigins> = across.iter().map(RegionOrigins::unknown).collect();
            stage(&format!("cutting bend {}", z + 1), boolean_past_holes(&[region], &across, BoolOp::Cut, &source, &tools, work))?
        };
        for c in inside {
            match left.geometry.iter_mut().zip(&mut left.origins).find(|(r, _)| holds_clear(r, &c)) {
                Some((r, source)) => {
                    source.holes.push(vec![None; c.outer.segs.len()]);
                    r.holes.push(c.outer.ccw().reversed());
                }
                None => {
                    let tool = [RegionOrigins::unknown(&c)];
                    left = stage(
                        &format!("cutting bend {}", z + 1),
                        boolean_past_holes(&left.geometry, std::slice::from_ref(&c), BoolOp::Cut, &left.origins, &tool, work),
                    )?;
                }
            }
        }
        pieces.extend(left.geometry.into_iter().map(|r| (Piece::Zone(z), r)));
        origins.extend(left.origins);
    }
    let pieces = Regions { geometry: pieces, origins };
    if dev.cuts.is_empty() {
        return Ok(halved(if cut_zones { sort_zones(dev, pieces, work)? } else { pieces }, work));
    }
    // A cut clear inside one piece is a hole of it as it is, its curves kept; the rest are cut
    // from every piece they reach. A cut that came clear of the pieces but meets what the others
    // cut from them is cut the same way, after them.
    // A cut's corner a hair off a bend's line goes onto it first: the planar booleans would draw
    // each piece's corner there part of the way to it, the panel's and the zone's to two places,
    // and the folded pieces would not meet (#37952).
    let lines: Vec<[Vec2; 2]> = dev.zones.iter().flat_map(|z| [z.near, z.far]).collect();
    // An edge shorter than the planar booleans' vertices reach goes before that: they lost the
    // panel or the bend it ran into (#41748).
    let onto = |l: &Loop2| {
        let segs = cad_geom::sketch::loop_without_short_pieces(&l.segs, ON_LINE);
        Loop2 { segs: cad_geom::sketch::loop_corners_onto_lines(&segs, &lines, ON_LINE, ON_GRID) }
    };
    let cuts: Vec<Region2> =
        dev.cuts.iter().map(|c| on_grid(&Region2 { outer: onto(&c.outer), holes: c.holes.iter().map(&onto).collect() })).collect();
    let (inside, across): (Vec<&Region2>, Vec<&Region2>) = cuts.iter().partition(|c| pieces.geometry.iter().any(|(_, r)| holds_clear(r, c)));
    let mut out = cut_from(pieces, &across, work)?;
    let mut late = Vec::new();
    for c in inside {
        match out.geometry.iter_mut().zip(&mut out.origins).find(|((_, r), _)| holds_clear(r, c)) {
            Some(((_, r), source)) => {
                source.holes.push(vec![None; c.outer.segs.len()]);
                r.holes.push(c.outer.ccw().reversed());
            }
            None => late.push(c),
        }
    }
    let cut = cut_from(out, &late, work)?;
    Ok(halved(sort_zones(dev, cut, work)?, work))
}

/// The pieces with each arc of more than three quarters of a turn (a hole's whole circle) halved
/// at the middle of its own sweep: two arcs of its circle that meet where the one did. Until the
/// kernel (solidcore, #1597) takes a circular edge round any sweep, and a whole circle on one
/// vertex, the folded solid's wall along such an arc is two faces, one on each half (see
/// `sheet_surface_fold::cells`, which takes these pieces' arcs as they are). The flat keeps the
/// same two edges: an edge of the flat is an edge of the folded sheet.
fn halved(mut pieces: Pieces, work: &mut FlatWork) -> Pieces {
    let tags = pieces.origins.iter().flat_map(|r| r.outer.iter().chain(r.holes.iter().flatten()));
    if !charge_sources(work, tags, 4, false) {
        pieces.origins = vec![RegionOrigins::default(); pieces.geometry.len()];
    }
    let halves = |l: Loop2, source: Vec<Option<Vec<ConvertedEdge>>>| {
        let mut tags = Vec::new();
        let segs = l
            .segs
            .into_iter()
            .enumerate()
            .flat_map(|(k, e)| {
                let tag = source.get(k).cloned().flatten();
                match e {
                    Seg2::Arc { center, radius, start, sweep } if sweep.abs() > std::f64::consts::PI * 1.5 => {
                        let half = sweep / 2.0;
                        let tag = split_sources(&tag);
                        tags.extend([tag.clone(), tag]);
                        vec![Seg2::Arc { center, radius, start, sweep: half }, Seg2::Arc { center, radius, start: start + half, sweep: half }]
                    }
                    e => {
                        tags.push(tag);
                        vec![e]
                    }
                }
            })
            .collect();
        (Loop2 { segs }, tags)
    };
    let mut geometry = Vec::new();
    let mut origins = Vec::new();
    for (k, (piece, r)) in pieces.geometry.into_iter().enumerate() {
        let source = pieces.origins.get(k).cloned().unwrap_or_else(|| RegionOrigins::unknown(&r));
        let (outer, outer_tags) = halves(r.outer, source.outer);
        let mut holes = Vec::new();
        let mut hole_tags = Vec::new();
        for (i, h) in r.holes.into_iter().enumerate() {
            let (h, tags) = halves(h, source.holes.get(i).cloned().unwrap_or_default());
            holes.push(h);
            hole_tags.push(tags);
        }
        geometry.push((piece, Region2 { outer, holes }));
        origins.push(RegionOrigins { outer: outer_tags, holes: hole_tags });
    }
    Regions { geometry, origins }
}

/// Closes the outlines of `regions` where a boolean left them open: where two cuts' outlines cross
/// at a corner of each, a hair apart, it takes the corners for one and leaves the curves short of
/// each other, and the folded faces would not close there (#41748). A gap in the flat grows on the
/// outside of a bend, so one of a tenth of what the sew joins ([`CLEAR`]) is closed already.
fn ends_met(regions: &mut [Region2]) {
    let met = |l: &mut Loop2| l.segs = cad_geom::sketch::loop_with_ends_met(&l.segs, 0.1 * CLEAR, ON_LINE);
    for r in regions {
        met(&mut r.outer);
        r.holes.iter_mut().for_each(met);
    }
}

/// `pieces` less `cuts`, joined first: what each piece leaves, each a piece of the same kind.
fn cut_from(mut pieces: Pieces, cuts: &[&Region2], work: &mut FlatWork) -> Result<Pieces> {
    if !charge_sources(work, pieces.origins.iter().flat_map(|r| r.outer.iter().chain(r.holes.iter().flatten())), 1, false) {
        pieces.origins = vec![RegionOrigins::default(); pieces.geometry.len()];
    }
    if cuts.is_empty() {
        return Ok(pieces);
    }
    let mut cuts = stage("joining what is cut from the flat", planar_union(Regions::unknown(cuts.iter().map(|c| (*c).clone()).collect()), work))?;
    ends_met(&mut cuts.geometry);
    let mut out = Vec::with_capacity(pieces.geometry.len());
    let mut origins = Vec::new();
    for (k, (piece, region)) in pieces.geometry.into_iter().enumerate() {
        let source = pieces.origins.get(k).cloned().unwrap_or_else(|| RegionOrigins::unknown(&region));
        let mut cut = stage("cutting the flat", boolean_past_holes(&[region], &cuts.geometry, BoolOp::Cut, &[source], &cuts.origins, work))?;
        ends_met(&mut cut.geometry);
        out.extend(cut.geometry.into_iter().map(|r| (piece, r)));
        origins.extend(cut.origins);
    }
    Ok(Regions { geometry: out, origins })
}

/// Whether `cut` lies clear inside `region`, so that it is a hole of it as it is: within its
/// outline, outside its holes, crossing none of its loops and nowhere nearer them than
/// [`CLEAR`].
pub(crate) fn holds_clear(region: &Region2, cut: &Region2) -> bool {
    let Some(start) = cut.outer.segs.first().map(Seg2::start) else { return false };
    if !cut.holes.is_empty() || !region_holds(region, start) {
        return false;
    }
    // Chords this far inside the curves: two loops whose chords stay farther apart than twice
    // that and `CLEAR` are clear of each other.
    let sag: f64 = 1e-4;
    let ring = std::cell::OnceCell::new();
    // Exact upper bound on the chord deviation of `Seg2::polyline(sag)` for lines and arcs;
    // `None` for other curve kinds or degenerate arcs, which fall back to the polyline check.
    let seg_sag = |s: &Seg2| -> Option<f64> {
        match *s {
            Seg2::Line { .. } => Some(0.0),
            Seg2::Arc { radius, sweep, .. } => {
                if !(radius.is_finite() && radius > 0.0 && sweep.is_finite()) {
                    return None;
                }
                let tol = sag.max(radius.abs() * 1e-6).max(1e-9);
                let step = if tol < radius { 2.0 * (1.0 - tol / radius).clamp(-1.0, 1.0).det_acos() } else { std::f64::consts::TAU / 8.0 };
                let n = ((sweep.abs() / step).ceil() as usize).clamp(2, 4096);
                let half = sweep.abs() / (2.0 * n as f64);
                if half > std::f64::consts::FRAC_PI_2 {
                    return None;
                }
                Some(radius * (1.0 - half.det_cos()))
            }
            _ => None,
        }
    };
    let loop_joint_gap = |l: &Loop2| l.joints().map(|(a, b)| a.end().dist(b.start())).fold(0.0_f64, f64::max);
    let cut_max_sag = cut.outer.segs.iter().try_fold(0.0_f64, |m, s| Some(m.max(seg_sag(s)?)));
    let cut_gap = loop_joint_gap(&cut.outer);
    // Boxes that hold the loops' curves (see [`loop_box`]): a loop whose box stays farther than
    // `CLEAR` from the cut's is clear of it.
    let reach = loop_box(&cut.outer);
    let near = |b: &Aabb2| b.min.x <= reach.max.x && reach.min.x <= b.max.x && b.min.y <= reach.max.y && reach.min.y <= b.max.y;
    let gap = |a: &Ring<Vec2>, b: &Ring<Vec2>| {
        a.iter().map(|p| b.edges().map(|(q0, q1)| segment_distance(*p, *q0, *q1)).fold(f64::INFINITY, f64::min)).fold(f64::INFINITY, f64::min)
    };
    std::iter::once(&region.outer).chain(&region.holes).all(|l| {
        if !near(&crate::sheet_surface_cuts::loop_box(l)) {
            return true;
        }
        if l.segs.first().is_some_and(|s| holds(&cut.outer, s.start())) {
            return false;
        }
        if let (Some(c_sag), Some(l_sag)) = (cut_max_sag, l.segs.iter().try_fold(0.0_f64, |m, s| Some(m.max(seg_sag(s)?)))) {
            let joint_gap = cut_gap.max(loop_joint_gap(l));
            if joint_gap.is_finite() {
                let margin = 2.0 * sag + CLEAR + c_sag.max(l_sag) + joint_gap + 1e-12;
                if cut.outer.segs.iter().all(|s| l.segs.iter().all(|e| matches!(near_each_other(s, e, margin), Ok(false)))) {
                    return true;
                }
            }
        }
        if !crossings(&cut.outer.segs, &l.segs).is_empty() {
            return false;
        }
        let ring = ring.get_or_init(|| cut.outer.polyline(sag));
        let other = l.polyline(sag);
        gap(ring, &other).min(gap(&other, ring)) > 2.0 * sag + CLEAR
    })
}

/// How far `p` lies from the segment from `a` to `b`.
fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let t = if d.len2() > 0.0 { ((p - a).dot(d) / d.len2()).clamp(0.0, 1.0) } else { 0.0 };
    p.dist(a + d * t)
}

/// The pieces with each piece of a zone sorted by what still holds it: one that runs along both
/// its panels' tangent lines bends with the zone; one that runs along only one is a tab of that
/// panel. A piece that runs along neither is refused. A zone left with nothing that bends (cuts
/// part the sheet there) leaves its panels as pieces of their own, each where the bend held it.
///
/// A tab that runs along its panel's line only beside that panel's material, sharing no edge
/// with it, holds no more than what the rest of the flat leaves it. Such a tab is where the
/// zone's reach runs on past a cut: a fold of a tab between slanted slits takes a zone as wide as
/// the tab where the tab is widest, so its corners lie past the slits, on the plate, or on the
/// zone of the next tab where that is folded too (a collar's corner). What the panels and the
/// other bends' zones hold there is theirs; what they leave (where the other panel's trim stops
/// it short of the zone) stays flat with the zone's other panel. Before, these corners rode up
/// with the folded tab, loose beside it (#24259).
fn sort_zones(dev: &Development, pieces: Pieces, work: &mut FlatWork) -> Result<Pieces> {
    /// What a piece of the flat is, once sorted: anything but a tab as it is, or a tab of zone
    /// `z` riding with panel `rides`, `other` the zone's other panel.
    enum Kind {
        Is(Piece),
        Tab { z: usize, rides: usize, other: usize },
    }
    let Regions { geometry, origins } = pieces;
    let mut kinds = Vec::with_capacity(geometry.len());
    for (piece, region) in &geometry {
        let Piece::Zone(z) = *piece else {
            kinds.push(Kind::Is(*piece));
            continue;
        };
        let zone = dev.zones.get(z).ok_or_else(|| DocError::Invalid(format!("the flat has no bend {}", z + 1)))?;
        kinds.push(match (along(region, zone.near), along(region, zone.far)) {
            (true, true) => Kind::Is(Piece::Zone(z)),
            (true, false) => Kind::Tab { z, rides: zone.panels[0], other: zone.panels[1] },
            (false, true) => Kind::Tab { z, rides: zone.panels[1], other: zone.panels[0] },
            (false, false) => {
                return Err(DocError::Invalid(format!("a cut leaves a piece of bend {} joined to neither of its panels: not supported yet", z + 1)));
            }
        });
    }
    // For each tab that shares no edge with its panel: what the rest of the flat leaves of it.
    let mut left: Vec<Option<Pieces>> = Vec::with_capacity(geometry.len());
    for (k, ((_, region), kind)) in geometry.iter().zip(&kinds).enumerate() {
        let &Kind::Tab { z, rides, other } = kind else {
            left.push(None);
            continue;
        };
        let Some(zone) = dev.zones.get(z) else {
            left.push(None);
            continue;
        };
        // Joined to its panel: an edge along the bend the two share, for more than a rounding.
        let joined = |r: &Region2| shared_edge_ways(region, r, zone).is_some_and(|(along, _)| along > SHARED);
        if geometry.iter().any(|(x, r)| *x == Piece::Panel(rides) && joined(r)) {
            left.push(None);
            continue;
        }
        let reach = loop_box(&region.outer);
        let holds = |kind: &Kind| matches!(*kind, Kind::Is(Piece::Panel(_))) || matches!(*kind, Kind::Is(Piece::Zone(w)) if w != z);
        let held: Vec<(&Region2, &RegionOrigins)> = geometry
            .iter()
            .zip(&origins)
            .zip(&kinds)
            .filter(|(((_, r), _), kind)| holds(kind) && !boxes_clear(&reach, &[loop_box(&r.outer)]))
            .map(|(((_, r), o), _)| (r, o))
            .collect();
        if held.is_empty() {
            left.push(None);
            continue;
        }
        // One at a time: the planar booleans don't take several tools that share an edge, as the
        // panels and zones round a corner do.
        let source = origins.get(k).cloned().unwrap_or_else(|| RegionOrigins::unknown(region));
        let mut cut = Regions { geometry: vec![region.clone()], origins: vec![source] };
        for (h, o) in held {
            if cut.geometry.is_empty() {
                break;
            }
            let by = boolean_past_holes(&cut.geometry, std::slice::from_ref(h), BoolOp::Cut, &cut.origins, std::slice::from_ref(o), work);
            cut = stage("sorting a bend's pieces", by)?;
        }
        let geometry = cut.geometry.into_iter().map(|r| (Piece::Tab(z, other), r)).collect();
        left.push(Some(Regions { geometry, origins: cut.origins }));
    }
    let mut out = Regions { geometry: Vec::with_capacity(geometry.len()), origins: Vec::with_capacity(geometry.len()) };
    let mut origins = origins.into_iter();
    for (((_, region), kind), left) in geometry.into_iter().zip(kinds).zip(left) {
        let source = origins.next().unwrap_or_else(|| RegionOrigins::unknown(&region));
        if let Some(left) = left {
            out.geometry.extend(left.geometry);
            out.origins.extend(left.origins);
            continue;
        }
        let piece = match kind {
            Kind::Is(piece) => piece,
            Kind::Tab { z, rides, .. } => Piece::Tab(z, rides),
        };
        out.geometry.push((piece, region));
        out.origins.push(source);
    }
    Ok(out)
}

/// Whether an edge of `region`'s outline runs along the line from `a` to `b` for more than a
/// rounding.
pub(crate) fn along(region: &Region2, [a, b]: [Vec2; 2]) -> bool {
    let l = a.dist(b);
    let Some(u) = (b - a).normalized() else { return false };
    let on = |p: Vec2| (p - a).cross(u).abs() <= ON_LINE && (-ON_LINE..=l + ON_LINE).contains(&(p - a).dot(u));
    region.outer.segs.iter().any(|s| matches!(s, Seg2::Line { .. }) && s.length() > MIN_ALONG_EDGE && on(s.start()) && on(s.end()))
}

/// A development's pieces (see [`pieces`]) joined into its flat.
pub(crate) fn join_pieces(pieces: &[(Piece, Region2)], work: &mut FlatWork) -> Result<Vec<Region2>> {
    let regions: Vec<Region2> = pieces.iter().map(|(_, r)| r.clone()).collect();
    // The holes clear of every other piece, and of their own piece's outline and other holes
    // (see [`holes_apart`]), stay out of the union, and go back after it. A hole that touches its
    // piece's outline (a cut-out with a corner on the sheet's edge, which the planar booleans
    // read so) is the outline there: it goes through the union with it.
    let reach: Vec<Aabb2> = regions.iter().map(|r| loop_box(&r.outer)).collect();
    let mut carried: Vec<Loop2> = Vec::new();
    let mut bare = Vec::with_capacity(regions.len());
    for (i, r) in regions.into_iter().enumerate() {
        let others: Vec<Aabb2> = reach.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, b)| *b).collect();
        let apart = holes_apart(&r);
        let mut near = Vec::new();
        for (h, apart) in r.holes.into_iter().zip(apart) {
            if apart && boxes_clear(&loop_box(&h), &others) {
                carried.push(h);
            } else {
                near.push(h);
            }
        }
        bare.push(Region2 { outer: r.outer, holes: near });
    }
    let joined = stage("joining the sheet's pieces", planar_union(Regions::unknown(bare), work))?;
    let carried = carried
        .into_iter()
        .map(|h| {
            let tags = vec![None; h.segs.len()];
            (h, tags)
        })
        .collect();
    Ok(stage("joining the sheet's pieces", put_back(joined, carried, work))?.geometry)
}

impl SurfaceSheet {
    /// On the shown flat, one entry per bend in bend order. A slot can split the center line
    /// into several stretches within one box. A cut that takes the entire zone leaves `None`.
    pub fn bend_zone_bounds(&self) -> Vec<Option<Aabb2>> {
        // Use the same grid and exact queries as the flat. Reading its boundaries
        // keeps even the holes carried past the booleans in `join_pieces` out of
        // the boolean's size cap.
        let clip = cad_geom::profile::RegionClip { close: CLOSE, on_grid: ON_GRID, crossings, contains: region_holds };
        let mut boxes = Vec::with_capacity(self.bends.len());
        for bend in &self.bends {
            let bounds = clip.bounds(&on_grid(&bend.zone), &self.regions);
            boxes.push((!bounds.is_empty()).then_some(bounds));
        }
        boxes
    }
}

/// How long (mm) an edge two pieces of the flat share must be to join them: far longer than the
/// booleans' rounding at the corners of a union, far shorter than any edge a sheet is drawn with.
pub(crate) const SHARED: f64 = 1e-4;

/// How a flange laid out in a hole meets another piece of the flat where nothing joins them (see
/// [`refuse_overlaps`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Meets {
    /// It runs into the other piece, across the bend it hangs from: how far (mm) its far end lies
    /// past where it first meets the other (its overrun), and how far across the bend they
    /// overlap.
    Into { past: f64, overlap: f64 },
    /// It ends on an edge of the other piece that runs along its bend: its tip on the hole's far
    /// edge.
    Tip,
    /// Its sides, and nothing else of it, lie along edges of the other piece that run across its
    /// bend: no relief parts it from the hole's sides.
    Sides,
    /// It shares an edge with the other piece otherwise.
    Edge,
}

/// Refuses a sheet whose flange on a hole's edge (an internal flange, or tongue) does not lie
/// clear in the hole when laid flat. Such a flange's bend zone, or the flange, lies in a hole of
/// its panel's piece, and the flange, with all that bends from it, is laid out in the hole, held
/// to the rest of the sheet by that bend alone. Where any of it runs past the hole's edge into
/// the sheet or ends on that edge, the flat would join it to the sheet where it bends away: that
/// is refused, saying which. Where only a flange's sides lie along the hole's, with no relief
/// between, the blank is cut there with no width: those cuts are returned, from the bend's tangent
/// line out to the flange's far end, for [`SurfaceSheet::slits`]. A hem that lies so is refused.
/// Two such flanges that run into each other in one hole (at its corner, or from opposite edges) are refused alike. Only these
/// flanges are looked at: elsewhere a sheet's pieces overlap where its bends meet (zones at an
/// outline's corner, flanges at a concave corner), and a flange in a notch of the outline with no
/// relief builds, with a note. Joined pieces (a zone and its panels, a tab and the panel it rides
/// with, panels a seam joins) may share an edge but no area; the bends of a split edge's
/// stretches (`junctions`) stand side by side in the hole, joined at the junction, and the pieces
/// of each may share an edge with the other's but no area either. A bend's tabs
/// (what a cut leaves of its zone, lying flat with one of its panels) are compared with nothing:
/// they lie in the zone's reach, beside the panels, which show any overlap there (and where a
/// fold's zone runs past a slanted slit onto the sheet, a collar's tab, #11903's Fold route, what
/// is left of it there stays with the sheet: see [`sort_zones`]).
pub(crate) fn refuse_overlaps(
    sheet: &solidcraft_feature_sheet_metal::Sheet,
    junctions: &[[usize; 2]],
    dev: &Development,
    pieces: &[(Piece, Region2)],
    work: &mut FlatWork,
) -> Result<Vec<[Vec2; 2]>> {
    use solidcraft_feature_sheet_metal::JointKind;
    use std::collections::{BTreeMap, BTreeSet};

    // A point of panel `q` as laid out before its trims and the flat's cuts: its outline's
    // corners' centroid, as the kernel reads it, where the panel holds it.
    let inner = |q: usize| {
        let region = &dev.panels.get(q).and_then(Option::as_ref)?.region;
        let corners: Vec<[f64; 2]> = region.outer.segs.iter().map(|s| [s.start().x, s.start().y]).collect();
        let [x, y] = solidcraft_kernel::points::centroid_and_mean_radius(&corners).ok()?.centroid;
        let mean = Vec2::new(x, y);
        region_holds(region, mean).then_some(mean)
    };
    // The bends laid out in a hole of a panel they bend from (the zone's middle in the hole, the
    // flange's panel, or where the flange starts): the zone, that panel and the flange's.
    let mut tongues = Vec::new();
    for (z, zone) in dev.zones.iter().enumerate() {
        let m = zone_middle(zone);
        // In a hole of the panel's pieces, or of the panel as laid out before its trims and the
        // flat's cuts: where a ring of flanges round a hole is ripped open at its corners (a
        // collar converted from a solid), the corners' reliefs part the panel's pieces round the
        // hole, which then hold no hole at all.
        let in_hole = |r: &Region2, m: Vec2| holds(&r.outer, m) && r.holes.iter().any(|h| holds(h, m));
        let in_hole_at = |p: usize, m: Vec2| {
            pieces.iter().any(|(x, r)| *x == Piece::Panel(p) && in_hole(r, m))
                || dev.panels.get(p).and_then(Option::as_ref).is_some_and(|f| in_hole(&f.region, m))
        };
        // The zone's middle in a hole of panel `p`, or the other panel in it. A collar recognized
        // from its outside face (#11903) has its hole where that face has it, at the bends'
        // sharps, and each zone runs from the outside setback short of its sharp for the bend's
        // allowance: across the hole's edge, its middle on the panel's side, where the allowance
        // is the longer (R 0.5, T 0.8, a right angle), and wholly on that side where the setback
        // is (R 1, T 2). Its flange is laid out in the hole all the same.
        // Or where the other panel starts, right past the bend (the middle of the zone's edge on its
        // side): a flange laid out far past the hole (#9961), its corners' centroid past the hole's
        // far edge and its flat cutting the hole open through the outline, still starts in it.
        let [a, b] = zone.panels;
        let start = |[p, q]: [Vec2; 2]| (p + q) * 0.5;
        let in_hole_of =
            |p: usize, other: usize, past: Vec2| in_hole_at(p, m) || in_hole_at(p, past) || inner(other).is_some_and(|q| in_hole_at(p, q));
        if in_hole_of(a, b, start(zone.far)) {
            tongues.push((z, a, b));
        } else if in_hole_of(b, a, start(zone.near)) {
            tongues.push((z, b, a));
        }
    }
    if tongues.is_empty() {
        return Ok(Vec::new());
    }
    let zone_of = |j: usize| dev.zones.iter().position(|z| z.joint == j);
    // Each panel's joints that hold it to another (bends and seams: a rip holds nothing): the
    // joint, the other panel, and the bend's zone.
    let mut held: Vec<Vec<(usize, usize, Option<usize>)>> = vec![Vec::new(); sheet.panels.len()];
    for (j, joint) in sheet.joints.iter().enumerate() {
        if matches!(joint.kind, JointKind::Rip(_)) {
            continue;
        }
        for (p, q) in [(joint.a.panel, joint.b.panel), (joint.b.panel, joint.a.panel)] {
            if let Some(l) = held.get_mut(p) {
                l.push((j, q, zone_of(j)));
            }
        }
    }
    // The panels that joint `j` holds on the side of `child`, each with the zone of the bend it
    // hangs from (a panel a seam joins hangs from its neighbour's): `z` for `child`.
    let beyond = |j: usize, child: usize, z: usize| {
        let mut hang = BTreeMap::from([(child, z)]);
        let mut queue = vec![(child, z)];
        while let Some((p, from)) = queue.pop() {
            for &(k, q, zk) in held.get(p).map_or(&[][..], Vec::as_slice) {
                if k != j && !hang.contains_key(&q) {
                    let zq = zk.unwrap_or(from);
                    hang.insert(q, zq);
                    queue.push((q, zq));
                }
            }
        }
        hang
    };
    // The pieces of the panels `hang` holds, by their index in `pieces`, each with the zone it
    // hangs from: the panels', the tabs that ride with them, the zones of the bends between them,
    // and `z`'s.
    let riding = |hang: &BTreeMap<usize, usize>, z: usize| -> BTreeMap<usize, usize> {
        let both = |w: usize| dev.zones.get(w).is_some_and(|zone| zone.panels.iter().all(|p| hang.contains_key(p)));
        let from = |x: Piece| match x {
            Piece::Panel(p) => hang.get(&p).copied(),
            Piece::Tab(w, p) => hang.contains_key(&p).then_some(w),
            Piece::Zone(w) => (w == z || both(w)).then_some(w),
        };
        pieces.iter().enumerate().filter_map(|(k, (x, _))| from(*x).map(|w| (k, w))).collect()
    };
    let seamed = |p: usize, q: usize| {
        sheet.joints.iter().any(|j| matches!(j.kind, JointKind::Seam) && ((j.a.panel, j.b.panel) == (p, q) || (j.a.panel, j.b.panel) == (q, p)))
    };
    let zone_holds = |w: usize, p: usize| dev.zones.get(w).is_some_and(|zone| zone.panels.contains(&p));
    // Two pieces the sheet joins, which may share an edge.
    let joined = |x: Piece, y: Piece| match (x, y) {
        (Piece::Panel(p), Piece::Panel(q)) => seamed(p, q),
        (Piece::Panel(p), Piece::Zone(w)) | (Piece::Zone(w), Piece::Panel(p)) => zone_holds(w, p),
        (Piece::Panel(p), Piece::Tab(_, q)) | (Piece::Tab(_, q), Piece::Panel(p)) => p == q,
        (Piece::Zone(v), Piece::Tab(w, _))
        | (Piece::Tab(v, _), Piece::Zone(w))
        | (Piece::Tab(v, _), Piece::Tab(w, _))
        | (Piece::Zone(v), Piece::Zone(w)) => v == w,
    };
    // Each flange in a hole: its bend's zone, its joint, the panel it bends from, and its pieces.
    let mut laid = Vec::new();
    for &(z, parent, child) in &tongues {
        let Some(j) = dev.zones.get(z).map(|zone| zone.joint) else { continue };
        let hang = beyond(j, child, z);
        // A ring of bends back to the panel (strips side by side, laid out only where the ring
        // closes, `Development::loops`): no flange hanging in the hole.
        if !hang.contains_key(&parent) {
            laid.push((z, j, parent, riding(&hang, z)));
        }
    }
    let hem = |w: usize| {
        matches!(dev.zones.get(w).and_then(|zone| sheet.joints.get(zone.joint)).map(|j| &j.kind),
            Some(JointKind::Bend(b)) if b.angle >= std::f64::consts::PI - 1e-6)
    };
    // The cuts with no width along the sides of the flanges that lie along their hole's.
    let mut cuts = Vec::new();
    for (z, j, parent, ride) in &laid {
        // The pieces of the bends that butt this one at a junction of a split edge.
        let mut beside = BTreeSet::new();
        for &[x, y] in junctions {
            let k = if x == *j {
                y
            } else if y == *j {
                x
            } else {
                continue;
            };
            let Some(zk) = zone_of(k) else { continue };
            let Some(ck) = dev.zones.get(zk).and_then(|zone| zone.panels.iter().copied().find(|p| p != parent)) else { continue };
            beside.extend(riding(&beyond(k, ck, zk), zk).into_keys());
        }
        // Whether this flange's sides lie along the hole's, and all it shares across a bend.
        let mut cut = false;
        let mut sides = Vec::new();
        for (&ka, &from) in ride {
            let (Some((xa, ra)), Some(bend)) = (pieces.get(ka), dev.zones.get(from)) else { continue };
            // A bend's tabs are compared with nothing (see above).
            if matches!(xa, Piece::Tab(..)) {
                continue;
            }
            let reach = loop_box(&ra.outer);
            for (kb, (xb, rb)) in pieces.iter().enumerate() {
                if matches!(xb, Piece::Tab(..)) || ride.contains_key(&kb) || boxes_clear(&reach, &[loop_box(&rb.outer)]) {
                    continue;
                }
                // A piece of a bend beside this one at a junction: joined to it there.
                let near = beside.contains(&kb);
                if !near {
                    sides.extend(shared_sides(ra, rb, bend));
                }
                let Some(meets) = meeting(ra, rb, bend, near || joined(*xa, *xb), work)? else { continue };
                if near {
                    return Err(DocError::Invalid(
                        "flanges on two stretches of a hole's split edge run into each other when laid flat: their flats must lie side by side in the hole, so shorten or narrow the one that reaches across".into(),
                    ));
                }
                // Another flange laid out in the hole, whose pieces hold `kb` and not `ka`.
                let other = laid.iter().find(|(w, _, _, r)| w != z && r.contains_key(&kb) && !r.contains_key(&ka));
                if other.is_none() && meets == Meets::Sides && !hem(from) {
                    cut = true;
                    continue;
                }
                return Err(DocError::Invalid(match other {
                    Some((w, _, w_parent, _)) if dev.zones.get(*w).is_some_and(|other| zones_cross(other, bend)) => {
                        // Closed at the corner: a rip between the two flanges, as Convert opens a
                        // ring of walls round a hole (a collar).
                        let flange = |zone: usize, parent: usize| dev.zones.get(zone).and_then(|zn| zn.panels.iter().copied().find(|p| *p != parent));
                        let ripped = |a: usize, b: usize| {
                            sheet.joints.iter().any(|j| matches!(j.kind, JointKind::Rip(_)) && ((j.a.panel, j.b.panel) == (a, b) || (j.a.panel, j.b.panel) == (b, a)))
                        };
                        if matches!((flange(*z, *parent), flange(*w, *w_parent)), (Some(a), Some(b)) if ripped(a, b)) {
                            "two flanges that meet at a corner of a hole run into each other when laid flat in it: not supported yet (their ends would have to be cut on the diagonal there). Draw the flat with a slit from each corner of the hole and Fold the flanges up, or end one short of the corner".to_string()
                        } else {
                            "two flanges at a corner of a hole run into each other when laid flat: end one short of the corner".to_string()
                        }
                    }
                    Some(_) => match meets {
                        Meets::Into { overlap, .. } => format!(
                            "two flanges on opposite edges of a hole run {overlap:.3} mm into each other when laid flat: together their flats must fit in the hole, so shorten them by more than that, or make the hole longer"
                        ),
                        _ => "two flanges on opposite edges of a hole meet when laid flat, and would stay joined there: shorten them, or make the hole longer".to_string(),
                    },
                    None => {
                        let subject = match (from == *z, hem(from)) {
                            (true, true) => "a hem on a hole's edge",
                            (true, false) => "a flange on a hole's edge",
                            (false, true) => "a hem on a flange in a hole",
                            (false, false) => "a flange on a flange in a hole",
                        };
                        match meets {
                            Meets::Into { past, .. } => format!(
                                "{subject} runs {past:.3} mm past the hole's edge when laid flat: its flat must lie in the hole, so shorten it by more than that, or make the hole longer"
                            ),
                            Meets::Tip => format!(
                                "{subject} ends on the hole's edge when laid flat, and its tip would stay joined to the sheet there: shorten it, or make the hole longer"
                            ),
                            // A hem (a flange's sides are cut free, above).
                            Meets::Sides => format!(
                                "{subject} lies along the hole's sides when laid flat, with no relief between, and would stay joined to the sheet there: make the hole wider than it"
                            ),
                            Meets::Edge => format!("{subject} touches the sheet past its bend when laid flat, and would stay joined to it there"),
                        }
                    }
                }));
            }
        }
        if cut {
            cuts.extend(sides);
        }
    }
    Ok(join_stretches(cuts))
}

/// What a sheet metal feature says of a flat that lies over itself (see [`lies_over_itself`]).
pub const LIES_OVER_ITSELF: &str = "laid flat, the sheet lies over itself";

/// How much of a flat lies over the rest of it (see [`lies_over_itself`]).
pub(crate) struct Over {
    /// How much of the flat is there twice (mm²).
    pub area: f64,
    /// Each place it does: the middle of the largest patch two pieces share there, and a panel it
    /// lies on or beside, the one both pieces belong to where there is one. The largest first, and
    /// none where no two pieces are found to share any.
    pub near: Vec<(Vec2, usize)>,
}

/// How far a size rounded to a few decimals may fall short of what it has to be (mm).
pub(crate) const ROUNDED_SIZE: f64 = 1e-3;

/// How much of the flat `dev` lays out as `pieces` lies over the rest of it: what they hold
/// together, less what `flat`, the pieces joined, holds. `None` where every piece lies clear of the
/// others but for the edges they share and strips no wider than [`ROUNDED_SIZE`]. Two bends that
/// reach into one corner, or a flange laid out over another, put more metal in the folded sheet than
/// there is in its flat, and no flat piece folds into it. The pieces are only looked at in pairs once
/// the areas say that some do overlap.
pub(crate) fn lies_over_itself(dev: &Development, pieces: &[(Piece, Region2)], flat: &[Region2]) -> Option<Over> {
    let laid: f64 = pieces.iter().map(|(_, r)| r.area()).sum();
    let outline: f64 = pieces.iter().flat_map(|(_, r)| r.loops()).flat_map(|l| &l.segs).map(|s| s.length()).sum();
    let area = laid - flat.iter().map(|r| r.area()).sum::<f64>();
    // Rounding, as in `meeting`.
    let rounding = 10.0 * CLOSE * outline;
    if !(area > rounding) {
        return None;
    }
    let of = |x: &Piece| match *x {
        Piece::Panel(p) | Piece::Tab(_, p) => [p, p],
        Piece::Zone(z) => dev.zones.get(z).map_or([usize::MAX; 2], |zone| zone.panels),
    };
    let boxes: Vec<Aabb2> = pieces.iter().map(|(_, r)| loop_box(&r.outer)).collect();
    let mut patches: Vec<(Aabb2, f64, usize)> = Vec::new();
    let mut strips = 0.0;
    for (k, ((x, a), reach)) in pieces.iter().zip(&boxes).enumerate() {
        for ((y, b), other) in pieces.iter().zip(&boxes).skip(k + 1) {
            if boxes_clear(reach, std::slice::from_ref(other)) {
                continue;
            }
            let (a, b) = (holes_near(a, b), holes_near(b, a));
            let (from_a, from_b) = (RegionOrigins::unknown(&a), RegionOrigins::unknown(&b));
            // A budget of its own: finding the place takes nothing from the build's.
            let mut work = FlatWork::new();
            let Ok(common) = planar_boolean(&[a], &[b], BoolOp::Intersect, &[from_a], &[from_b], &mut work) else { continue };
            for r in &common.geometry {
                let half_round = r.loops().flat_map(|l| &l.segs).map(|s| s.length()).sum::<f64>() / 2.0;
                if r.area() <= rounding.max(ROUNDED_SIZE * half_round) {
                    strips += r.area();
                    continue;
                }
                let [p, q] = of(x);
                let shared = of(y).into_iter().find(|s| *s == p || *s == q);
                patches.push((loop_box(&r.outer), r.area(), shared.unwrap_or(p)));
            }
        }
    }
    if patches.is_empty() && area - strips <= rounding {
        return None;
    }
    Some(Over { area, near: places(patches) })
}

/// The places `patches` make, each patch a box, its area and a panel it lies on: patches that meet are
/// one place (a bend and its flange both lie over a wall there), said by the middle of its largest
/// patch and that one's panel. The place of the largest patch first.
fn places(mut patches: Vec<(Aabb2, f64, usize)>) -> Vec<(Vec2, usize)> {
    patches.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut places: Vec<((Vec2, usize), Vec<Aabb2>)> = Vec::new();
    for (reach, _, panel) in patches {
        let met: Vec<usize> = places.iter().enumerate().filter(|(_, (_, boxes))| !boxes_clear(&reach, boxes)).map(|(i, _)| i).collect();
        // A patch between places makes them one, said by the first of them.
        let mut boxes = vec![reach];
        for &i in met.iter().skip(1).rev() {
            boxes.extend(places.remove(i).1);
        }
        match met.first().and_then(|&i| places.get_mut(i)) {
            Some((_, first)) => first.extend(boxes),
            None => places.push(((reach.center(), panel), boxes)),
        }
    }
    places.into_iter().map(|(at, _)| at).collect()
}

/// Region `r` with only the holes that reach region `of`'s box: a hole clear of it can't meet `of`.
fn holes_near(r: &Region2, of: &Region2) -> Region2 {
    let reach = [loop_box(&of.outer)];
    Region2 { outer: r.outer.clone(), holes: r.holes.iter().filter(|h| !boxes_clear(&loop_box(h), &reach)).cloned().collect() }
}

/// How region `a`, a flange's piece hanging from the bend whose zone is `zone`, meets region `b`
/// in the flat: `None` where they lie apart, or touch only at points. Two pieces the sheet joins
/// (`joined`) may share edges, and only overlapping is looked for. Read from their union: its area
/// less than theirs is an overlap, its outline shorter than theirs an edge they share. How far an
/// overlap runs across the bend, and which way the shared edges run, are the kernel's
/// ([`overlap_across`], [`shared_edge_ways`]).
fn meeting(a: &Region2, b: &Region2, zone: &Zone, joined: bool, work: &mut FlatWork) -> Result<Option<Meets>> {
    let area = |rs: &[Region2]| rs.iter().map(|r| r.area()).sum::<f64>();
    let length = |rs: &[Region2]| rs.iter().flat_map(Region2::loops).flat_map(|l| &l.segs).map(|s| s.length()).sum::<f64>();
    // Each with only the holes that reach the other's box: any other adds as much to the pair's area
    // and outline as to their union's, so leaving it out changes neither difference, and keeps a
    // plate's hundreds of cut holes out of the booleans.
    let (a, b) = (&holes_near(a, b), &holes_near(b, a));
    let pair = [a.clone(), b.clone()];
    let (whole, outline) = (area(&pair), length(&pair));
    let union = planar_union(Regions::unknown(pair.to_vec()), work)?.geometry;
    // Rounding: the booleans join corners within `CLOSE`, all round the outlines.
    if whole - area(&union) > 10.0 * CLOSE * outline {
        let common = planar_boolean(
            std::slice::from_ref(a),
            std::slice::from_ref(b),
            BoolOp::Intersect,
            &[RegionOrigins::unknown(a)],
            &[RegionOrigins::unknown(b)],
            work,
        )?
        .geometry;
        return Ok(overlap_across(a, &common, zone).map(|(past, overlap)| Meets::Into { past, overlap }));
    }
    let shared = (outline - length(&union)) / 2.0;
    if joined || !(shared > SHARED) {
        return Ok(None);
    }
    // Which way the edges they share run: along the bend (a tip), or across it (the sides).
    let Some((tip, sides)) = shared_edge_ways(a, b, zone) else { return Ok(None) };
    Ok(Some(if tip > SHARED && (tip > 0.5 * shared || sides > 0.5 * shared) {
        Meets::Tip
    } else if sides > 0.5 * shared && sides + SHARED >= shared {
        Meets::Sides
    } else {
        Meets::Edge
    }))
}

/// A loop's box, out by [`CLEAR`]: the box that holds its segments (see
/// [`crate::sheet_surface_cuts::loop_box`]).
fn loop_box(l: &Loop2) -> Aabb2 {
    crate::sheet_surface_cuts::loop_box(l).inflated(CLEAR)
}

/// Whether box `b` meets none of `of`.
pub(crate) fn boxes_clear(b: &Aabb2, of: &[Aabb2]) -> bool {
    of.iter().all(|o| b.max.x < o.min.x || o.max.x < b.min.x || b.max.y < o.min.y || o.max.y < b.min.y)
}

/// Whether loops `h` and `l`, each with its box (see [`loop_box`]), keep farther apart than
/// [`CLEAR`]: their boxes apart, or no segment of one that near a segment of the other, read
/// exactly (see [`near_each_other`]). A pair of curves no exact reading is known for is taken as
/// near: its loop goes through the planar booleans, which read it exactly.
fn loops_apart((h, hb): (&Loop2, Aabb2), (l, lb): (&Loop2, Aabb2)) -> bool {
    boxes_clear(&hb, std::slice::from_ref(&lb)) || h.segs.iter().all(|s| l.segs.iter().all(|e| matches!(near_each_other(s, e, CLEAR), Ok(false))))
}

/// For each hole of `region`, whether it keeps clear of the region's outline and its other holes
/// (see [`loops_apart`]). A hole that touches one of them, at a point or along an edge, bounds the
/// region's material with it: the planar booleans read a cut-out with a corner on the outline as
/// a hole that meets the outline at that corner. Such a hole is not a hole of the region as it
/// is: a boolean of the region takes it with the outline, never past it (see [`put_back`]).
fn holes_apart(region: &Region2) -> Vec<bool> {
    let n = region.holes.len();
    if n == 0 {
        return Vec::new();
    }
    let outer = (&region.outer, loop_box(&region.outer));
    let hole_boxes: Vec<Aabb2> = region.holes.iter().map(loop_box).collect();
    let mut apart: Vec<bool> = region.holes.iter().zip(&hole_boxes).map(|(h, &hb)| loops_apart((h, hb), outer)).collect();
    // Sweep holes sorted by min.x: two holes whose inflated boxes overlap in x must satisfy
    // later.min.x <= earlier.max.x, so the inner loop breaks once min.x passes max.x.
    let mut finite: Vec<(usize, &Loop2, Aabb2)> = Vec::with_capacity(n);
    let mut other: Vec<(usize, &Loop2, Aabb2)> = Vec::new();
    for (i, (h, &hb)) in region.holes.iter().zip(&hole_boxes).enumerate() {
        if hb.min.x.is_finite() && hb.max.x.is_finite() {
            finite.push((i, h, hb));
        } else {
            other.push((i, h, hb));
        }
    }
    finite.sort_by(|a, b| a.2.min.x.total_cmp(&b.2.min.x));
    for (pos, &(i, hi, bi)) in finite.iter().enumerate() {
        for &(j, hj, bj) in finite.get(pos + 1..).unwrap_or(&[]) {
            if bj.min.x > bi.max.x {
                break;
            }
            if !apart.get(i).copied().unwrap_or(false) && !apart.get(j).copied().unwrap_or(false) {
                continue;
            }
            if bi.max.y < bj.min.y || bj.max.y < bi.min.y {
                continue;
            }
            if !loops_apart((hi, bi), (hj, bj)) {
                if let Some(slot) = apart.get_mut(i) {
                    *slot = false;
                }
                if let Some(slot) = apart.get_mut(j) {
                    *slot = false;
                }
            }
        }
    }
    for &(i, hi, bi) in &other {
        for (j, (hj, &bj)) in region.holes.iter().zip(&hole_boxes).enumerate() {
            if i == j || (!apart.get(i).copied().unwrap_or(false) && !apart.get(j).copied().unwrap_or(false)) {
                continue;
            }
            if !loops_apart((hi, bi), (hj, bj)) {
                if let Some(slot) = apart.get_mut(i) {
                    *slot = false;
                }
                if let Some(slot) = apart.get_mut(j) {
                    *slot = false;
                }
            }
        }
    }
    apart
}

/// The holes `carried` back in the regions of `out` that hold them: each kept clear of every
/// other loop (see [`holes_apart`] and [`loop_clear_of`]), so that the region holding a point of
/// it holds it all, read exactly (see [`holds`]).
fn put_back(mut out: Regions, carried: Vec<(Loop2, Vec<Option<Vec<ConvertedEdge>>>)>, work: &mut FlatWork) -> Result<Regions> {
    let mut boxes: Vec<(Aabb2, Vec<Aabb2>)> = out.geometry.iter().map(|r| (loop_box(&r.outer), r.holes.iter().map(loop_box).collect())).collect();
    for (h, source) in carried {
        let Some(at) = h.segs.first().map(Seg2::start) else { continue };
        let ((r, tags), (_, hole_boxes)) = out
            .geometry
            .iter_mut()
            .zip(&mut out.origins)
            .zip(&mut boxes)
            .find(|((r, _), (outer_box, hole_boxes))| {
                outer_box.contains(at) && holds(&r.outer, at) && !r.holes.iter().zip(hole_boxes.iter()).any(|(k, kb)| kb.contains(at) && holds(k, at))
            })
            .ok_or_else(|| DocError::Invalid("a cut-out of the flat lost its piece".into()))?;
        hole_boxes.push(loop_box(&h));
        let hole_index = r.holes.len();
        r.holes.push(h);
        let needed = hole_index.checked_add(1);
        let storage = needed.and_then(|n| n.checked_mul(std::mem::size_of::<Vec<Option<Vec<ConvertedEdge>>>>())).and_then(|n| n.checked_mul(2));
        let additional = needed.map(|n| n.saturating_sub(tags.holes.len()));
        if work.charge_history(storage) && additional.is_some_and(|n| tags.holes.try_reserve_exact(n).is_ok()) {
            tags.holes.resize_with(hole_index, Vec::new);
            tags.holes.push(source);
        } else {
            *tags = RegionOrigins::default();
        }
    }
    Ok(out)
}

/// Whether loop `h` keeps clear of region `t`: apart from it by their boxes, or farther than
/// [`CLEAR`] from each of its loops (see [`loops_apart`]), outside its material and holding none
/// of it. Apart from every loop of `t`, `h` lies all inside or all outside each, and each of them
/// all inside or all outside `h`: one point of each answers, exactly (see [`holds`]).
pub(crate) fn loop_clear_of(h: &Loop2, t: &Region2) -> bool {
    let hb = loop_box(h);
    if boxes_clear(&hb, std::slice::from_ref(&loop_box(&t.outer))) {
        return true;
    }
    let loops: Vec<&Loop2> = std::iter::once(&t.outer).chain(&t.holes).collect();
    if !loops.iter().all(|l| loops_apart((h, hb), (*l, loop_box(l)))) {
        return false;
    }
    let Some(p) = h.segs.first().map(Seg2::start) else { return false };
    let within = holds(&t.outer, p) && !t.holes.iter().any(|k| holds(k, p));
    !within && !loops.iter().any(|l| l.segs.first().is_some_and(|s| holds(h, s.start())))
}

/// `op` of `a` with `b` ([`planar_boolean`]), the holes of `a` clear of every region of `b`
/// (see [`loop_clear_of`]) and of their own region's other loops (see [`holes_apart`]) left out
/// of it and put back in the region of the result that holds them.
pub(crate) fn boolean_past_holes(
    a: &[Region2],
    b: &[Region2],
    op: BoolOp,
    a_origins: &[RegionOrigins],
    b_origins: &[RegionOrigins],
    work: &mut FlatWork,
) -> Result<Regions> {
    let clear_of_tools = |h: &Loop2| b.iter().all(|t| loop_clear_of(h, t));
    let a_origins =
        if charge_sources(work, a_origins.iter().flat_map(|r| r.outer.iter().chain(r.holes.iter().flatten())), 2, false) { a_origins } else { &[] };
    let mut carried = Vec::new();
    let mut bare_origins = Vec::new();
    let bare: Vec<Region2> = a
        .iter()
        .enumerate()
        .map(|(ri, r)| {
            let source = a_origins.get(ri).cloned().unwrap_or_else(|| RegionOrigins::unknown(r));
            let mut near = Vec::new();
            let mut near_origins = Vec::new();
            for (hi, (h, apart)) in r.holes.iter().zip(holes_apart(r)).enumerate() {
                let tags = source.holes.get(hi).cloned().unwrap_or_else(|| vec![None; h.segs.len()]);
                if apart && clear_of_tools(h) {
                    carried.push((h.clone(), tags));
                } else {
                    near.push(h.clone());
                    near_origins.push(tags);
                }
            }
            bare_origins.push(RegionOrigins { outer: source.outer, holes: near_origins });
            Region2 { outer: r.outer.clone(), holes: near }
        })
        .collect();
    if carried.is_empty() {
        return planar_boolean(a, b, op, a_origins, b_origins, work);
    }
    put_back(planar_boolean(&bare, b, op, &bare_origins, b_origins, work)?, carried, work)
}

/// How far apart (mm) the planar booleans let a loop's segments end and still close it: the
/// kernel's own reading of a loop, which moves nothing.
const CLOSE: f64 = 1e-7;

/// `op` of `a` with `b` by the kernel's planar booleans, as the regions are: every edge of the
/// result is a piece of an edge of `a` or `b`, however short, and no corner moves. The work is
/// charged to `work`, which bounds the flat's.
pub(crate) fn planar_boolean(
    a: &[Region2],
    b: &[Region2],
    op: BoolOp,
    a_origins: &[RegionOrigins],
    b_origins: &[RegionOrigins],
    work: &mut FlatWork,
) -> Result<Regions> {
    let edges =
        |rs: &[Region2]| rs.iter().flat_map(|r| std::iter::once(&r.outer).chain(&r.holes)).fold(0usize, |n, l| n.saturating_add(l.segs.len()));
    let n = edges(a).saturating_add(edges(b));
    work.charge(n.saturating_mul(n).saturating_mul(16))?;
    #[cfg(test)]
    crate::eval::cost_tests::count_flat_boolean();
    Ok(compose_regions(solidcraft_kernel::planar_regions_boolean_with_history(a, b, op, CLOSE)?, a_origins, b_origins, work))
}

/// The union of `regions` ([`planar_boolean`]), in balanced rounds: many pieces side by side do
/// not each meet a growing union one at a time. Regions whose boxes keep clear of each other (see
/// [`loop_box`]) have nothing to join: a sheet's panels lie apart in its flat, and so do its bend
/// zones, and the two trims of a panel between two bends. They go on side by side as they are.
pub(crate) fn planar_union(mut regions: Regions, work: &mut FlatWork) -> Result<Regions> {
    if !charge_sources(work, regions.origins.iter().flat_map(|r| r.outer.iter().chain(r.holes.iter().flatten())), 1, false) {
        regions.origins = vec![RegionOrigins::default(); regions.geometry.len()];
    }
    let mut groups: Vec<Regions> = regions
        .geometry
        .into_iter()
        .enumerate()
        .map(|(k, r)| {
            let source = regions.origins.get(k).cloned().unwrap_or_else(|| RegionOrigins::unknown(&r));
            Regions { geometry: vec![r], origins: vec![source] }
        })
        .collect();
    while groups.len() > 1 {
        let mut next = Vec::with_capacity(groups.len().div_ceil(2));
        let mut iter = groups.into_iter();
        while let Some(a) = iter.next() {
            match iter.next() {
                Some(b) if apart(&a.geometry, &b.geometry) => next.push(Regions {
                    geometry: a.geometry.into_iter().chain(b.geometry).collect(),
                    origins: a.origins.into_iter().chain(b.origins).collect(),
                }),
                Some(b) => next.push(planar_boolean(&a.geometry, &b.geometry, BoolOp::Union, &a.origins, &b.origins, work)?),
                None => next.push(a),
            }
        }
        // The next round refuses an outline this one left open (#41748).
        if next.len() > 1 {
            next.iter_mut().for_each(|g| ends_met(&mut g.geometry));
        }
        groups = next;
    }
    Ok(groups.pop().unwrap_or_else(|| Regions::unknown(Vec::new())))
}

/// Whether every region of `a` keeps clear of every region of `b`: the boxes of their outlines
/// apart (see [`loop_box`]).
fn apart(a: &[Region2], b: &[Region2]) -> bool {
    let of: Vec<Aabb2> = b.iter().map(|r| loop_box(&r.outer)).collect();
    a.iter().all(|r| boxes_clear(&loop_box(&r.outer), &of))
}

/// A region with its points on a nanometer grid. Until the kernel's planar booleans weld edges
/// that nearly coincide (#6748): the development is exact, but two pieces can reach one corner by
/// different sums and land a rounding apart, and the planar booleans take two edges that nearly
/// coincide for two, where on the grid they coincide.
fn on_grid(r: &Region2) -> Region2 {
    let g = |v: Vec2| Vec2::new((v.x * 1e9).round() / 1e9, (v.y * 1e9).round() / 1e9);
    let seg = |s: &Seg2| match *s {
        Seg2::Line { a, b } => Seg2::Line { a: g(a), b: g(b) },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: g(center), radius, start, sweep },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: g(p0), p1: g(p1), p2: g(p2), p3: g(p3) },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: g(a), apex: g(apex), b: g(b), w },
        Seg2::Bezier { n, mut p } => {
            for q in p.iter_mut().take(usize::from(n) + 1) {
                *q = g(*q);
            }
            Seg2::Bezier { n, p }
        }
        Seg2::Rational { n, mut p, w } => {
            for q in p.iter_mut().take(usize::from(n) + 1) {
                *q = g(*q);
            }
            Seg2::Rational { n, p, w }
        }
    };
    let lp = |l: &Loop2| Loop2 { segs: l.segs.iter().map(seg).collect() };
    Region2 { outer: lp(&r.outer), holes: r.holes.iter().map(lp).collect() }
}

/// Names the step of making the flat an error came from.
fn stage<T>(what: &str, r: Result<T>) -> Result<T> {
    r.map_err(|e| DocError::Invalid(format!("{what}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_loop(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
        Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)])
    }

    /// A contour's flat of 16 bends, its panels first and then its zones, as a development gives
    /// them: panels lie apart and so do zones, so only the rounds that bring a zone to its panels
    /// run a boolean, 2 where each of the 32 joins ran one. The flat is the one plain rectangle.
    #[test]
    fn pieces_that_lie_apart_are_joined_without_a_boolean() {
        let piece = |x0: f64, x1: f64| Region2 { outer: rect_loop(x0, 0.0, x1, 100.0), holes: Vec::new() };
        let panels = (0..17).map(|i| 12.0 * i as f64).map(|x| piece(x, x + 10.0));
        let zones = (0..16).map(|i| 12.0 * i as f64).map(|x| piece(x + 10.0, x + 12.0));
        let pieces: Vec<Region2> = panels.chain(zones).collect();
        let mut flat = Vec::new();
        let ran = crate::eval::cost_tests::counted(|| flat = planar_union(Regions::unknown(pieces.clone()), &mut FlatWork::new()).unwrap().geometry);
        assert_eq!(ran.flat_booleans, 2);
        let [flat] = &flat[..] else { panic!("one flat: {flat:?}") };
        assert_eq!((flat.outer.segs.len(), flat.holes.len()), (4, 0), "{flat:?}");
        assert!((flat.outer.signed_area().abs() - 202.0 * 100.0).abs() < 1e-9);
        // Joined by booleans alone, the same flat.
        let all = pieces[1..].iter().fold(pieces[..1].to_vec(), |sum, p| {
            planar_boolean(&sum, std::slice::from_ref(p), BoolOp::Union, &[], &[], &mut FlatWork::new()).unwrap().geometry
        });
        assert_eq!(all.len(), 1);
        assert!((all[0].outer.signed_area() - flat.outer.signed_area()).abs() < 1e-9);
        // Two that touch are not apart, nor are two nearer than the sew joins points.
        assert!(!apart(&[piece(0.0, 10.0)], &[piece(10.0, 12.0)]));
        assert!(!apart(&[piece(0.0, 10.0)], &[piece(10.0 + 0.5 * CLEAR, 12.0)]));
        assert!(apart(&[piece(0.0, 10.0)], &[piece(10.0 + 3.0 * CLEAR, 12.0)]));
    }

    /// Two patches apart are two places, the larger first; a third that meets both makes them one,
    /// said by the largest. Patches that only touch along an edge meet.
    #[test]
    fn patches_that_meet_are_one_place_said_by_the_largest() {
        let patch = |x0: f64, x1: f64, panel: usize| (Aabb2 { min: Vec2::new(x0, 0.0), max: Vec2::new(x1, 2.0) }, 2.0 * (x1 - x0), panel);
        let (small, large, between) = (patch(0.0, 3.0, 7), patch(4.0, 10.0, 8), patch(3.0, 4.0, 9));
        assert_eq!(places(vec![small, large]), vec![(Vec2::new(7.0, 1.0), 8), (Vec2::new(1.5, 1.0), 7)]);
        assert_eq!(places(vec![between, small, large]), vec![(Vec2::new(7.0, 1.0), 8)]);
        let apart = patch(20.0, 21.0, 5);
        assert_eq!(places(vec![apart, between, small, large]), vec![(Vec2::new(7.0, 1.0), 8), (Vec2::new(20.5, 1.0), 5)]);
        assert!(places(Vec::new()).is_empty());
    }

    #[test]
    fn exhausted_boundary_history_keeps_the_same_boolean_geometry() {
        let a = Region2 { outer: rect_loop(0.0, 0.0, 20.0, 10.0), holes: Vec::new() };
        let b = Region2 { outer: rect_loop(5.0, -5.0, 15.0, 15.0), holes: Vec::new() };
        let edge = ConvertedEdge { edge: 0, faces: [0, 1] };
        let origins = RegionOrigins { outer: vec![Some(vec![edge]); 4], holes: Vec::new() };
        let live = planar_boolean(
            std::slice::from_ref(&a),
            std::slice::from_ref(&b),
            BoolOp::Cut,
            std::slice::from_ref(&origins),
            &[],
            &mut FlatWork::new(),
        )
        .unwrap();
        assert!(live.origins.iter().flat_map(|r| &r.outer).any(Option::is_some));
        let mut exhausted = FlatWork::new();
        assert!(!exhausted.charge_history(None));
        let without_history = planar_boolean(&[a], &[b], BoolOp::Cut, &[origins], &[], &mut exhausted).unwrap();
        assert_eq!(without_history.geometry, live.geometry);
        assert_eq!(without_history.geometry.iter().map(Region2::area).sum::<f64>(), 100.0);
        assert!(without_history.origins.iter().flat_map(|r| r.outer.iter().chain(r.holes.iter().flatten())).all(Option::is_none));
        assert!(exhausted.charge(1).is_ok(), "optional history never spends the geometry budget");
    }

    fn ref_holds_clear(region: &Region2, cut: &Region2) -> bool {
        let Some(start) = cut.outer.segs.first().map(Seg2::start) else { return false };
        if !cut.holes.is_empty() || !region_holds(region, start) {
            return false;
        }
        let sag: f64 = 1e-4;
        let ring = cut.outer.polyline(sag);
        let reach = loop_box(&cut.outer);
        let near = |b: &Aabb2| b.min.x <= reach.max.x && reach.min.x <= b.max.x && b.min.y <= reach.max.y && reach.min.y <= b.max.y;
        let gap = |a: &Ring<Vec2>, b: &Ring<Vec2>| {
            a.iter().map(|p| b.edges().map(|(q0, q1)| segment_distance(*p, *q0, *q1)).fold(f64::INFINITY, f64::min)).fold(f64::INFINITY, f64::min)
        };
        std::iter::once(&region.outer).chain(&region.holes).all(|l| {
            let other = l.polyline(sag);
            !near(&crate::sheet_surface_cuts::loop_box(l))
                || (l.segs.first().is_none_or(|s| !holds(&cut.outer, s.start()))
                    && crossings(&cut.outer.segs, &l.segs).is_empty()
                    && gap(&ring, &other).min(gap(&other, &ring)) > 2.0 * sag + CLEAR)
        })
    }

    fn ref_holes_apart(region: &Region2) -> Vec<bool> {
        let loops: Vec<(&Loop2, Aabb2)> = std::iter::once(&region.outer).chain(&region.holes).map(|l| (l, loop_box(l))).collect();
        loops.iter().enumerate().skip(1).map(|(k, h)| loops.iter().enumerate().all(|(j, l)| j == k || loops_apart(*h, *l))).collect()
    }

    fn ref_put_back(mut out: Vec<Region2>, carried: Vec<Loop2>) -> Result<Vec<Region2>> {
        for h in carried {
            let Some(at) = h.segs.first().map(Seg2::start) else { continue };
            let r = out
                .iter_mut()
                .find(|r| holds(&r.outer, at) && !r.holes.iter().any(|k| holds(k, at)))
                .ok_or_else(|| DocError::Invalid("a cut-out of the flat lost its piece".into()))?;
            r.holes.push(h);
        }
        Ok(out)
    }

    #[test]
    fn holds_clear_matches_reference_across_many_holes_and_near_boundaries() {
        let mut holes = Vec::with_capacity(144);
        for row in 0..12 {
            for col in 0..12 {
                let c = Vec2::new(15.0 + col as f64 * 15.0, 15.0 + row as f64 * 15.0);
                holes.push(Loop2::circle(c, 3.0).reversed());
            }
        }
        let region = Region2 { outer: rect_loop(0.0, 0.0, 200.0, 200.0), holes };

        // Well-separated circle and polygon in an open slot between grid holes.
        let clear_circle = Region2 { outer: Loop2::circle(Vec2::new(22.5, 22.5), 2.5), holes: Vec::new() };
        let clear_rect = Region2 { outer: rect_loop(20.0, 20.0, 25.0, 25.0), holes: Vec::new() };
        assert!(holds_clear(&region, &clear_circle));
        assert_eq!(holds_clear(&region, &clear_circle), ref_holds_clear(&region, &clear_circle));
        assert!(holds_clear(&region, &clear_rect));
        assert_eq!(holds_clear(&region, &clear_rect), ref_holds_clear(&region, &clear_rect));

        // Near-boundary circles against both the outer edge (x = 0) and an existing hole at (15, 15), r = 3.
        for gap in [0.5 * CLEAR, 2.0 * CLEAR, 1.5e-4, 2.0e-4 + CLEAR, 2.5e-4, 3.5e-4, 5.0e-4, 1.0e-3] {
            let near_outer = Region2 { outer: Loop2::circle(Vec2::new(2.0 + gap, 7.5), 2.0), holes: Vec::new() };
            assert_eq!(holds_clear(&region, &near_outer), ref_holds_clear(&region, &near_outer), "outer gap={gap:e}");
            let near_hole = Region2 { outer: Loop2::circle(Vec2::new(15.0 + 3.0 + 2.0 + gap, 15.0), 2.0), holes: Vec::new() };
            assert_eq!(holds_clear(&region, &near_hole), ref_holds_clear(&region, &near_hole), "hole gap={gap:e}");
        }

        // Crossing, enclosing an existing hole, outside, inside an existing hole, and non-arc cubic loop.
        let crossing = Region2 { outer: Loop2::circle(Vec2::new(15.0, 15.0), 3.0), holes: Vec::new() };
        let enclosing = Region2 { outer: Loop2::circle(Vec2::new(15.0, 15.0), 4.5), holes: Vec::new() };
        let outside = Region2 { outer: Loop2::circle(Vec2::new(250.0, 100.0), 2.0), holes: Vec::new() };
        let inside_hole = Region2 { outer: Loop2::circle(Vec2::new(15.0, 15.0), 1.0), holes: Vec::new() };
        let cubic = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Cubic { p0: Vec2::new(20.0, 20.0), p1: Vec2::new(21.0, 24.0), p2: Vec2::new(24.0, 24.0), p3: Vec2::new(25.0, 20.0) },
                    Seg2::Line { a: Vec2::new(25.0, 20.0), b: Vec2::new(20.0, 20.0) },
                ],
            },
            holes: Vec::new(),
        };
        for (name, cut) in [("crossing", crossing), ("enclosing", enclosing), ("outside", outside), ("inside_hole", inside_hole), ("cubic", cubic)] {
            assert_eq!(holds_clear(&region, &cut), ref_holds_clear(&region, &cut), "{name}");
        }
    }

    #[test]
    fn holes_apart_and_put_back_match_reference_for_many_holes() {
        let mut holes = Vec::with_capacity(155);
        for row in 0..10 {
            for col in 0..15 {
                let c = Vec2::new(15.0 + col as f64 * 15.0, 15.0 + row as f64 * 20.0);
                holes.push(Loop2::circle(c, 3.0).reversed());
            }
        }
        // Pair of touching holes (distance 0), hole grazing outer edge within CLEAR, and a clear hole
        // sharing the same x-column as others.
        holes.push(Loop2::circle(Vec2::new(240.0, 50.0), 3.0).reversed());
        holes.push(Loop2::circle(Vec2::new(240.0, 56.0), 3.0).reversed());
        holes.push(Loop2::circle(Vec2::new(3.0 + 0.5 * CLEAR, 100.0), 3.0).reversed());
        holes.push(Loop2::circle(Vec2::new(240.0, 150.0), 3.0).reversed());

        let region = Region2 { outer: rect_loop(0.0, 0.0, 260.0, 220.0), holes };
        let got = holes_apart(&region);
        let expected = ref_holes_apart(&region);
        assert_eq!(got, expected);
        assert!(got[..150].iter().all(|&ok| ok));
        assert!(!got[150] && !got[151], "touching holes must not be apart");
        assert!(!got[152], "hole within CLEAR of outer edge must not be apart");
        assert!(got[153], "disjoint hole in same x-column must remain apart");

        // Carry 120 holes back into two disjoint regions (one already containing a pre-existing hole).
        let base = vec![
            Region2 { outer: rect_loop(0.0, 0.0, 120.0, 120.0), holes: vec![Loop2::circle(Vec2::new(10.0, 10.0), 2.0).reversed()] },
            Region2 { outer: rect_loop(200.0, 0.0, 320.0, 120.0), holes: Vec::new() },
        ];
        let mut carried = Vec::with_capacity(120);
        for row in 0..6 {
            for col in 0..10 {
                carried.push(Loop2::circle(Vec2::new(20.0 + col as f64 * 10.0, 20.0 + row as f64 * 16.0), 2.0).reversed());
                carried.push(Loop2::circle(Vec2::new(210.0 + col as f64 * 10.0, 20.0 + row as f64 * 16.0), 2.0).reversed());
            }
        }
        let carried_with_origins = |holes: Vec<Loop2>| {
            holes
                .into_iter()
                .map(|h| {
                    let tags = vec![None; h.segs.len()];
                    (h, tags)
                })
                .collect()
        };
        let placed = put_back(Regions::unknown(base.clone()), carried_with_origins(carried.clone()), &mut FlatWork::new()).unwrap().geometry;
        let expected_placed = ref_put_back(base.clone(), carried).unwrap();
        assert_eq!(placed, expected_placed);
        assert_eq!(placed[0].holes.len(), 61);
        assert_eq!(placed[1].holes.len(), 60);

        // A hole inside an existing hole or outside all regions must fail identically to reference.
        assert!(
            put_back(
                Regions::unknown(base.clone()),
                carried_with_origins(vec![Loop2::circle(Vec2::new(10.0, 10.0), 0.5).reversed()]),
                &mut FlatWork::new()
            )
            .is_err()
        );
        assert!(
            put_back(Regions::unknown(base), carried_with_origins(vec![Loop2::circle(Vec2::new(160.0, 60.0), 2.0).reversed()]), &mut FlatWork::new())
                .is_err()
        );
    }

    #[test]
    fn trimming_a_previously_merged_boundary_does_not_copy_all_ancestors() {
        let region = |x0, x1| Region2 { outer: rect_loop(x0, 0.0, x1, 10.0), holes: Vec::new() };
        let origins = |base: usize| RegionOrigins {
            outer: (0..4).map(|k| Some(vec![ConvertedEdge { edge: base + k, faces: [base + k, base + k + 1] }])).collect(),
            holes: Vec::new(),
        };
        let first = origins(0);
        let second = origins(4);
        let whole = planar_boolean(
            &[region(0.0, 10.0)],
            &[region(10.0, 20.0)],
            BoolOp::Union,
            std::slice::from_ref(&first),
            std::slice::from_ref(&second),
            &mut FlatWork::new(),
        )
        .unwrap();
        assert_eq!(whole.geometry.len(), 1);
        assert_eq!(whole.origins.len(), 1);
        let bottom = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) };
        let at = whole.geometry[0].outer.segs.iter().position(|s| *s == bottom).expect("the real union must merge the two bottom edges");
        let parents = Some(vec![first.outer[0].as_ref().unwrap()[0], second.outer[0].as_ref().unwrap()[0]]);
        assert_eq!(whole.origins[0].outer[at], parents, "the setup must produce actual mixed parents before the second boolean");

        let unchanged = planar_boolean(&whole.geometry, &[], BoolOp::Union, &whole.origins, &[], &mut FlatWork::new()).unwrap();
        assert_eq!(unchanged.geometry, whole.geometry);
        assert_eq!(unchanged.origins, whole.origins, "an unchanged whole mixed boundary retains both known parents");

        // The tool stays outside y=0 and y=10, so it contributes neither bottom nor top.
        let tool = Region2 { outer: rect_loop(-1.0, -1.0, 5.0, 11.0), holes: Vec::new() };
        let shortened = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(5.0, 0.0) };
        let singleton = planar_boolean(
            &[region(0.0, 20.0)],
            std::slice::from_ref(&tool),
            BoolOp::Intersect,
            std::slice::from_ref(&first),
            &[],
            &mut FlatWork::new(),
        )
        .unwrap();
        assert_eq!(singleton.geometry.len(), 1);
        let single_at = singleton.geometry[0].outer.segs.iter().position(|s| *s == shortened).expect("the singleton control retains x=0..5");
        assert_eq!(singleton.origins[0].outer[single_at], first.outer[0], "trimming one known parent preserves that parent");
        assert_eq!(singleton.geometry[0].area(), 50.0);

        let trimmed = planar_boolean(&whole.geometry, &[tool], BoolOp::Intersect, &whole.origins, &[], &mut FlatWork::new()).unwrap();
        assert_eq!(trimmed.geometry, singleton.geometry, "ancestral metadata does not change the boolean geometry");
        let trimmed_at = trimmed.geometry[0].outer.segs.iter().position(|s| *s == shortened).expect("the mixed control retains the same x=0..5 edge");
        // Only the left rectangle contributes to x=0..5. Without an input-extent certificate,
        // the old full mixed set cannot be certified for this strict subpiece.
        assert_eq!(trimmed.origins[0].outer[trimmed_at], None);
    }
    #[test]
    fn carried_hole_sources_keep_their_actual_geometry_index_after_unknown_history() {
        let region = Region2 {
            outer: rect_loop(0.0, 0.0, 20.0, 10.0),
            holes: vec![rect_loop(1.0, 2.0, 3.0, 4.0).reversed(), rect_loop(5.0, 2.0, 7.0, 4.0).reversed()],
        };
        let carried = rect_loop(11.0, 2.0, 13.0, 4.0).reversed();
        let tag = |edge| Some(vec![ConvertedEdge { edge, faces: [0, edge + 1] }]);
        let first = (4..8).map(tag).collect::<Vec<_>>();
        let second = (8..12).map(tag).collect::<Vec<_>>();
        let added = (12..16).map(tag).collect::<Vec<_>>();
        for holes in [Vec::new(), vec![first.clone()], vec![first.clone(), second.clone()]] {
            let before = holes.clone();
            let out = Regions { geometry: vec![region.clone()], origins: vec![RegionOrigins { outer: Vec::new(), holes }] };
            let result = put_back(out, vec![(carried.clone(), added.clone())], &mut FlatWork::new()).unwrap();
            assert_eq!(result.geometry[0].holes, vec![region.holes[0].clone(), region.holes[1].clone(), carried.clone()]);
            assert_eq!(result.origins[0].holes.len(), 3);
            assert_eq!(result.origins[0].holes[0], before.first().cloned().unwrap_or_default());
            assert_eq!(result.origins[0].holes[1], before.get(1).cloned().unwrap_or_default());
            assert_eq!(result.origins[0].holes[2], added);
        }
        let out = Regions { geometry: vec![region], origins: vec![RegionOrigins::default()] };
        let mut spent = FlatWork::new();
        assert!(!spent.charge_history(None));
        let result = put_back(out, vec![(carried, added)], &mut spent).unwrap();
        assert_eq!(result.geometry[0].holes.len(), 3);
        assert_eq!(result.origins[0], RegionOrigins::default(), "a declined padding charge cannot misassign a known hole");
    }
}

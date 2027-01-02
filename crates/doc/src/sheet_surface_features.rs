//! Sheet metal features on a sheet made from surfaces (#6748): each changes the sheet's panels and
//! joints, and the body is built again from them. An edge flange is a new panel bent from a free
//! edge of the sheet; a hem, a new panel turned back over the sheet by half a turn; a fold, a flat
//! panel cut in two along a line and bent there, its bend zone taken from the panel's own
//! material so that the flat stays as drawn. Where two
//! flanges meet at a corner of the panel they stand on, their surfaces meet along a line, and a
//! rip parts them there: the corner is the sheet's like any other, its bends ending with the
//! corner's relief. An edge split into stretches (an edge flange's segments) bends each stretch
//! at its own angle and height, to its own side: the stretches' bends butt where they meet. A
//! flange on a hole's edge (an internal flange, or tongue) is laid out in the hole, narrower than
//! the edge by the rule's relief width at each corner of the hole, where its bend reliefs lie
//! inside the hole and leave the hole's sides as drawn (a hem there likewise). With no relief width
//! the flange takes the edge's whole width, and the blank is cut with no width along its sides. One
//! whose flat does not lie clear in the hole is refused when the sheet is built (see
//! `sheet_surface::refuse_overlaps`).
//!
//! Not built yet: flanges on a curved edge or a roll's edge.

use cad_geom::det::DetMath;

pub(crate) use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_feature_sheet_metal::Cut;
use solidcraft_feature_sheet_metal::set_back_past_to_line;
use solidcraft_feature_sheet_metal::{
    Anchor, Bend, Datum, Development, Joint, JointKind, Lap, Panel, Relief, Rigid3, Rip, Sheet, Surface, Tail, ZoneEnds, develop,
};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::BoolOp;

use crate::sheet::{HeightFrom, WHOLE_EDGE};
use crate::sheet_surface::{ROUNDED_SIZE, RegionOrigins, charge_sources, compose_regions, entry, split_sources, union_sources};
use crate::sheet_surface_convert::{PanelMade, SheetPart};
use crate::{DocError, FoldSide, Result, SurfaceSheet};

// Observe only metadata storage/work. Failure keeps the same geometry-only call.
// Copy optional reference metadata only after reserving its observer storage/work.
fn copied_origins(source: &RegionOrigins, work: &mut crate::sheet::FlatWork) -> RegionOrigins {
    let cost = source
        .holes
        .len()
        .checked_mul(std::mem::size_of::<Vec<Option<Vec<crate::sheet_surface::ConvertedEdge>>>>())
        .and_then(|n| n.checked_add(std::mem::size_of::<RegionOrigins>()));
    if work.charge_history(cost) && charge_sources(work, source.outer.iter().chain(source.holes.iter().flatten()), 1, false) {
        source.clone()
    } else {
        RegionOrigins::default()
    }
}

fn trace_tail(region: &Region2, work: &mut crate::sheet::FlatWork) -> bool {
    work.charge_history(
        region
            .outer
            .segs
            .len()
            .checked_add(2)
            .and_then(|n| n.checked_mul(std::mem::size_of::<Option<[Option<solidcraft_feature_sheet_metal::CornerTailParent>; 3]>>()))
            .and_then(|n| n.checked_mul(3)),
    )
}

fn tail_origins(
    outer: &[Option<[Option<solidcraft_feature_sheet_metal::CornerTailParent>; 3]>],
    input: RegionOrigins,
    work: &mut crate::sheet::FlatWork,
) -> RegionOrigins {
    let parents = outer.iter().flatten().flat_map(|ps| ps.iter().flatten()).filter_map(|p| input.outer.get(p.segment));
    if !work.charge_history(outer.len().checked_mul(std::mem::size_of::<Option<Vec<crate::sheet_surface::ConvertedEdge>>>()))
        || !charge_sources(work, parents, 1, false)
    {
        return RegionOrigins { outer: Vec::new(), holes: input.holes };
    }
    let result = outer
        .iter()
        .map(|parents| {
            let parents = parents.as_ref()?;
            let tags: Vec<_> = parents
                .iter()
                .flatten()
                .map(|p| {
                    let tag = input.outer.get(p.segment)?;
                    if p.whole { tag.clone() } else { split_sources(tag) }
                })
                .collect();
            union_sources(tags.iter(), work)
        })
        .collect();
    RegionOrigins { outer: result, holes: input.holes }
}

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(DocError::Invalid(msg.into()))
}

fn corner_tail_message(reason: solidcraft_feature_sheet_metal::CornerTailRefusal) -> &'static str {
    use solidcraft_feature_sheet_metal::CornerTailRefusal::*;
    match reason {
        NoLength => "the corner has no length",
        AlongBend => "the corner side runs along its bend",
        AmbiguousTrim => "the corner's previous side trim is ambiguous",
        MissingContour => "the corner has no contour",
        ModifiedTrim => "the corner's previous side trim was modified",
        CurvedEdgePastTrim => "the edge past the corner's previous trim is not straight",
        ParallelEdgePastTrim => "the edge past the corner runs along its side",
        ShortTrim => "the corner's previous side trim no longer reaches past the other flange",
        ModifiedSide => "the corner's taller side was modified; its trim cannot be changed",
        AmbiguousSide => "the corner's taller side is ambiguous",
        CannotSetBack => "the edge past the corner's taller side is not straight",
    }
}

fn panel_overlap(first: &[solidcraft_kernel::Body], second: &[solidcraft_kernel::Body]) -> Result<f64> {
    let mut volume = 0.0;
    for left in first {
        for right in second {
            if let Some(common) = solidcraft_kernel::boolean(left, right, BoolOp::Intersect)? {
                volume += common
                    .volume_at(1e-8)
                    .filter(|value| value.is_finite())
                    .ok_or_else(|| DocError::Invalid("could not measure the corner's overlap with another panel".into()))?
                    .abs();
            }
        }
    }
    Ok(volume)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SheetPanelPart {
    Feature(crate::FeatureId),
    Name(String),
}

/// A central edge name, `<face>|<face>`, retained exactly as the naming engine gave it.
/// Feature-id tokens follow feature copies; this type never assigns names to sheet parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetEdgeName {
    parts: Vec<SheetPanelPart>,
}

impl SheetEdgeName {
    /// Reads a central edge name. Old sheet-only rim names must be reselected.
    pub fn parse(text: &str) -> Result<Self> {
        if !text.contains('|') || text.split('|').any(|face| face.trim().is_empty()) {
            return err("reselect the corner: its source must be a central edge name, <face>|<face>");
        }
        let mut parts = Vec::new();
        let mut start = 0;
        for (index, _) in text.match_indices('F') {
            if text.get(..index).and_then(|prefix| prefix.chars().next_back()).is_some_and(|ch| ch.is_alphanumeric() || ch == '_') {
                continue;
            }
            let Some(tail) = text.get(index + 1..) else { continue };
            let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 || !matches!(tail.as_bytes().get(digits), Some(b':' | b'.')) {
                continue;
            }
            let Some(number) = tail.get(..digits) else { continue };
            let id = crate::FeatureId(number.parse().map_err(|_| DocError::Invalid("feature ID is too large".into()))?);
            if let Some(literal) = text.get(start..index).filter(|literal| !literal.is_empty()) {
                parts.push(SheetPanelPart::Name(literal.to_owned()));
            }
            parts.push(SheetPanelPart::Feature(id));
            start = index + 1 + digits;
        }
        if let Some(literal) = text.get(start..).filter(|literal| !literal.is_empty()) {
            parts.push(SheetPanelPart::Name(literal.to_owned()));
        }
        Ok(Self { parts })
    }
}

impl std::fmt::Display for SheetEdgeName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for part in &self.parts {
            match part {
                SheetPanelPart::Feature(id) => write!(formatter, "F{}", id.0)?,
                SheetPanelPart::Name(literal) => formatter.write_str(literal)?,
            }
        }
        Ok(())
    }
}

impl serde::Serialize for SheetEdgeName {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> serde::Deserialize<'de> for SheetEdgeName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let text = <String as serde::Deserialize<'de>>::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

impl crate::walk::Walk for SheetEdgeName {
    fn walk_refs<'a>(&'a self, visit: &mut dyn FnMut(crate::walk::RefItem<'a>)) {
        for part in &self.parts {
            if let SheetPanelPart::Feature(id) = part {
                visit(crate::walk::Ref::Feature(id));
            }
        }
    }

    fn walk_refs_mut<'a>(&'a mut self, visit: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {
        for part in &mut self.parts {
            if let SheetPanelPart::Feature(id) = part {
                visit(crate::walk::Ref::Feature(id));
            }
        }
    }
}

/// How the two flange panels meet at a corner joint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CornerJoinKind {
    /// A rip, shown as Rip: the two panels end the same distance back from the corner's diagonal,
    /// each cut square to its own face, with the gap between them. Neither covers the other, and
    /// no edge is beveled.
    #[default]
    Butt,
    /// One panel covers part of the other panel's thickness.
    PartialOverlap,
    /// One panel covers the other panel's whole thickness.
    FullOverlap,
}

/// A corner join's saved source-edge identities and length expressions. Model joint indices
/// are resolved for each build, never stored here. The covering source is first in the pair.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CornerJoinParams {
    /// The source edge of the bend whose flange covers the other flange.
    pub covering: SheetEdgeName,
    /// The source edge of the other bend.
    pub covered: SheetEdgeName,
    /// How the corner meets; omitted or null values are Butt, the rip.
    #[serde(default, deserialize_with = "corner_kind_or_default")]
    pub kind: CornerJoinKind,
    /// The partial overlap length. Full overlap follows the sheet's thickness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlap: Option<crate::Expr>,
    /// An explicit gap, or the sheet rule's gap when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<crate::Expr>,
}

impl crate::walk::Walk for CornerJoinParams {
    fn walk_exprs<'a>(&'a self, visit: &mut dyn FnMut(crate::walk::ExprItem<'a>)) {
        let overlap = if self.kind == CornerJoinKind::PartialOverlap { self.overlap.as_ref() } else { None };
        for (label, expr) in [("Overlap", overlap), ("Corner Gap", self.gap.as_ref())] {
            if let Some(expr) = expr {
                visit((label, expr, crate::walk::Kind::Length, crate::walk::ExprRole::Input));
            }
        }
    }

    fn walk_exprs_mut<'a>(&'a mut self, visit: &mut dyn FnMut(crate::walk::ExprItemMut<'a>)) {
        let overlap = if self.kind == CornerJoinKind::PartialOverlap { self.overlap.as_mut() } else { None };
        for (label, expr) in [("Overlap", overlap), ("Corner Gap", self.gap.as_mut())] {
            if let Some(expr) = expr {
                visit((label, expr, crate::walk::Kind::Length, crate::walk::ExprRole::Input));
            }
        }
    }

    fn walk_refs<'a>(&'a self, visit: &mut dyn FnMut(crate::walk::RefItem<'a>)) {
        crate::walk::Walk::walk_refs(&self.covering, visit);
        crate::walk::Walk::walk_refs(&self.covered, visit);
    }

    fn walk_refs_mut<'a>(&'a mut self, visit: &mut dyn FnMut(crate::walk::RefItemMut<'a>)) {
        crate::walk::Walk::walk_refs_mut(&mut self.covering, visit);
        crate::walk::Walk::walk_refs_mut(&mut self.covered, visit);
    }
}

fn corner_kind_or_default<'de, D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<CornerJoinKind, D::Error> {
    let kind = <Option<CornerJoinKind> as serde::Deserialize<'de>>::deserialize(deserializer)?;
    Ok(kind.unwrap_or_default())
}

impl CornerJoinParams {
    /// Resolves the two source edges through the current build's edge-to-bend mapping.
    /// Central edge names, not kernel indices or saved points, identify the bends.
    /// The first joint is the covering bend.
    pub fn joint_pair(&self, mut resolve: impl FnMut(&SheetEdgeName) -> Result<usize>) -> Result<[usize; 2]> {
        let joints = [resolve(&self.covering)?, resolve(&self.covered)?];
        if joints.first() == joints.get(1) {
            return err("the two source edges resolve to the same bend joint");
        }
        Ok(joints)
    }

    /// Applies the saved sources and lengths using the current build's identity and expression
    /// resolvers. `length` evaluates a length expression in millimetres. A failed source or
    /// expression leaves the surface sheet unchanged; only Partial Overlap evaluates overlap.
    pub fn apply(
        &self,
        sheet: &mut SurfaceSheet,
        resolve: impl FnMut(&SheetEdgeName) -> Result<usize>,
        mut length: impl FnMut(&crate::Expr) -> Result<f64>,
    ) -> Result<()> {
        let joints = self.joint_pair(resolve)?;
        let gap = self.gap.as_ref().map(&mut length).transpose()?;
        let overlap = if self.kind == CornerJoinKind::PartialOverlap { self.overlap.as_ref().map(&mut length).transpose()? } else { None };
        let [covering, _] = joints;
        sheet.set_corner_join(joints, covering, self.kind, overlap, gap)
    }
}

/// A free edge of the sheet, where a pick found it: the panel, the edge's ends in the panel's
/// chart (its material on the left running from `a` to `b`), and whether the pick was on the
/// sheet's other face (the one `thickness` into the material).
#[derive(Clone, Copy, Debug)]
pub struct FreeEdge {
    pub panel: usize,
    pub a: Vec2,
    pub b: Vec2,
    pub far_face: bool,
}

impl FreeEdge {
    /// Whether `other` is this very edge of the sheet, whichever of its two faces each was picked
    /// on. Two stretches a notch parts lie along one line and are two edges.
    pub(crate) fn is_same_edge(&self, other: &FreeEdge) -> bool {
        self.panel == other.panel && self.a.dist(other.a) <= AT_CORNER && self.b.dist(other.b) <= AT_CORNER
    }
}

/// A straight free edge to bend from: its ends and its way along it.
fn straight(e: &FreeEdge) -> Result<(Vec2, Vec2, Vec2)> {
    let d = (e.b - e.a).normalized().ok_or_else(|| DocError::Invalid("the edge has no length".into()))?;
    Ok((e.a, e.b, d))
}

/// Whether the segment `a`–`b` lies along the segment `c`–`d` for a positive length (not only at
/// an end): the seam where the two halves of a doubled sheet meet.
fn segments_share_span(a: Vec3, b: Vec3, c: Vec3, d: Vec3, tol: f64) -> bool {
    let span = b - a;
    let len = a.dist(b);
    if len <= tol {
        return false;
    }
    let off = |q: Vec3| cad_geom::vec_geom::line_point_distance(a, span, q);
    if off(c) > tol || off(d) > tol {
        return false;
    }
    let along = |q: Vec3| cad_geom::lean_geom::line_param(a, span, q) / len;
    let (t0, t1) = (along(c), along(d));
    t0.max(t1).min(len) - t0.min(t1).max(0.0) > tol
}

/// How far (mm) an edge's end may lie from a corner of its panel's outline or holes and still be
/// that corner: the same point, to the chart's rounding.
const AT_CORNER: f64 = 1e-9;

/// A bend beside an edge, as [`SurfaceSheet::bends_beside`] has it.
type BendBeside = (f64, ((f64, f64), (bool, bool)), f64, (bool, bool));

/// How far (mm) a bend's ends, worked out from its joint, may lie off the edge it stands on.
const ON_EDGE: f64 = 1e-6;

/// How near an end of a bend's sharp the outline of its panel turns for the edge there to be the
/// end of the bend's strip (mm): a set-back this small leaves no step the outline keeps.
const AT_SET_BACK: f64 = 1e-4;

/// The hole of `region` the straight edge from `a` to `b` runs along, if it is a hole's edge: a
/// flange there is an internal flange, or tongue, its flat lying in the hole.
fn edge_hole(region: &Region2, a: Vec2, b: Vec2) -> Option<&Loop2> {
    let on = |l: &&Loop2| l.segs.iter().any(|s| matches!(*s, Seg2::Line { a: x, b: y } if x.dist(a) <= AT_CORNER && y.dist(b) <= AT_CORNER));
    region.holes.iter().find(on)
}

/// The loop of `region` the straight edge from `a` to `b` belongs to: the hole it runs along (see
/// [`edge_hole`]), else the outline. The edges beside it, which its flange's sides and ends
/// follow, are that loop's.
fn edge_loop(region: &Region2, a: Vec2, b: Vec2) -> &Loop2 {
    edge_hole(region, a, b).unwrap_or(&region.outer)
}

/// Which way the outline of `region` runs past the rounded corner at each end of `e`, one of its
/// edges: see [`cad_geom::loop_corner::past_rounds`].
fn past_rounds(region: &Region2, e: &FreeEdge) -> [Option<bool>; 2] {
    cad_geom::loop_corner::past_rounds(&edge_loop(region, e.a, e.b).segs, e.a, e.b, AT_CORNER)
}

/// A turn sharper than this (its sine) between two edges of an outline is a corner. The outline is
/// the sheet's own curves, not chords of them, so edges that meet smoothly (a line running on into
/// an arc, an arc into another) turn only by round-off: any turn above it, however small, is a
/// corner.
const CORNER_TURN: f64 = 1e-6;

/// Where two edges of an outline meet at a corner, read from the edges' own tangents.
fn outline_corners(outline: &Loop2) -> Vec<Vec2> {
    let segs = &outline.segs;
    let mut corners = Vec::new();
    for (i, next) in segs.iter().enumerate() {
        let Some(prev) = segs.get((i + segs.len() - 1) % segs.len()) else { continue };
        let (t0, t1) = (prev.end_tangent(), next.start_tangent());
        if t0.cross(t1).abs() > CORNER_TURN || t0.dot(t1) < 0.0 {
            corners.push(next.start());
        }
    }
    corners
}

/// The corners of the convex hull of `pts`, as indices into it, in increasing order: round a
/// counter-clockwise loop they come in its own order. A point on a hull edge is not a corner.
fn hull_corners(pts: &[Vec2]) -> Vec<usize> {
    let at = |i: usize| pts.get(i).copied().unwrap_or_default();
    let mut order: Vec<usize> = (0..pts.len()).collect();
    order.sort_by(|&i, &j| at(i).x.total_cmp(&at(j).x).then(at(i).y.total_cmp(&at(j).y)));
    let mut hull: Vec<usize> = Vec::with_capacity(order.len() + 1);
    let turns_left = |hull: &[usize], i: usize| match hull {
        [.., o, a] => (at(*a) - at(*o)).cross(at(i) - at(*o)) > 0.0,
        _ => true,
    };
    // The lower hull left to right, then the upper one back.
    for &i in &order {
        while hull.len() >= 2 && !turns_left(&hull, i) {
            hull.pop();
        }
        hull.push(i);
    }
    let lower = hull.len() + 1;
    for &i in order.iter().rev().skip(1) {
        while hull.len() >= lower && !turns_left(&hull, i) {
            hull.pop();
        }
        hull.push(i);
    }
    hull.pop();
    hull.sort_unstable();
    hull.dedup();
    hull
}

/// The notches of `outline` that reach into the zone between the lines at `s0` and `s0 + ba`
/// along `n`: each a stretch of the outline that leaves the edge of its convex hull and comes back
/// to it, closed by the straight line across its mouth. The outline with those lines in place of
/// its notches, and the notches as counter-clockwise loops, every curve as drawn. `None` when no
/// notch reaches the zone, or a curve of one bulges out past its mouth.
fn notches_across(outline: &Loop2, origins: RegionOrigins, n: Vec2, s0: f64, ba: f64) -> Option<(Loop2, RegionOrigins, Vec<Loop2>)> {
    const ON_LINE: f64 = 1e-6;
    let m = outline.segs.len();
    if !(3..=100_000).contains(&m) || !s0.is_finite() || !(ba > 0.0) {
        return None;
    }
    let mut origins = origins;
    let mut history_work = crate::sheet::FlatWork::new();
    let observe = origins.outer.len() == m && charge_sources(&mut history_work, origins.outer.iter(), 2, false);
    if !observe {
        origins.outer.clear();
    }
    if !outline.is_ccw() {
        origins.outer.reverse();
    }
    let outline = outline.ccw();
    let corners = hull_corners(&outline.segs.iter().map(Seg2::start).collect::<Vec<_>>());
    // Round the outline from a corner of the hull, so that no notch runs past the loop's end.
    let first = *corners.first()?;
    let segs: Vec<Seg2> = (0..m).filter_map(|k| outline.segs.get((first + k) % m).copied()).collect();
    let tags: Vec<_> = if observe { (0..m).map(|k| origins.outer.get((first + k) % m).cloned().flatten()).collect() } else { Vec::new() };
    let mut closed_tags = Vec::new();
    let mut ends: Vec<usize> = corners.iter().map(|&c| c - first).collect();
    ends.push(m);
    let in_zone = |seg: &Seg2| {
        let (lo, hi) = crate::sheet_surface_cuts::extremes(seg, &[n])
            .into_iter()
            .map(|q| q.dot(n))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
        hi > s0 + ON_LINE && lo < s0 + ba - ON_LINE
    };
    let (mut closed, mut notches) = (Vec::with_capacity(m), Vec::new());
    for pair in ends.windows(2) {
        let &[i, j] = pair else { continue };
        let (Some(p), Some(q)) = (segs.get(i).map(Seg2::start), segs.get(j % m).map(Seg2::start)) else { return None };
        let stretch = segs.get(i..j)?;
        let Some(along) = (q - p).normalized() else {
            closed.extend_from_slice(stretch);
            if observe {
                closed_tags.extend((i..j).map(|k| tags.get(k).cloned().flatten()));
            }
            continue;
        };
        // How far inside the hull's edge from `p` to `q`; edges along it are the outline's own,
        // and each stretch between the points where the outline meets it is a notch.
        let inside = |v: Vec2| along.cross(v - p);
        let on_edge = |s: &Seg2| matches!(s, Seg2::Line { .. }) && inside(s.start()).abs() <= ON_LINE && inside(s.end()).abs() <= ON_LINE;
        let mut run: Vec<Seg2> = Vec::new();
        let mut run_tags = Vec::new();
        for (k, seg) in stretch.iter().enumerate() {
            run.push(*seg);
            if observe {
                run_tags.push(tags.get(i + k).cloned().flatten());
            }
            if k + 1 < stretch.len() && inside(seg.end()).abs() > ON_LINE {
                continue;
            }
            let notch = std::mem::take(&mut run);
            let notch_tags = std::mem::take(&mut run_tags);
            let (Some(mouth0), Some(mouth1)) = (notch.first().map(Seg2::start), notch.last().map(Seg2::end)) else { continue };
            if notch.iter().all(on_edge) || mouth0.dist(mouth1) <= ON_LINE || !notch.iter().any(in_zone) {
                closed.extend(notch);
                closed_tags.extend(notch_tags);
                continue;
            }
            if notch.iter().flat_map(|s| crate::sheet_surface_cuts::extremes(s, &[along.perp()])).any(|v| inside(v) < -ON_LINE) {
                return None;
            }
            closed.push(Seg2::Line { a: mouth0, b: mouth1 });
            if observe {
                closed_tags.push(None);
            }
            let mut lp = notch;
            lp.push(Seg2::Line { a: mouth1, b: mouth0 });
            let lp = Loop2 { segs: lp };
            // A notch is a gap in the material: round a counter-clockwise outline it runs clockwise.
            if lp.signed_area() >= 0.0 {
                return None;
            }
            notches.push(lp.reversed());
        }
    }
    if notches.is_empty() {
        return None;
    }
    origins.outer = closed_tags;
    Some((Loop2 { segs: closed }, origins, notches))
}

/// The area of a sheet's flat: its pieces joined as the flat pattern joins them.
fn sheet_flat_area(sheet: &SurfaceSheet) -> Option<f64> {
    let dev = sheet.develop().ok()?;
    let mut work = crate::sheet::FlatWork::new();
    let pieces = crate::sheet_surface::pieces(&dev, &[], &[], &mut work).ok()?;
    let joined = crate::sheet_surface::join_pieces(&pieces.geometry, &mut work).ok()?;
    let of = |l: &Loop2| crate::kernel::affine::loop_signed_area(l).map_or(0.0, |s| s.value.abs());
    Some(joined.iter().map(|r| of(&r.outer) - r.holes.iter().map(of).sum::<f64>()).sum())
}

impl SurfaceSheet {
    /// The free corners of a picked flat panel, for Fillet and Chamfer. A corner runs
    /// between the panel's two caps and belongs to two of its rim walls. This leaves
    /// the outline, holes, reliefs and the ends of bends alone, whichever way the
    /// panel faces. Return the exact interior pick for each edge of the placed body.
    #[cfg(feature = "solidcore")]
    pub fn panel_corner_edges(&self, body: &solidcraft_kernel::Body, face: usize) -> Option<Vec<(usize, Vec3)>> {
        if self.unfolded || self.altered_by.is_some() || self.parts.len() != body.face_count() {
            return None;
        }
        let SheetPart::Cap { panel, surface } = &self.parts.get(face)?.as_ref()?.part else { return None };
        body.planar_face(face)?;
        let topology = body.topology();
        // Converted hole walls can be named Rim too, and a turn in a hole can be
        // convex on the material side. Only the first loop of each cap is outer.
        let outer_vertices = |index| {
            topology
                .face_edge_loops(index)
                .and_then(|loops| loops.into_iter().next())
                .into_iter()
                .flatten()
                .filter_map(move |(e, _)| topology.edge_vertices(e as usize))
                .flatten()
        };
        let here: std::collections::HashSet<_> = outer_vertices(face).collect();
        let there: std::collections::HashSet<_> = self
            .parts
            .iter()
            .enumerate()
            .filter_map(|(i, part)| {
                let SheetPart::Cap { panel: other, surface: side } = &part.as_ref()?.part else { return None };
                (other == panel && side != surface).then_some(i)
            })
            .flat_map(outer_vertices)
            .collect();
        let rim = |f: u32| {
            let part = self.parts.get(f as usize).and_then(Option::as_ref);
            matches!(part.map(|p| &p.part), Some(SheetPart::Rim { panel: owner, .. }) if owner == panel)
        };
        // Exclude concave notches and smooth joins. A curved pair of faces can
        // report several convex spans on the same edge.
        let query = solidcraft_kernel::query::Query::of(body);
        let mut corners = Vec::new();
        for (edge, _) in query.sharp_convex_edges(1e-3, body.tolerance()) {
            let Some([a, b]) = topology.edge_vertices(edge) else { continue };
            if (here.contains(&a) && there.contains(&b) || here.contains(&b) && there.contains(&a))
                && topology.edge_face_pair(edge).is_some_and(|faces| faces.into_iter().all(rim))
                && query.edge_is_line(edge)
                && let Ok(Some(point)) = solidcraft_kernel::edge_middle(body, edge)
            {
                corners.push((edge, point));
            }
        }
        corners.sort_unstable_by_key(|pick| pick.0);
        corners.dedup_by_key(|pick| pick.0);
        Some(corners)
    }

    /// Resolves a central edge name against this body's build provenance.
    pub fn bend_joint_for_edge_name(&self, source: &SheetEdgeName, body: &crate::ModelBody) -> Result<usize> {
        if self.unfolded || self.altered_by.is_some() || self.parts.len() != body.body.face_count() {
            return Err(DocError::reselect(source.to_string()));
        }
        let hit = crate::name_lookup::locate_edge(body, &source.to_string(), Vec3::ZERO).map_err(|_| DocError::reselect(source.to_string()))?;
        if !hit.verified {
            return Err(DocError::reselect(source.to_string()));
        }
        self.bend_for_edge(body, hit.edge).ok_or_else(|| DocError::reselect(source.to_string()))
    }

    fn bend_for_edge(&self, body: &crate::ModelBody, edge: usize) -> Option<usize> {
        #[cfg(test)]
        corner_probe::bump(&corner_probe::EDGE_BENDS);
        let [first, second] = body.body.topology().edge_face_pair(edge)?;
        let first = &self.parts.get(first as usize)?.as_ref()?.part;
        let second = &self.parts.get(second as usize)?.as_ref()?.part;
        let part = match (first, second) {
            (SheetPart::Cap { panel, .. }, SheetPart::Bend { panel: bent, outer: false }) if panel == bent => second,
            (SheetPart::Bend { panel: bent, outer: false }, SheetPart::Cap { panel, .. }) if panel == bent => first,
            _ => return None,
        };
        self.bend_joint_for_part(part)
    }

    /// The feature whose build created an edge-flange bend, from its structured recipe.
    pub fn bend_feature(&self, joint: usize) -> Option<u64> {
        let joint = self.sheet.joints.get(joint)?;
        if !matches!(joint.kind, JointKind::Bend(_)) {
            return None;
        }
        let panel = self.sheet.panels.get(joint.b.panel)?;
        match self.recipes.iter().find(|(key, _)| key == &panel.name).map(|(_, made)| made) {
            Some(crate::sheet_surface_convert::PanelMade::Bend { feature, .. }) => Some(*feature),
            _ => None,
        }
    }

    /// The bends feature `feature` made, in the order it made them.
    pub fn feature_bends(&self, feature: u64) -> Vec<usize> {
        (0..self.sheet.joints.len()).filter(|&joint| self.bend_feature(joint) == Some(feature)).collect()
    }

    /// The point of the free edge `edge` beside `p`, on the face it was picked on, and the way the
    /// edge runs there, from its end `a` to its end `b` (both in the body's coordinates). The point
    /// is the edge's middle where `p` lies at or past an end: the edge beside it is as near there.
    pub fn free_edge_run(&self, edge: &FreeEdge, p: Vec3) -> Result<(Vec3, Vec3)> {
        let place = crate::sheet_surface_profile::panel_place(self, edge.panel)?;
        let line = Seg2::Line { a: edge.a, b: edge.b };
        let q = place.inverse().point(p);
        let s = line.closest_param(Vec2::new(q.x, q.y));
        let at = line.point_at(if s > 1e-3 && s < 1.0 - 1e-3 { s } else { 0.5 });
        let z = if edge.far_face { self.sheet.thickness } else { 0.0 };
        Ok((place.point(Vec3::new(at.x, at.y, z)), place.vector((edge.b - edge.a).extend(0.0))))
    }

    /// The start and the end of the free edge `edge`, as [`FlangeEnds`] has them, in the body's
    /// coordinates: each with how far in from it the edge's flat ends (see `bent_back`).
    pub fn free_edge_ends(&self, edge: &FreeEdge) -> Result<[(Vec3, f64); 2]> {
        let (a, b, d) = straight(edge)?;
        let place = crate::sheet_surface_profile::panel_place(self, edge.panel)?;
        let z = if edge.far_face { self.sheet.thickness } else { 0.0 };
        Ok([b, a].map(|p| (place.point(Vec3::new(p.x, p.y, z)), self.bent_back(edge.panel, d, p))))
    }

    /// Where bend `joint` leaves the panel it stands on, in the folded sheet: its anchor's ends.
    fn bend_line(&self, joint: usize) -> Result<[Vec3; 2]> {
        let Some(Joint { a, kind: JointKind::Bend(bend), .. }) = self.sheet.joints.get(joint) else {
            return err("the corner join needs two existing bend joints");
        };
        let place = crate::sheet_surface_profile::panel_place(self, a.panel)?;
        Ok([a.origin, a.origin + a.dir * bend.length].map(|p| place.point(Vec3::new(p.x, p.y, 0.0))))
    }

    /// The way along bend `joint`, in the folded sheet, to the end of it that bend `other` meets:
    /// the end nearer to one of `other`'s.
    pub fn way_to_corner(&self, joint: usize, other: usize) -> Result<Vec3> {
        let ([a, b], [c, d]) = (self.bend_line(joint)?, self.bend_line(other)?);
        let off = |p: Vec3| p.dist(c).min(p.dist(d));
        Ok(if off(a) <= off(b) { a - b } else { b - a })
    }

    /// The bend whose flange closes a corner with bend `joint`'s flange at the end of `joint` that
    /// lies the way `way` along it. `None` where no flange, or more than one, does.
    pub fn bend_at_corner(&self, joint: usize, way: Vec3) -> Result<Option<usize>> {
        let Some(panel) = self.sheet.joints.get(joint).map(|j| j.b.panel) else { return Ok(None) };
        let mut found = None;
        for rip in self.sheet.joints.iter().filter(|j| matches!(j.kind, JointKind::Rip(_))) {
            let beside = match (rip.a.panel == panel, rip.b.panel == panel) {
                (true, false) => rip.b.panel,
                (false, true) => rip.a.panel,
                _ => continue,
            };
            let bend = self.sheet.joints.iter().position(|j| matches!(j.kind, JointKind::Bend(_)) && j.b.panel == beside);
            let Some(other) = bend.filter(|&other| other != joint) else { continue };
            if solidcraft_kernel::affine::distance_along([0.0; 3], way.into(), self.way_to_corner(joint, other)?.into()) > 0.0
                && found.replace(other).is_some_and(|before| before != other)
            {
                return Ok(None);
            }
        }
        Ok(found)
    }

    /// Whether joint `joint` is a bend whose flange a feature made: an edge flange's
    /// ([`Self::bend_feature`]), or a face Convert to Sheet Metal turned into a panel (#25526).
    fn bend_made_by_feature(&self, joint: usize) -> bool {
        if self.bend_feature(joint).is_some() {
            return true;
        }
        let Some(Joint { b, kind: JointKind::Bend(_), .. }) = self.sheet.joints.get(joint) else { return false };
        let Some(panel) = self.sheet.panels.get(b.panel) else { return false };
        matches!(
            self.recipes.iter().find(|(key, _)| key == &panel.name).map(|(_, made)| made),
            Some(crate::sheet_surface_convert::PanelMade::Converted { .. })
        )
    }

    /// The centrally named cap/bend boundary of a flange in the current body.
    pub fn bend_source_edge(&self, joint: usize, body: &crate::ModelBody) -> Result<SheetEdgeName> {
        #[cfg(test)]
        corner_probe::bump(&corner_probe::SOURCE_EDGES);
        if self.unfolded || self.altered_by.is_some() || self.parts.len() != body.body.face_count() || !self.bend_made_by_feature(joint) {
            return Err(DocError::reselect("flange source"));
        }
        let names = crate::naming::edge_names(body);
        let mut sources =
            names.iter().enumerate().filter_map(|(edge, name)| (self.bend_for_edge(body, edge) == Some(joint)).then_some(name.as_str()));
        let Some(name) = sources.next() else { return Err(DocError::reselect("flange source")) };
        if sources.next().is_some() {
            return Err(DocError::reselect("ambiguous flange source"));
        }
        let source = SheetEdgeName::parse(name)?;
        if self.bend_joint_for_edge_name(&source, body)? != joint {
            return Err(DocError::reselect(name));
        }
        Ok(source)
    }

    /// Changes the corner shared by two bend joints, as [`solidcraft_feature_sheet_metal::Corner`] keys
    /// reliefs. The caller resolves saved source-edge identities to `joints` in the current
    /// build. `covering_joint` is one of those bends, never a panel name or pick index.
    /// An empty gap uses the rule's gap. Full overlap follows the sheet's thickness; partial
    /// overlap needs an explicit length. Invalid choices leave the sheet unchanged.
    /// The caller rebuilds the body from the updated surface sheet.
    pub fn set_corner_join(
        &mut self,
        joints: [usize; 2],
        covering_joint: usize,
        kind: CornerJoinKind,
        overlap: Option<f64>,
        gap: Option<f64>,
    ) -> Result<()> {
        let [first, second] = joints;
        if first == second {
            return err("the corner join needs two different bend joints");
        }
        let Some([first_panel, second_panel]) = self.corner_panels(first, second) else {
            return err("the corner join needs two existing bend joints");
        };
        let covering_panel = if covering_joint == first {
            first_panel
        } else if covering_joint == second {
            second_panel
        } else {
            return err("the covering bend is not a side of this corner");
        };
        let mut meeting = self.sheet.joints.iter().enumerate().filter(|(_, joint)| {
            matches!(joint.kind, JointKind::Rip(_))
                && ((joint.a.panel == first_panel && joint.b.panel == second_panel)
                    || (joint.a.panel == second_panel && joint.b.panel == first_panel))
        });
        let Some((joint, Joint { a, b, kind: JointKind::Rip(rip) })) = meeting.next() else {
            return err("these bend joints do not share a closed corner");
        };
        if meeting.next().is_some() {
            return err("these bend joints have more than one corner join");
        }
        if a.panel == b.panel
            || ![a.panel, b.panel].into_iter().all(|panel| self.sheet.panels.get(panel).is_some_and(|p| p.surface == Surface::Plane))
            || !rip.turns.iter().all(|turn| turn.is_finite() && turn.abs() > 1e-9 && turn.abs() < std::f64::consts::PI - 1e-9)
        {
            return err("the corner join needs two planar panels meeting between 0 and 180 degrees");
        }
        let covering_a = if covering_panel == a.panel {
            true
        } else if covering_panel == b.panel {
            false
        } else {
            return err("the covering panel is not a side of this corner joint");
        };
        let gap = gap.unwrap_or(self.reliefs.gap);
        let min_gap = crate::sheet::MIN_CORNER_GAP;
        if !(gap.is_finite() && gap >= min_gap) {
            return err(format!("the corner gap must be at least {min_gap} mm"));
        }
        let lap = match kind {
            CornerJoinKind::Butt => Lap::Miter { gap },
            CornerJoinKind::PartialOverlap => {
                let Some(amount) = overlap else { return err("partial overlap needs an overlap length") };
                if !(amount.is_finite() && amount > 0.0 && amount <= self.sheet.thickness) {
                    return err(format!(
                        "partial overlap must be greater than 0 and at most {} mm (sheet thickness); entered {amount} mm",
                        self.sheet.thickness
                    ));
                }
                Lap::Overlap { covering_a, amount: Some(amount), gap }
            }
            CornerJoinKind::FullOverlap => Lap::Overlap { covering_a, amount: None, gap },
        };
        let turn = rip.turns.first().copied().ok_or_else(|| DocError::Invalid("the corner has no turn".into()))?;
        let (old_a, old_b) = rip.lap.cuts(turn, self.sheet.thickness);
        let (new_a, new_b) = lap.cuts(turn, self.sheet.thickness);
        let mut next_origins = self.panel_origin_seeds();
        let mut history_work = crate::sheet::FlatWork::new();
        let mut next = self.sheet.clone();
        for (panel, edge, old_cut, new_cut) in [(a.panel, &rip.edges.0, old_a, new_a), (b.panel, &rip.edges.1, old_b, new_b)] {
            if old_cut == new_cut {
                continue;
            }
            let bend_joint = if panel == first_panel { first } else { second };
            let Some(Joint { a: start_side, b: end_side, kind: JointKind::Bend(bend) }) = self.sheet.joints.get(bend_joint) else {
                return err("the corner's bend is no longer present");
            };
            // The bend's line on this panel: both anchors are the same line on the sheet.
            let anchor = if end_side.panel == panel { end_side } else { start_side };
            let (Some(&start), Some(&end)) = (edge.first(), edge.last()) else {
                return err("the corner has no edge");
            };
            let target = next.panels.get_mut(panel).ok_or_else(|| DocError::Invalid("the corner panel is no longer present".into()))?;
            let source = next_origins.get(panel).map(|source| copied_origins(source, &mut history_work)).unwrap_or_default();
            let (region, source) = if trace_tail(&target.region, &mut history_work) {
                let result = solidcraft_feature_sheet_metal::retarget_corner_tail_with_history(
                    &target.region,
                    [start, end],
                    anchor.origin,
                    anchor.dir,
                    bend.length,
                    old_cut,
                    new_cut,
                )
                .map_err(|reason| DocError::Invalid(corner_tail_message(reason).into()))?;
                let source = tail_origins(&result.outer, source, &mut history_work);
                (result.region, source)
            } else {
                let region = solidcraft_feature_sheet_metal::retarget_corner_tail(
                    &target.region,
                    [start, end],
                    anchor.origin,
                    anchor.dir,
                    bend.length,
                    old_cut,
                    new_cut,
                )
                .map_err(|reason| DocError::Invalid(corner_tail_message(reason).into()))?;
                (region, RegionOrigins { outer: Vec::new(), holes: source.holes })
            };
            target.region = region;
            if let Some(slot) = next_origins.get_mut(panel) {
                *slot = source;
            }
        }
        let Some(Joint { kind: JointKind::Rip(rip), .. }) = next.joints.get_mut(joint) else {
            return err("the corner joint is no longer present");
        };
        rip.lap = lap;
        let mut candidate = self.clone();
        candidate.sheet = next;
        for (i, source) in next_origins.into_iter().enumerate() {
            candidate.remember_panel_origins(i, source);
        }
        let dev = candidate.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        self.check_corner_neighbours(&candidate, &dev, [a.panel, b.panel])?;
        *self = candidate;
        Ok(())
    }

    fn check_corner_neighbours(&self, candidate: &Self, dev: &Development, joined: [usize; 2]) -> Result<()> {
        if self.unfolded
            || !self.sheet.panels.iter().enumerate().any(|(index, panel)| !joined.contains(&index) && matches!(panel.surface, Surface::Plane))
        {
            return Ok(());
        }
        let after = candidate.corner_panel_solids(dev)?;
        let mut before = None;
        for selected in joined {
            let Some(changed) = after.get(selected) else { continue };
            for (index, neighbour) in after.iter().enumerate().filter(|(index, _)| !joined.contains(index)) {
                let volume = panel_overlap(changed, neighbour)?;
                if volume <= 1e-9 {
                    continue;
                }
                if before.is_none() {
                    let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
                    before = Some(self.corner_panel_solids(&dev)?);
                }
                let Some(previous) = &before else { continue };
                let old = panel_overlap(
                    previous.get(selected).map(Vec::as_slice).unwrap_or_default(),
                    previous.get(index).map(Vec::as_slice).unwrap_or_default(),
                )?;
                if volume - old > 1e-9_f64.max(volume * 1e-9) {
                    let name = self.sheet.panels.get(index).map_or("another panel", |panel| panel.name.as_str());
                    return err(format!("the corner join interferes with panel {name}"));
                }
            }
        }
        Ok(())
    }

    fn corner_panel_solids(&self, dev: &Development) -> Result<Vec<Vec<solidcraft_kernel::Body>>> {
        use crate::sheet_surface::Piece;

        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, dev, &self.places)?;
        let mut solids = vec![Vec::new(); self.sheet.panels.len()];
        for (piece, region) in crate::sheet_surface::pieces(dev, &[], &[], &mut crate::sheet::FlatWork::new())?.geometry {
            let (Piece::Panel(index) | Piece::Tab(_, index)) = piece else { continue };
            if !matches!(self.sheet.panels.get(index).map(|panel| &panel.surface), Some(Surface::Plane)) {
                continue;
            }
            let (Some(slot), Some(at), Some(place)) =
                (solids.get_mut(index), dev.placements.get(index).copied().flatten(), folded.places.get(index).copied().flatten())
            else {
                continue;
            };
            let frame = crate::sheet_surface_cuts::lift(&place, &at.inverse());
            let plane = Plane::new(frame.shift, frame.x, frame.y).ok_or_else(|| DocError::Invalid("a corner panel has no plane".into()))?;
            slot.push(solidcraft_kernel::extrude_planar_regions(&plane, &[region], 0.0, self.sheet.thickness)?);
        }
        Ok(solids)
    }

    /// The free edge of the sheet nearest the point `p` (the body's coordinates), on a face of a
    /// planar panel or its rim: one no joint runs along. `None` when no such edge is within twice
    /// the thickness of `p`; refused where a bend's edge is nearer than any free one (as the
    /// corner's where that is past the end of the bend's zone, in a corner the sheet closes). The
    /// edges are the panels' material's. A panel's outline runs to its rips' edges, and each rip's lap cuts
    /// the material back from there when the sheet is built: an edge of the outline in that band
    /// has no material beside it and is no edge (a cut that took the material beside the band
    /// leaves the band in the outline). A rip's edge joins its panel to the one across it; where a
    /// cut took the other panel's material there, nothing is across it, and the panel's edge is
    /// free along the line where its lap leaves its material (see
    /// [`SurfaceSheet::free_rip_stretches`]).
    pub fn free_edge_at(&self, p: Vec3) -> Result<Option<FreeEdge>> {
        self.edge_near(p)?.map(|(_, edge)| edge).transpose()
    }

    /// The sheet with its panels' straight edges parted where a set-back flange on them ends, so
    /// that what such a flange leaves of its edge is a free edge of its own (#46502). `None` where
    /// there is nothing to part: a flange whose sharp lies outside the edge moves its stretch of it
    /// out, which parts the edge already. Nothing else of the sheet changes.
    pub fn parted_beside_flanges(&self) -> Option<SurfaceSheet> {
        if self.kept_ends.is_empty() {
            return None;
        }
        let mut out: Option<SurfaceSheet> = None;
        for (i, panel) in self.sheet.panels.iter().enumerate() {
            if !matches!(panel.surface, Surface::Plane) {
                continue;
            }
            for s in std::iter::once(&panel.region.outer).chain(&panel.region.holes).flat_map(|l| &l.segs) {
                let Seg2::Line { a, b } = *s else { continue };
                let Some(d) = (b - a).normalized() else { continue };
                let taken: Vec<_> = self.bends_along(i, a, b, d).collect();
                if !taken.iter().any(|(_, (start, end))| *start || *end) {
                    continue;
                }
                let len = a.dist(b);
                let free = solidcraft_feature_sheet_metal::flat::free_stretches(len, &taken, self.reliefs.width.max(AT_CORNER));
                for (lo, hi) in free {
                    let edge =
                        FreeEdge { panel: i, a: if lo > 0.0 { a + d * lo } else { a }, b: if hi < len { a + d * hi } else { b }, far_face: false };
                    out.get_or_insert_with(|| self.clone()).part_edge(&edge)?;
                }
            }
        }
        out
    }

    /// The stretches, along the edge `a`–`b` (way `d`) of panel `i`, of the bends that run along it
    /// (see [`SurfaceSheet::joint_along`]), each with whether its end nearer `a` and its end nearer
    /// `b` are set back (`kept_ends`).
    fn bends_along(&self, i: usize, a: Vec2, b: Vec2, d: Vec2) -> impl Iterator<Item = ((f64, f64), (bool, bool))> + '_ {
        let t = self.sheet.thickness;
        self.bends_beside(i, a, b, d).filter(move |(off, ..)| *off >= -1e-6 && *off <= t + 1e-6).map(|(_, bend, ..)| bend)
    }

    /// The bends of panel `i` parallel to its edge `a`–`b` (way `d`) that leave the panel on the same
    /// side as that edge (so not one on the edge across it), on or off the edge's line: how far off
    /// it each is, its stretch as [`SurfaceSheet::bends_along`] has it, how far its panels' sharp
    /// lies from its start, and whether the panel on its other side runs past its two ends.
    fn bends_beside(&self, i: usize, a: Vec2, b: Vec2, d: Vec2) -> impl Iterator<Item = BendBeside> + '_ {
        let t = self.sheet.thickness;
        self.sheet.joints.iter().enumerate().flat_map(move |(j, joint)| {
            let bend = match &joint.kind {
                JointKind::Bend(bend) => Some((bend.length, (bend.radius + t) * (0.5 * bend.angle).tan())),
                _ => None,
            };
            let sides = [(&joint.a, &joint.b, 1.0), (&joint.b, &joint.a, -1.0)];
            sides.into_iter().filter(move |(an, ..)| an.panel == i).filter_map(move |(an, other, side)| {
                let (length, sharp) = bend?;
                let off = |p: Vec2| -side * an.dir.cross(p - an.origin);
                let (oa, ob) = (off(a), off(b));
                // The `a` anchor's material lies on its left, as an edge's does, the `b` anchor's on
                // its right: on the edge across the panel each runs the other way.
                if (oa - ob).abs() > 1e-6 || side * an.dir.dot(d) < 0.0 {
                    return None;
                }
                let (mut before, mut after) = (false, false);
                for s in self.sheet.panels.get(other.panel).into_iter().flat_map(|p| &p.region.outer.segs) {
                    let along = (s.start() - other.origin).dot(other.dir);
                    before |= along < -ON_EDGE;
                    after |= along > length + ON_EDGE;
                }
                let at = |along: f64| (an.origin + an.dir * along - a).dot(d);
                let kept = |end: bool| self.kept_ends.contains(&(j, end));
                let (near, far) = ((at(0.0), kept(false), before), (at(length), kept(true), after));
                let (lo, hi) = if near.0 <= far.0 { (near, far) } else { (far, near) };
                Some((oa, ((lo.0, hi.0), (lo.1, hi.1)), sharp, (lo.2, hi.2)))
            })
        })
    }

    /// Parts the straight edge of `edge`'s panel that `edge` is a stretch of at `edge`'s ends, so
    /// that `edge` is an edge of the outline, and says at which points: [`SurfaceSheet::join_edge`]
    /// takes them out again. `None` where it lies on no edge.
    pub(crate) fn part_edge(&mut self, edge: &FreeEdge) -> Option<Vec<Vec2>> {
        let panel = self.sheet.panels.get(edge.panel)?;
        let (mut region, mut origins) = (panel.region.clone(), self.panel_origins(edge.panel));
        let [x, y] = solidcraft_feature_sheet_metal::flat::stretch_through(&region.outer, &region.holes, edge.a, edge.b)?;
        let on = |s: &Seg2| matches!(*s, Seg2::Line { a, b } if a == x && b == y);
        let (k, at) = std::iter::once(&region.outer).chain(&region.holes).enumerate().find_map(|(k, l)| Some((k, l.segs.iter().position(on)?)))?;
        let mut points = vec![x];
        points.extend([edge.a, edge.b].into_iter().filter(|p| p.dist(x) > AT_CORNER && p.dist(y) > AT_CORNER));
        points.push(y);
        if points.len() == 2 {
            return Some(Vec::new());
        }
        let parts: Vec<Seg2> = points.windows(2).filter_map(|w| Some(Seg2::Line { a: *w.first()?, b: *w.get(1)? })).collect();
        let segs = if k == 0 { &mut region.outer.segs } else { &mut region.holes.get_mut(k - 1)?.segs };
        let tags = if k == 0 { Some(&mut origins.outer) } else { origins.holes.get_mut(k - 1) };
        // Each part comes from what the whole edge came from.
        if let Some(tags) = tags.filter(|tags| tags.len() == segs.len())
            && let Some(tag) = tags.get(at).cloned()
        {
            tags.splice(at..=at, std::iter::repeat_n(tag, parts.len()));
        }
        segs.splice(at..=at, parts);
        self.set_panel_region(edge.panel, region, origins).ok()?;
        points.pop();
        points.remove(0);
        Some(points)
    }

    /// [`SurfaceSheet::hole_corners`] where `part` is what earlier flanges leave of a whole edge: on a
    /// hole's edge, the end at a flange gives way like one at a corner, as it does beside a flange
    /// that parts the edge itself. Laid flat in the hole, the two would meet there otherwise.
    pub(crate) fn part_corners(&self, part: &FreeEdge, edge: &FreeEdge) -> [bool; 2] {
        let region = self.sheet.panels.get(part.panel).map(|panel| &panel.region);
        let on_hole = region.is_some_and(|r| {
            let line = solidcraft_feature_sheet_metal::flat::stretch_through(&r.outer, &r.holes, part.a, part.b);
            line.is_some_and(|[a, b]| edge_hole(r, a, b).is_some())
        });
        [on_hole && edge.a.dist(part.a) <= AT_CORNER, on_hole && edge.b.dist(part.b) <= AT_CORNER]
    }

    /// Joins the straight edges of panel `i`'s outline that [`SurfaceSheet::part_edge`] parted at
    /// `points`, where they still run on in one line. The outline is then as an edge flange that
    /// moves nothing of it has always left it, and a hem or any other feature after the flange
    /// reads it as before.
    pub(crate) fn join_edge(&mut self, i: usize, points: &[Vec2]) -> Result<()> {
        let Some(panel) = self.sheet.panels.get(i).filter(|_| !points.is_empty()) else { return Ok(()) };
        let (mut region, mut origins) = (panel.region.clone(), self.panel_origins(i));
        let mut joined = false;
        for (k, l) in std::iter::once(&mut region.outer).chain(&mut region.holes).enumerate() {
            let tags = if k == 0 { Some(&mut origins.outer) } else { origins.holes.get_mut(k - 1) };
            let mut tags = tags.filter(|tags| tags.len() == l.segs.len());
            for p in points {
                let n = l.segs.len();
                let found = (0..n).find_map(|at| {
                    let next = (at + 1) % n;
                    let (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) = (*l.segs.get(at)?, *l.segs.get(next)?) else { return None };
                    let (way, on) = ((b - a).normalized()?, (d - c).normalized()?);
                    let straight = way.cross(on).abs() <= AT_CORNER && way.dot(on) > 0.0;
                    (at != next && straight && b.dist(*p) <= AT_CORNER && c.dist(*p) <= AT_CORNER).then_some((at, next, Seg2::Line { a, b: d }))
                });
                let Some((at, next, whole)) = found else { continue };
                if let Some(s) = l.segs.get_mut(at) {
                    *s = whole;
                }
                l.segs.remove(next);
                if let Some(tags) = &mut tags {
                    tags.remove(next);
                }
                joined = true;
            }
        }
        if joined { self.set_panel_region(i, region, origins) } else { Ok(()) }
    }

    /// How far inside the whole edge it is a part of the free edge `edge` starts and ends, as
    /// [`FlangeEnds`] has the two ends. The whole edge runs on past a set-back flange that stands
    /// on it, also where that flange moved its stretch of the outline out or in, to the next
    /// corner: so it is the same however the other flange is bent. An end that flange runs past
    /// the end of its bend (an extension) is taken for a corner: on a stepped outline the next
    /// edge begins there.
    pub(crate) fn inside_whole_edge(&self, edge: &FreeEdge) -> (f64, f64) {
        let (a, b) = (edge.a, edge.b);
        let (Some(d), Some(panel)) = ((b - a).normalized(), self.sheet.panels.get(edge.panel)) else { return (0.0, 0.0) };
        let len = a.dist(b);
        // What runs on along the edge's line, each with whether it does so from its low and its
        // high end: the outline's own lines, and the bends from their set-back ends.
        let mut on: Vec<((f64, f64), (bool, bool), bool)> = std::iter::once(&panel.region.outer)
            .chain(&panel.region.holes)
            .flat_map(|l| &l.segs)
            .filter_map(|s| match *s {
                Seg2::Line { a: x, b: y } if d.cross(x - a).abs() <= ON_EDGE && d.cross(y - a).abs() <= ON_EDGE => {
                    let (x, y) = ((x - a).dot(d), (y - a).dot(d));
                    Some(((x.min(y), x.max(y)), (true, true), true))
                }
                _ => None,
            })
            .collect();
        on.extend(
            self.bends_beside(edge.panel, a, b, d)
                .filter(|(off, _, sharp, _)| off.abs() <= sharp + ON_EDGE)
                .map(|(_, (at, kept), _, past)| (at, (kept.0 && !past.0, kept.1 && !past.1), false)),
        );
        // From the place `from` up, or down where the stretches are turned round.
        let end = |from: f64, up: bool| {
            let mut at = from;
            while let Some(next) = on.iter().find_map(|&((lo, hi), (low, high), line)| {
                let (lo, hi, runs) = if up { (lo, hi, low) } else { (-hi, -lo, high) };
                let meets = if line { lo <= at + ON_EDGE } else { (lo - at).abs() <= ON_EDGE };
                (runs && meets && hi > at + ON_EDGE).then_some(hi)
            }) {
                at = next;
            }
            at - from
        };
        (end(len, true), end(0.0, false))
    }

    /// Whether the point `p` (the body's coordinates) lies at an end of the free edge `edge`, not
    /// between its ends.
    pub fn free_edge_end_at(&self, edge: &FreeEdge, p: Vec3) -> bool {
        let Ok(dev) = self.develop() else { return false };
        let Ok(folded) = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places) else { return false };
        let Some(place) = folded.places.get(edge.panel).copied().flatten() else { return false };
        let z = if edge.far_face { self.sheet.thickness } else { 0.0 };
        let size = self.sheet.panels.iter().map(|x| crate::sheet_surface_cuts::loop_box(&x.region.outer).size().len()).fold(1.0, f64::max);
        let tol = size * 1e-7;
        let a = place.point(Vec3::new(edge.a.x, edge.a.y, z));
        let b = place.point(Vec3::new(edge.b.x, edge.b.y, z));
        p.dist(a) <= tol || p.dist(b) <= tol
    }

    /// How far off the point `p` the edge lies that a feature on an edge of the sheet reads there
    /// (see [`SurfaceSheet::free_edge_at`]): a free one, one a cut left inside a panel (see
    /// [`SurfaceSheet::take_cuts_into_panel_at`]), or a bend's, which the feature refuses. `None`
    /// where the sheet has no edge near enough.
    pub fn edge_off(&self, p: Vec3) -> Option<f64> {
        let mut sheet = std::borrow::Cow::Borrowed(self);
        if !self.sheet.cuts.is_empty() {
            sheet.to_mut().take_cuts_into_panel_at(p);
        }
        sheet.edge_near(p).ok().flatten().map(|(off, _)| off)
    }

    /// The edge [`SurfaceSheet::free_edge_at`] reads at the point `p` and how far off it lies:
    /// why it is refused in place of the edge where a bend's is nearer than any free one.
    fn edge_near(&self, p: Vec3) -> Result<Option<(f64, Result<FreeEdge>)>> {
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places)?;
        let t = self.sheet.thickness;
        let reach = t * 2.0 + 1e-3;
        let size = self.sheet.panels.iter().map(|x| crate::sheet_surface_cuts::loop_box(&x.region.outer).size().len()).fold(1.0, f64::max);
        let tol = size * 1e-7;
        // The planar panels' straight outline edges, in the folded sheet: a seam where a doubled
        // sheet's two halves meet belongs to both, and is no free edge of either.
        let outlines: Vec<(usize, Vec3, Vec3)> = self
            .sheet
            .panels
            .iter()
            .zip(&folded.places)
            .enumerate()
            .flat_map(|(j, (panel, place))| {
                let (Surface::Plane, Some(place)) = (&panel.surface, place) else { return Vec::new() };
                let at = |q: Vec2| place.point(Vec3::new(q.x, q.y, 0.0));
                std::iter::once(&panel.region.outer)
                    .chain(&panel.region.holes)
                    .flat_map(|l| &l.segs)
                    .filter_map(|s| match *s {
                        Seg2::Line { a, b } => Some((j, a, b)),
                        _ => None,
                    })
                    .map(|(j, a, b)| (j, at(a), at(b)))
                    .collect()
            })
            .collect();
        let mut best: Option<(f64, FreeEdge)> = None;
        // The nearest bend's edge the pick lies beside the bend's zone on, and past its end.
        let (mut bent, mut past) = (f64::INFINITY, f64::INFINITY);
        for (i, (panel, place)) in self.sheet.panels.iter().zip(&folded.places).enumerate() {
            let (Surface::Plane, Some(place)) = (&panel.surface, place) else { continue };
            let Some((at, off, far_face)) = pick_in_chart(place, p, t) else { continue };
            // The straight edges of its outline, then the free stretches of its rips' edges (which
            // lie inside the outline, at the rips' laps).
            let mut edges: Vec<(Vec2, Vec2, bool)> = std::iter::once(&panel.region.outer)
                .chain(&panel.region.holes)
                .flat_map(|l| &l.segs)
                .filter_map(|s| match *s {
                    Seg2::Line { a, b } => Some((a, b, true)),
                    _ => None,
                })
                .collect();
            edges.extend(self.free_rip_stretches(i, at, reach).into_iter().map(|(a, b)| (a, b, false)));
            for (a, b, own) in edges {
                let s = Seg2::Line { a, b };
                let d = s.point_at(s.closest_param(at).clamp(0.0, 1.0)).dist(at);
                let dist = (d * d + off * off).sqrt();
                // A free stretch lies along its own rip, at the rip's lap: there only a bend or
                // a seam stands on it.
                if let Some(j) = self.joint_along(i, a, b, own) {
                    // A bend's line runs as far as its zone does, which a corner the bend closes
                    // ends short of the edge's end.
                    if let JointKind::Bend(bend) = &j.kind {
                        let zones = [(&j.a, bend.ends.near), (&j.b, bend.ends.far)];
                        let beside = zones.into_iter().any(|(on, zone)| on.panel == i && beside_zone(&s, at, (on, zone)));
                        let nearest = if beside { &mut bent } else { &mut past };
                        *nearest = nearest.min(dist);
                    }
                    continue;
                }
                if own && self.in_lap_band(i, a, b) {
                    continue;
                }
                if own {
                    let (p0, p1) = (place.point(Vec3::new(a.x, a.y, 0.0)), place.point(Vec3::new(b.x, b.y, 0.0)));
                    if outlines.iter().any(|&(j, c, d)| j != i && segments_share_span(p0, p1, c, d, tol)) {
                        continue;
                    }
                }
                if dist <= reach && best.as_ref().is_none_or(|(x, _)| dist < *x) {
                    best = Some((dist, FreeEdge { panel: i, a, b, far_face }));
                }
            }
        }
        let nearer = |d: f64| d <= reach && best.as_ref().is_none_or(|(x, _)| d < *x);
        // Past the end of a bend's zone in a corner the sheet closes there, the edge is the
        // corner's (see [`SurfaceSheet::closes_corner_at`]), not the bend's line (#25042). It is
        // refused all the same, so the pick stays this sheet's and takes no other edge.
        if nearer(past) && !nearer(bent) && self.closes_corner_at(p) {
            return Ok(Some((past, Err(no_room_in_corner(p)))));
        }
        if nearer(bent) || nearer(past) {
            return Ok(Some((bent.min(past), err("that edge is the bend line of a flange; pick a free edge of the sheet"))));
        }
        Ok(best.map(|(off, e)| (off, Ok(e))))
    }

    /// Refuses a pick read at `p` (the body's coordinates) whose nearest edge is one a corner
    /// closes: a panel's edge along a rip, with the panel across the rip still there. Where the
    /// panel covers the corner it runs on past the rip's edge, and the free edge found within
    /// reach could be another (#34762). `taken` is the free edge the pick finds, if any: a free
    /// stretch of the closed edge itself is the edge picked, and a free edge as near as the
    /// closed one wins, as at a corner point.
    pub(crate) fn refuse_closed_corner(&self, p: Vec3, taken: Option<&FreeEdge>) -> Result<()> {
        // Where the nearest edge is refused, as a bend's is, `free_edge_at` gives that reason.
        let free = match self.edge_near(p) {
            Err(_) | Ok(Some((_, Err(_)))) => return Ok(()),
            Ok(Some((off, Ok(_)))) => off,
            Ok(None) => f64::INFINITY,
        };
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places)?;
        let t = self.sheet.thickness;
        let reach = t * 2.0 + 1e-3;
        // Each closed stretch within reach: how far it is, its panel and its rip's band.
        let mut closed: Vec<(f64, usize, LapBand)> = Vec::new();
        for (i, (panel, place)) in self.sheet.panels.iter().zip(&folded.places).enumerate() {
            let (Surface::Plane, Some(place)) = (&panel.surface, place) else { continue };
            let Some((at, off, _)) = pick_in_chart(place, p, t) else { continue };
            for (band, other, own, there) in self.flat_rips(i) {
                if dist_to_segment(at, band.inner(0.0), band.inner(band.length)) > reach {
                    continue;
                }
                // The panel's material along the rip. Covering it (a cut below 0), the panel runs
                // on past the rip's edge, where its outline stops: read it at that edge, and it is
                // closed only as far as the panel across the rip reaches.
                let held = reaches(own, &LapBand { cut: band.cut.max(0.0), ..band });
                let beside = reaches(there, &other);
                let open = if band.cut < 0.0 { less(&held, &beside) } else { less(&reaches(own, &band), &beside) };
                for (lo, hi) in less(&held, &open) {
                    let s = Seg2::Line { a: band.inner(lo), b: band.inner(hi) };
                    let d = s.point_at(s.closest_param(at).clamp(0.0, 1.0)).dist(at);
                    let dist = (d * d + off * off).sqrt();
                    if dist <= reach {
                        closed.push((dist, i, band));
                    }
                }
            }
        }
        let nearest = closed.iter().map(|c| c.0).fold(f64::INFINITY, f64::min);
        if nearest >= free - 1e-6 {
            return Ok(());
        }
        let on_it = |e: &FreeEdge, band: &LapBand| [e.a, e.b].into_iter().all(|q| (band.at(q).1 - band.cut).abs() <= ON_LAP);
        if taken.is_some_and(|e| closed.iter().any(|(d, i, band)| *d <= nearest + 1e-6 && *i == e.panel && on_it(e, band))) {
            return Ok(());
        }
        Err(no_room_in_corner(p))
    }

    /// Panel `i`'s straight rips cut alike all along, between flat panels (see [`lap_band`]): the
    /// band each one's lap takes off the panel and off the panel across it, and their outlines.
    fn flat_rips(&self, i: usize) -> Vec<(LapBand, LapBand, &Region2, &Region2)> {
        let t = self.sheet.thickness;
        let plane = |k: usize| self.sheet.panels.get(k).filter(|x| matches!(x.surface, Surface::Plane));
        let mut out = Vec::new();
        for joint in &self.sheet.joints {
            let JointKind::Rip(rip) = &joint.kind else { continue };
            for (mine, across, on_a) in [(joint.a.panel, joint.b.panel, true), (joint.b.panel, joint.a.panel, false)] {
                if mine != i {
                    continue;
                }
                let (Some(band), Some(other)) = (lap_band(rip, on_a, t), lap_band(rip, !on_a, t)) else { continue };
                let (Some(own), Some(there)) = (plane(mine), plane(across)) else { continue };
                out.push((band, other, &own.region, &there.region));
            }
        }
        out
    }

    /// Whether the sheet closes a corner at the point `p` (the body's coordinates): a rip runs along
    /// an edge of a planar panel within twice the thickness of `p`, as [`SurfaceSheet::free_edge_at`]
    /// reads a pick, so that edge isn't free.
    pub fn closes_corner_at(&self, p: Vec3) -> bool {
        let Ok(dev) = self.develop() else { return false };
        let Ok(folded) = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places) else { return false };
        let t = self.sheet.thickness;
        let panels = self.sheet.panels.iter().zip(&folded.places).enumerate();
        panels.filter(|(_, (panel, _))| matches!(panel.surface, Surface::Plane)).any(|(i, (panel, place))| {
            let Some(q) = place.as_ref().map(|place| place.inverse().point(p)) else { return false };
            let at = Vec2::new(q.x, q.y);
            let ripped = |a: Vec2, b: Vec2| self.joint_along(i, a, b, true).is_some_and(|j| matches!(j.kind, JointKind::Rip(_)));
            (-t..=2.0 * t).contains(&q.z)
                && panel.region.outer.segs.iter().any(|s| {
                    matches!(*s, Seg2::Line { a, b } if ripped(a, b)) && s.point_at(s.closest_param(at).clamp(0.0, 1.0)).dist(at) <= t * 2.0 + 1e-3
                })
        })
    }

    /// Whether the edge of the sheet's outline nearest the point `p` (the body's coordinates),
    /// on a face of a planar panel or its rim within twice the thickness of `p` as
    /// [`SurfaceSheet::free_edge_at`] reads a pick, is a curve (an arc or a free-form edge) rather
    /// than a line: no straight edge lies there, and a stretch of it given as fractions would
    /// follow no line.
    pub fn curved_edge_at(&self, p: Vec3) -> bool {
        let Ok(dev) = self.develop() else { return false };
        let Ok(folded) = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places) else { return false };
        let t = self.sheet.thickness;
        let reach = t * 2.0 + 1e-3;
        let mut best: Option<(f64, bool)> = None;
        for (panel, place) in self.sheet.panels.iter().zip(&folded.places) {
            let (Surface::Plane, Some(place)) = (&panel.surface, place) else { continue };
            let Some((at, off, _)) = pick_in_chart(place, p, t) else { continue };
            for s in std::iter::once(&panel.region.outer).chain(&panel.region.holes).flat_map(|l| &l.segs) {
                let d = s.point_at(s.closest_param(at).clamp(0.0, 1.0)).dist(at);
                let dist = (d * d + off * off).sqrt();
                if dist <= reach && best.is_none_or(|(x, _)| dist < x) {
                    best = Some((dist, !matches!(s, Seg2::Line { .. })));
                }
            }
        }
        best.is_some_and(|(_, curved)| curved)
    }

    /// The stretches of panel `i`'s rips' edges that are free (see [`SurfaceSheet::free_edge_at`]),
    /// of those that come within `reach` of `at` (in its chart): where the panel holds material up
    /// to the line where the rip's lap leaves it, and the panel across the rip holds none up to
    /// its own (a cut took it). Each runs along that line with the panel's material on its left.
    /// Only a straight rip cut alike all along, between flat panels, is read (see [`lap_band`]);
    /// along any other the edge stays the rip's.
    fn free_rip_stretches(&self, i: usize, at: Vec2, reach: f64) -> Vec<(Vec2, Vec2)> {
        let mut out = Vec::new();
        for (band, other, own, there) in self.flat_rips(i) {
            if dist_to_segment(at, band.inner(0.0), band.inner(band.length)) > reach {
                continue;
            }
            for (lo, hi) in less(&reaches(own, &band), &reaches(there, &other)) {
                let (a, b) = (band.inner(lo), band.inner(hi));
                out.push(if band.way.perp().dot(band.into) > 0.0 { (a, b) } else { (b, a) });
            }
        }
        out
    }

    /// Whether the edge `a`–`b` of panel `i` lies in the band a rip's lap takes off the panel (see
    /// [`LapBand`]): no edge of its material. A cut leaves one there where it takes the material
    /// beside the band (the band is the outline's, and was never material).
    fn in_lap_band(&self, i: usize, a: Vec2, b: Vec2) -> bool {
        let t = self.sheet.thickness;
        self.sheet.joints.iter().any(|j| {
            let JointKind::Rip(rip) = &j.kind else { return false };
            [(j.a.panel, true), (j.b.panel, false)].into_iter().any(|(p, on_a)| p == i && lap_band(rip, on_a, t).is_some_and(|x| x.holds(a, b)))
        })
    }

    /// Keeps the flanges of the bends `made` (a feature's, its corners closed) clear of the panel
    /// beside their own at each end no other flange closed: where a rip parts their panel from
    /// another at that end, and the flange lies on that panel's side of its own. A wall leaning in
    /// over the base leans in over a return on the wall beside it. The gap is the corner's own (a
    /// Corner Join's). Mitred, the wall's own end keeps half of it off the mitre between the two,
    /// which leaves it |n_q − n_p|·gap/2 from the other's face (n_p, n_q: the faces' normals toward
    /// the flange); lapped, a whole gap. The flange is cut back until it keeps that much too. Its
    /// bend stops square, and its panel's side becomes one line in the flat through what the
    /// panel's start and its far edge need, neither less than nothing; it is never run on. A flange of an earlier feature is left as it is.
    pub fn clear_of_neighbours(&mut self, made: &[usize]) -> Result<()> {
        let t = self.sheet.thickness;
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let places = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places)?.places;
        let place = |i: usize| places.get(i).copied().flatten();
        let plane = |i: usize| matches!(self.sheet.panels.get(i).map(|x| &x.surface), Some(Surface::Plane));
        let size = self.sheet.panels.iter().map(|x| crate::sheet_surface_cuts::loop_box(&x.region.outer).size().len()).fold(1.0, f64::max);
        let tol = size * 1e-7;
        let mut cuts = Vec::new();
        for &j in made {
            let Some(Joint { a: on_p, b: on_f, kind: JointKind::Bend(nb) }) = self.sheet.joints.get(j).cloned() else { continue };
            let (p, f) = (on_p.panel, on_f.panel);
            let (Some(pp), Some(pf)) = (place(p), place(f)) else { continue };
            if !(plane(p) && plane(f)) {
                continue;
            }
            for end in [0.0, nb.length] {
                let (vp, vf) = (on_p.origin + on_p.dir * end, on_f.origin + on_f.dir * end);
                // Closed: a rip parts the flange from another there.
                let ends_at = |side: &[Vec2], v: Vec2| side.len() > 1 && [side.first(), side.last()].into_iter().flatten().any(|e| e.dist(v) <= tol);
                let closed = self.sheet.joints.iter().any(|x| match &x.kind {
                    JointKind::Rip(r) => (x.a.panel == f && ends_at(&r.edges.0, vf)) || (x.b.panel == f && ends_at(&r.edges.1, vf)),
                    _ => false,
                });
                if closed {
                    continue;
                }
                // The panel beside, parted from the flange's own by a rip that passes the bend's
                // end within its reach (its sharp may lie inside the edge it stands on).
                let reach = (nb.radius + t) * (nb.angle / 2.0).det_tan() + t;
                let passes = |side: &[Vec2]| side.windows(2).any(|w| dist_to_segment(vp, w[0], w[1]) <= reach);
                let beside = self.sheet.joints.iter().find_map(|x| match &x.kind {
                    JointKind::Rip(r) if x.a.panel == p && passes(&r.edges.0) => Some((x.b.panel, r, true)),
                    JointKind::Rip(r) if x.b.panel == p && passes(&r.edges.1) => Some((x.a.panel, r, false)),
                    _ => None,
                });
                let Some((q, rip, p_is_a)) = beside else { continue };
                let Some(pq) = place(q) else { continue };
                if q == f || !plane(q) {
                    continue;
                }
                // Which side of a panel's material a point lies on: 1 past its face `t` in, -1
                // before its surface, 0 within.
                let side = |pl: &Rigid3, x: Vec3| {
                    let z = (x - pl.shift).dot(pl.z);
                    if z > t {
                        1.0
                    } else if z < 0.0 {
                        -1.0
                    } else {
                        0.0
                    }
                };
                let height = self.sheet.panels.get(f).map_or(0.0, |x| reach_from(&x.region, (on_f.origin, -on_f.dir.perp())));
                let mid_f = pf.point((on_f.origin + on_f.dir * (nb.length / 2.0) - on_f.dir.perp() * (height / 2.0)).extend(0.0));
                // The flange keeps clear of the panel beside whichever way it turns (#31196): turned
                // away from that panel it still ends with the wall it stands on, the gap off it.
                let (sp, sq) = (
                    side(&pp, mid_f),
                    side(&pq, pp.point(on_p.origin.extend(0.0)).lerp(pp.point((on_p.origin + on_p.dir * nb.length).extend(0.0)), 0.5)),
                );
                if sp == 0.0 || sq == 0.0 {
                    continue;
                }
                let (n_p, n_q) = (pp.z * sp, pq.z * sq);
                let face_q = pq.shift + if sq > 0.0 { pq.z * t } else { Vec3::ZERO };
                // The corner's own gap (#34234): a Corner Join's where one set it. Lapped, the
                // covered wall's end faces the other's surface that gap off it, and a flange on
                // either wall keeps that gap too.
                let keep = match rip.lap {
                    // Covering, turned away from the covered wall: it ends with its own wall, over
                    // the covered one's thickness (the turn is toward the material side, which
                    // is where the panel beside lies).
                    Lap::Overlap { covering_a, amount, .. }
                        if covering_a == p_is_a && rip.turns.first().is_some_and(|turn| (*turn > 0.0) != (sp > 0.0)) =>
                    {
                        -amount.unwrap_or(t)
                    }
                    Lap::Overlap { gap, .. } => gap.max(0.0),
                    Lap::Miter { gap } => (n_q - n_p).len() * gap.max(0.0) / 2.0,
                    Lap::Cut(..) => (n_q - n_p).len() * self.reliefs.gap.max(0.0) / 2.0,
                };
                let clear = |x: Vec3| n_q.dot(x - face_q) - keep;
                // The bend, cut back square along its edge from the corner.
                let way = if end == 0.0 { on_p.dir } else { -on_p.dir };
                let v = pp.point(vp.extend(0.0));
                let d = pp.vector(way.extend(0.0));
                let Some(u_bend) =
                    crate::sheet_surface_convert::bend_cut(v, d, n_q, (-pp.z, -pf.z), nb.toward_material, nb.radius, t, 2.0 * -clear(v))
                else {
                    continue;
                };
                // The panel: how far back each of its faces is clear, at its start (the bend's
                // tangent line) and at its far edge.
                let (along, into) = (if end == 0.0 { on_f.dir } else { -on_f.dir }, -on_f.dir.perp());
                let at = |u: f64, y: f64| {
                    let x = vf + along * u + into * y;
                    let (c0, c1) = (clear(pf.point(x.extend(0.0))), clear(pf.point(x.extend(t))));
                    c0.min(c1)
                };
                let per_u = at(1.0, 0.0) - at(0.0, 0.0);
                if !(per_u > 1e-9) {
                    continue;
                }
                let start = nb.setback(t).min(height);
                let need = |y: f64| (-at(0.0, y) / per_u).max(0.0);
                let (u0, u1) = (need(start), need(height));
                if !(u_bend > 1e-9 || u0 > 1e-9 || u1 > 1e-9) {
                    continue;
                }
                // Panel and bend ending together stay one straight edge.
                let u0 = if (u0 - u_bend).abs() < 1e-9 { u_bend } else { u0 };
                let side = (u0 > 1e-9 || u1 > 1e-9).then(|| (vf + along * u0 + into * start, vf + along * u1 + into * height));
                cuts.push((j, end, u_bend, side));
            }
        }
        // The panels first, along their anchors as they are; then the bends.
        for &(j, end, u_bend, side) in &cuts {
            let (Some((a, b)), Some(Joint { b: on_f, .. })) = (side, self.sheet.joints.get(j).cloned()) else { continue };
            let Some(m) = (b - a).normalized() else { continue };
            let Some(s) = cross_lines((on_f.origin, on_f.dir), (a, m)).map(|c| (c - on_f.origin).dot(on_f.dir)) else { continue };
            let Some(region) = self.sheet.panels.get(on_f.panel).map(|x| x.region.clone()) else { continue };
            let cant = "a flange runs into the panel beside its own, and its side can't be cut back";
            let Some(MovedSide { region, origins, .. }) = to_line(&region, self.panel_origins(on_f.panel), &on_f, -1.0, end, s, m, 0.0)? else {
                return err(cant);
            };
            // Between the anchor and the panel's start the metal is the bend's. Where the side
            // would pass the bend's square end there (a wall beside running in across the panel
            // at an acute corner), it follows that end up to the panel's start instead: the panel
            // left past it would lie in the bend's corner against its end.
            let (vf, along, into) = (on_f.origin + on_f.dir * end, if end == 0.0 { on_f.dir } else { -on_f.dir }, -on_f.dir.perp());
            let (foot, past) = (on_f.origin + on_f.dir * s, |p: Vec2| (p - vf).dot(along) < u_bend - 1e-9);
            let (region, origins) = if past(foot) || past(a) {
                let p0 = vf + along * u_bend;
                let Some(result) = foot_moved(&region, origins, foot, &[p0, p0 + into * (a - vf).dot(into), a], (on_f.origin, on_f.dir), tol) else {
                    return err(cant);
                };
                result
            } else {
                (region, origins)
            };
            self.set_panel_region(on_f.panel, region, origins)?;
        }
        for &(j, end, u, _) in cuts.iter().rev() {
            if let Some(Joint { a, b, kind: JointKind::Bend(bend) }) = self.sheet.joints.get_mut(j) {
                if !(bend.length - u > 1e-6) {
                    return err("a flange runs into the panel beside its own: keeping clear of it would cut its bend away");
                }
                let at = if end == 0.0 { u } else { bend.length - u };
                to_corner(a, b, bend, at, end);
            }
        }
        Ok(())
    }

    /// The joint that runs along the edge `a`–`b` of panel `i`: its anchor line holds both ends,
    /// or, a bend's, the edge lies beside the bend in the strip its band takes, up to a thickness
    /// past its anchor away from the panel's material (where the bend's sharp was drawn inside the
    /// panel's edge). A rip counts only where `rips`.
    pub(crate) fn joint_along(&self, i: usize, a: Vec2, b: Vec2, rips: bool) -> Option<&Joint> {
        let t = self.sheet.thickness;
        self.sheet.joints.iter().find(|j| {
            let (band, length) = match &j.kind {
                JointKind::Bend(bend) => (t, Some(bend.length)),
                JointKind::Rip(_) if !rips => return false,
                _ => (0.0, None),
            };
            // The `a` anchor's material lies on its left, the `b` anchor's on its right.
            [(&j.a, 1.0), (&j.b, -1.0)].into_iter().any(|(an, side)| {
                let off = |p: Vec2| -side * an.dir.cross(p - an.origin);
                let (oa, ob) = (off(a), off(b));
                let along = (a.lerp(b, 0.5) - an.origin).dot(an.dir);
                let beside = length.is_none_or(|l| along >= -1e-6 && along <= l + 1e-6);
                an.panel == i && (oa - ob).abs() <= 1e-6 && oa >= -1e-6 && oa <= band + 1e-6 && beside
            })
        })
    }

    /// Moves a stretch of an edge of panel `i` `by` mm outward (inward where negative): the panel
    /// gains, or loses, the strip between the stretch on the edge's line, from `a` to `b`, and
    /// the moved line, from `p` to `q`. At an end of the edge the strip follows the line of the
    /// outline beside it to the edge's new line (on a slanted edge the strip is a parallelogram);
    /// where it runs nearly along the edge, the end moves square to it; where it is round, the
    /// strip runs square from where the round crosses the bend's start, taking all of the round
    /// between the two lines (see `moved_ends` and `round_ends`). Where two stretches of a split
    /// edge meet, each one's strip ends square to the edge there.
    fn move_stretch(&mut self, i: usize, (a, b): (Vec2, Vec2), (p, q): (Vec2, Vec2), by: f64) -> Result<()> {
        if by.abs() <= 1e-9 {
            return Ok(());
        }
        let panel = self.sheet.panels.get(i).ok_or_else(|| DocError::Invalid("panel".into()))?;
        let strip = if by > 0.0 { [a, b, q, p] } else { [p, q, b, a] };
        let strip = Region2 { outer: Loop2::polygon(&strip).ccw(), holes: Vec::new() };
        let op = if by > 0.0 { BoolOp::Union } else { BoolOp::Cut };
        let mut out = crate::sheet_surface::boolean_past_holes(
            std::slice::from_ref(&panel.region),
            &[strip],
            op,
            &[self.panel_origins(i)],
            &[],
            &mut crate::sheet::FlatWork::new(),
        )?;
        if out.geometry.len() != 1 {
            return err("the flange's bend would cut its panel apart");
        }
        if let Some((r, origins)) = out.geometry.pop().zip(out.origins.pop()) {
            self.set_panel_region(i, r, origins)?;
        }
        Ok(())
    }

    /// Where the ends of the edge `a`–`b` of panel `i` land with the edge moved `by` mm outward
    /// (inward where negative), its bend starting `start` mm inside it: at each end the line of
    /// the outline beside the edge is followed to the edge's new line; where it runs nearly along
    /// the edge, the end moves square to it; where it is round or a short slanted side stops
    /// before `start` (such as a small corner chamfer, #40695), the end follows where the outline
    /// meets the bend's start (see `round_ends`).
    fn moved_ends(&self, i: usize, (a, b, d): (Vec2, Vec2, Vec2), by: f64, start: f64) -> (Vec2, Vec2) {
        let out = Vec2::new(d.y, -d.x);
        let (k0, k1) = self.edge_slants(i, (a, b, d));
        let (r0, r1) = self.round_ends(i, (a, b, d), start, start + by);
        (a + d * r0.map_or(k0 * by, |(ao, _, _)| ao) + out * by, b + d * r1.map_or(k1 * by, |(ao, _, _)| ao) + out * by)
    }

    /// At each end of the edge `a`–`b` (way `d`) of panel `i` where the outline beside it is
    /// round, or is a short slanted straight segment that enters the panel and stops short of the
    /// bend's start line `start` mm inside the edge (such as a small corner chamfer, #40695),
    /// returns `Some((anchor_off, strip_off, slant))`:
    /// - `anchor_off`: offset along `d` from that end to where the bend's anchor ends on the sharp
    ///   line (`sharp` mm out from the bend's start line),
    /// - `strip_off`: offset along `d` from that end to where the moved strip starts on the edge's
    ///   line,
    /// - `slant`: the flange side's slant there (0 on an arc or square side, or the crossing
    ///   straight side's slant when the outline continues onto a slanted side at `depth = start`).
    ///
    /// On a hole's edge, the hole's loop is followed (see [`edge_loop`]). The outline is followed only
    /// while it runs into the panel: where it turns along the edge or back out before the line, the
    /// end is as far along as it got, which at a rounded inside corner is the edge's own end (#43317).
    /// `None` at an end beside a straight edge that is square, leaves outward, reaches
    /// `depth = start` or ends a set-back flange's strip (see `is_set_back_end`, #34074), where the
    /// bend starts on the edge, or where the outline beside a rounded corner doesn't cross the line
    /// on lines and arcs.
    fn round_ends(&self, i: usize, (a, b, d): (Vec2, Vec2, Vec2), start: f64, sharp: f64) -> (Option<(f64, f64, f64)>, Option<(f64, f64, f64)>) {
        let Some(panel) = self.sheet.panels.get(i) else { return (None, None) };
        let segs = &edge_loop(&panel.region, a, b).segs;
        let n = segs.len();
        let k = segs.iter().position(|s| matches!(*s, Seg2::Line { a: x, b: y } if x.dist(a) <= 1e-9 && y.dist(b) <= 1e-9));
        let Some(k) = k.filter(|_| start > 1e-9) else { return (None, None) };
        let inward = d.perp();
        let depth = |p: Vec2| (p - a).dot(inward);
        let along = |p: Vec2| (p - a).dot(d);
        let slant_of = |x: Vec2, y: Vec2| -> f64 {
            let len = x.dist(y);
            let dy = depth(x) - depth(y);
            if !(len > 0.0) || dy.abs() < 0.1 * len { 0.0 } else { (along(y) - along(x)) / dy }
        };
        // Where segment `s` meets the line: its parameter there, and the point.
        let meets = |s: &Seg2| -> Vec<(f64, Vec2)> {
            match *s {
                Seg2::Line { a: x, b: y } => {
                    let (dx, dy) = (depth(x), depth(y));
                    if (dy - dx).abs() <= 1e-12 {
                        return Vec::new();
                    }
                    let t = (start - dx) / (dy - dx);
                    if (0.0..=1.0).contains(&t) { vec![(t, x.lerp(y, t))] } else { Vec::new() }
                }
                Seg2::Arc { center, radius, start: from, sweep } => {
                    // cos(θ − φ) = c, φ the way inward.
                    let c = (start - depth(center)) / radius;
                    if !(-1.0..=1.0).contains(&c) {
                        return Vec::new();
                    }
                    let phi = inward.y.det_atan2(inward.x);
                    [phi + c.det_acos(), phi - c.det_acos()]
                        .into_iter()
                        .map(|th| Vec2::new(th.det_cos(), th.det_sin()))
                        .filter(|&v| crate::sheet_surface_cuts::on_arc(v, from, sweep))
                        .map(|v| {
                            let t = ((v.y.det_atan2(v.x) - from) * sweep.signum()).rem_euclid(std::f64::consts::TAU) / sweep.abs();
                            (t.min(1.0), center + v * radius)
                        })
                        .collect()
                }
                _ => Vec::new(),
            }
        };
        // From the end round the outline: back along the segments before the edge, or on along
        // those after it; the first crossing as walked.
        let walk = |end: Vec2, back: bool| -> Option<(f64, f64, f64)> {
            let at = |m: usize| segs.get(if back { (k + n - m) % n } else { (k + m) % n });
            let end_along = along(end);
            if let Seg2::Line { a: x, b: y } = *at(1)? {
                let far = if back { x } else { y };
                let far_depth = depth(far);
                if slant_of(x, y) == 0.0 || far_depth <= 1e-9 || far_depth >= start - 1e-9 || self.is_set_back_end(i, x, y) {
                    return None;
                }
                // Short slanted straight edge entering the panel and stopping before `start`:
                // walk inward while the outline continues advancing into the panel.
                let mut corner = end;
                for m in 1..n {
                    let Some(s) = at(m) else { break };
                    match *s {
                        Seg2::Line { a: p, b: q } => {
                            let (head, tail) = if back { (q, p) } else { (p, q) };
                            let len = head.dist(tail);
                            if !(len > 0.0) || depth(tail) - depth(head) <= 0.1 * len {
                                break;
                            }
                            let hit = meets(s).into_iter().min_by(|u, v| if back { v.0.total_cmp(&u.0) } else { u.0.total_cmp(&v.0) });
                            if let Some((_, pt)) = hit {
                                let k_hit = slant_of(p, q);
                                let off = along(pt) - end_along;
                                return Some((off + k_hit * sharp, off + k_hit * start, k_hit));
                            }
                            corner = tail;
                        }
                        Seg2::Arc { .. } => {
                            let hit = meets(s).into_iter().min_by(|u, v| if back { v.0.total_cmp(&u.0) } else { u.0.total_cmp(&v.0) });
                            if let Some((_, pt)) = hit {
                                let off = along(pt) - end_along;
                                return Some((off, off, 0.0));
                            }
                            let tail = if back { s.start() } else { s.end() };
                            if depth(tail) > depth(corner) + 1e-9 {
                                corner = tail;
                            } else {
                                break;
                            }
                        }
                        _ => break,
                    }
                }
                let off = along(corner) - end_along;
                return Some((off, off, 0.0));
            }
            // Beside a round the bend and the flange end square across from `p`.
            let square_at = |p: Vec2| {
                let off = along(p) - end_along;
                Some((off, off, 0.0))
            };
            let mut deepest = end;
            for m in 1..n {
                let s = at(m)?;
                if !matches!(s, Seg2::Line { .. } | Seg2::Arc { .. }) {
                    return None;
                }
                // An arc that bends out from the edge is an inside corner: the panel runs on beside
                // the edge, and the outline would be followed round all of it to the line on its
                // far side.
                if matches!(s, Seg2::Arc { .. }) && depth(s.point_at(0.5)) < -1e-9 {
                    return square_at(deepest);
                }
                let hit = meets(s).into_iter().min_by(|x, y| if back { y.0.total_cmp(&x.0) } else { x.0.total_cmp(&y.0) });
                if let Some((_, p)) = hit {
                    return square_at(p);
                }
                // However shallow its slant, a line that runs into the panel is followed to the
                // bend's start; one that runs along the edge (to 1e-7 mm) or back out is not.
                let to = s.point_at(if back { 0.0 } else { 1.0 });
                if depth(to) <= depth(deepest) + 1e-7 {
                    return square_at(deepest);
                }
                deepest = to;
            }
            None
        };
        (walk(a, true), walk(b, false))
    }

    /// How far along the edge `a`–`b` (way `d`) of panel `i` the lines of the outline beside it
    /// run for each mm out from it, at its start and its end: 0 where they are square to it,
    /// round, or run nearly along it. An edge of a hole has the hole's edges beside it (see
    /// [`edge_loop`]). Beside the end of another flange set back there, 0 too: that line ends the
    /// strip the flange's edge moved out by, square across, and is no side of the plate to carry
    /// on (#34074). An edge inside the outline (a free stretch of a rip's edge, where the rip's
    /// lap leaves the material) has at each end the straight edge of the outline that runs across
    /// it there, where one does.
    fn edge_slants(&self, i: usize, (a, b, d): (Vec2, Vec2, Vec2)) -> (f64, f64) {
        let out = Vec2::new(d.y, -d.x);
        let Some(panel) = self.sheet.panels.get(i) else { return (0.0, 0.0) };
        let segs = &edge_loop(&panel.region, a, b).segs;
        let n = segs.len();
        let slant = |s: Option<&Seg2>| -> f64 {
            let Some(Seg2::Line { a: x, b: y }) = s.copied() else { return 0.0 };
            let Some(w) = (y - x).normalized() else { return 0.0 };
            let across = w.dot(out);
            if across.abs() < 0.1 || self.is_set_back_end(i, x, y) { 0.0 } else { w.dot(d) / across }
        };
        let Some(k) = segs.iter().position(|s| matches!(*s, Seg2::Line { a: x, b: y } if x.dist(a) <= 1e-9 && y.dist(b) <= 1e-9)) else {
            let through = |p: Vec2| {
                segs.iter()
                    .filter(|s| matches!(s, Seg2::Line { .. }) && s.point_at(s.closest_param(p).clamp(0.0, 1.0)).dist(p) <= 1e-9)
                    .map(|s| slant(Some(s)))
                    .find(|k| *k != 0.0)
                    .unwrap_or(0.0)
            };
            return (through(a), through(b));
        };
        (slant(segs.get((k + n - 1) % n)), slant(segs.get((k + 1) % n)))
    }

    /// Whether the edge `x`–`y` of panel `i` is the end of the strip an earlier flange's edge moved
    /// out by, where that flange is set back: on the panel the flange stands on, square across its
    /// bend, starting at an end of the bend's sharp that keeps its place (see `kept_ends`), and no
    /// longer than the bend's band is deep. The flange's own panel has its free side there, which
    /// is a side to carry on.
    fn is_set_back_end(&self, i: usize, x: Vec2, y: Vec2) -> bool {
        self.kept_ends.iter().any(|&(joint, at_end)| {
            let Some(Joint { a: on, kind: JointKind::Bend(bend), .. }) = self.sheet.joints.get(joint) else { return false };
            let end = on.origin + on.dir * if at_end { bend.length } else { 0.0 };
            on.panel == i
                && (end.dist(x) <= AT_SET_BACK || end.dist(y) <= AT_SET_BACK)
                && x.dist(y) <= bend.setback(self.sheet.thickness) + self.sheet.thickness
                && cad_geom::affine::directions_parallel(
                    on.dir.perp().extend(0.0).into(),
                    (y - x).extend(0.0).into(),
                    cad_geom::affine::PARALLEL_ANGLE,
                )
        })
    }

    /// A new flat panel `len` along and `depth` deep, joined to a free edge by `bend` with its
    /// anchors at `origin` along `d`: the panel's own chart puts the joint on its x axis, its
    /// material below.
    fn add_panel(&mut self, kind: &str, edge: &FreeEdge, origin: Vec2, d: Vec2, len: f64, depth: f64, bend: Bend) -> usize {
        let n = self.sheet.panels.len();
        let rect = [Vec2::new(0.0, 0.0), Vec2::new(0.0, -depth), Vec2::new(len, -depth), Vec2::new(len, 0.0)];
        let region = Region2 { outer: Loop2::polygon(&rect).ccw(), holes: Vec::new() };
        self.sheet.panels.push(Panel { name: format!("{kind} {n}"), surface: Surface::Plane, region });
        self.places.push(None);
        self.sheet.joints.push(Joint {
            a: Anchor { panel: edge.panel, origin, dir: d },
            b: Anchor { panel: n, origin: Vec2::ZERO, dir: Vec2::new(1.0, 0.0) },
            kind: JointKind::Bend(bend),
        });
        n
    }

    /// An edge flange on the free edge at `pick`: `angle` (radians, more than 0 and less than a
    /// half turn) at inside radius `radius`, its height measured from `from`, the bend placed on
    /// the edge as `position` says (as a flange-built sheet places it: inside, outside, middle,
    /// material_outside or tangent). It rises on the side of the face picked: away from the
    /// sheet's material when the pick is on the sheet's surface (as a flange-built sheet's
    /// flanges rise from its top), toward it when the pick is on the face a thickness in; `flip`
    /// turns it the other way. Where it meets another flange at a corner of the panel, the two close
    /// the corner (see [`SurfaceSheet::close_corners`]). Its bend's ends are settled when the
    /// sheet is built. The new bend's joint.
    #[allow(clippy::too_many_arguments)]
    pub fn add_flange(&mut self, pick: Vec3, height: f64, angle: f64, radius: f64, position: &str, from: HeightFrom, flip: bool) -> Result<usize> {
        let edge = self
            .free_edge_at(pick)?
            .ok_or_else(|| DocError::Invalid("pick a free edge of the sheet (one no bend, seam or cut runs along)".into()))?;
        let joint = self.add_flange_on(edge, height, angle, radius, position, from, flip)?;
        self.clear_of_neighbours(&[joint])?;
        Ok(joint)
    }

    /// [`SurfaceSheet::add_flange`] on an edge already found.
    #[allow(clippy::too_many_arguments)]
    pub fn add_flange_on(
        &mut self,
        edge: FreeEdge,
        height: f64,
        angle: f64,
        radius: f64,
        position: &str,
        from: HeightFrom,
        flip: bool,
    ) -> Result<usize> {
        let (joint, square) = self.flange_on(edge, height, angle, radius, position, from, flip)?;
        self.close_corners(joint)?;
        self.slant_open_sides(&square)?;
        Ok(joint)
    }

    /// Closes the corners of the bends `made`, a feature's flanges all added first (see
    /// [`SurfaceSheet::flange_on`]), each against the bends before it (see `close_corners`). The
    /// corners left open because closing them would overlap the flat (see [`OUTSIDE_BEND_OPEN`]),
    /// where they are in the sheet's space. Once every bend of the feature is closed, the caller
    /// gives the sides laid on square for now their slant back
    /// ([`SurfaceSheet::slant_open_sides`]).
    pub fn close_flange_corners(&mut self, made: &[usize]) -> Result<Vec<Vec3>> {
        let mut open = Vec::new();
        for &j in made {
            open.extend(self.close_corners(j)?);
        }
        Ok(open)
    }

    /// Slits the inside corners where two of `edges`, straight free edges one feature flanges
    /// together, meet: a corner of a hole, or a corner the outline turns in at (an L's), where
    /// the two flanges, each laid flat beside its edge, would run into each other (#11903). The
    /// slit runs from the corner into the panel along the corner's bisector and reaches `depth`
    /// square to either edge (past where the two bends' tangent lines on the panel cross). Each
    /// flange then has a slit beside its end, as a flat drawn with a slit from each corner of a
    /// hole has: it gives up no relief there, and its bend's end and its side follow the slit's
    /// side (see `flanges_on`), so the two flanges end on the corner's diagonal, which opens up
    /// the corner as they rise. Those sides run straight on across the bends as the sheet lies
    /// unfolded about their sharps, and a bend's metal reaches up to `spread` further out than
    /// that, toward the other flange: its outside early in its turn, and laid flat the whole
    /// flange where the allowance is longer than the setbacks either side of the sharp (the
    /// kernel's [`solidcraft_feature_sheet_metal::flat::corner_spread`]). The slit is the rule's gap wide and
    /// as much wider as takes that up, so that the two flanges are the gap apart, metal to metal,
    /// where they come closest
    /// (the kernel's [`solidcraft_feature_sheet_metal::flat::inside_corner_slit`]). A corner the panel's
    /// material fills (a corner of the outline) is closed as before (see `close_corners`). The
    /// edges as the slits leave them, in order: an end at a corner slit moves to where the slit
    /// cuts the edge's line; every other end, and an edge with neither, stays as it was.
    pub fn slit_inside_corners(&mut self, edges: &[FreeEdge], depth: f64, spread: f64) -> Result<Vec<FreeEdge>> {
        let gap = self.reliefs.gap;
        // Each inside corner two of the edges meet at, read off the panels as they are, and the
        // slit there: the panel and the slit's corners.
        let mut slits: Vec<(usize, Vec2, [Vec2; 4])> = Vec::new();
        for (i, e) in edges.iter().enumerate() {
            for f in edges.iter().skip(i + 1).filter(|f| f.panel == e.panel) {
                let shared = [(e.a, e.b), (e.b, e.a)].into_iter().find_map(|(v, from_e)| {
                    [(f.a, f.b), (f.b, f.a)].into_iter().find(|(w, _)| w.dist(v) <= AT_CORNER).map(|(_, from_f)| (v, from_e, from_f))
                });
                let Some((v, from_e, from_f)) = shared else { continue };
                if slits.iter().any(|(panel, at, _)| *panel == e.panel && at.dist(v) <= AT_CORNER) {
                    continue;
                }
                let Some(region) = self.sheet.panels.get(e.panel).map(|p| &p.region) else { continue };
                if let Some(slit) =
                    solidcraft_feature_sheet_metal::flat::inside_corner_slit(&region.outer, &region.holes, v, from_e, from_f, gap, spread, depth)
                {
                    slits.push((e.panel, v, slit));
                }
            }
        }
        let slit_at: Vec<(usize, Vec2)> = slits.iter().map(|(panel, at, _)| (*panel, *at)).collect();
        for (panel, _, corners) in slits {
            let slit = Region2 { outer: Loop2::polygon(&corners).ccw(), holes: Vec::new() };
            let Some(region) = self.sheet.panels.get(panel).map(|p| p.region.clone()) else { continue };
            let origins = self.panel_origins(panel);
            let cut = crate::sheet_surface::planar_boolean(
                &[region],
                std::slice::from_ref(&slit),
                BoolOp::Cut,
                &[origins],
                &[RegionOrigins::unknown(&slit)],
                &mut crate::sheet::FlatWork::new(),
            )?;
            match (cut.geometry.as_slice(), cut.origins.as_slice()) {
                ([one], [kept]) => self.set_panel_region(panel, one.clone(), kept.clone())?,
                _ => {
                    return err(
                        "the slit that parts two flanges at an inside corner would cut the panel apart: the corner lies too near another edge of the panel",
                    );
                }
            }
        }
        edges
            .iter()
            .map(|e| {
                let slit = |p: Vec2| slit_at.iter().any(|(panel, at)| *panel == e.panel && at.dist(p) <= AT_CORNER);
                let (at_a, at_b) = (slit(e.a), slit(e.b));
                if !(at_a || at_b) {
                    return Ok(*e);
                }
                let s = self.slit_edge(e).ok_or_else(|| DocError::Invalid("an edge to flange lies in the slit at its corner".into()))?;
                Ok(FreeEdge { a: if at_a { s.a } else { e.a }, b: if at_b { s.b } else { e.b }, ..*e })
            })
            .collect()
    }

    /// The straight stretch of free edge `e`'s panel's outline or holes that `e` lies on once
    /// the slits of [`SurfaceSheet::slit_inside_corners`] have cut it, through `e`'s middle,
    /// running its way (the kernel's [`solidcraft_feature_sheet_metal::flat::stretch_through`]).
    fn slit_edge(&self, e: &FreeEdge) -> Option<FreeEdge> {
        let region = &self.sheet.panels.get(e.panel)?.region;
        let [a, b] = solidcraft_feature_sheet_metal::flat::stretch_through(&region.outer, &region.holes, e.a, e.b)?;
        Some(FreeEdge { a, b, ..*e })
    }

    /// The flange of [`SurfaceSheet::add_flange_on`] with its corners not closed yet. A feature on
    /// several edges adds all its flanges first and then closes their corners
    /// ([`SurfaceSheet::close_flange_corners`]), so a flange that stands on another's side edge
    /// (side flanges across a bend) is there when the corner the three bends make is closed.
    /// With the flange's joint, its sides still to slant once the corners are closed (see
    /// [`SurfaceSheet::slant_open_sides`]).
    #[allow(clippy::too_many_arguments)]
    pub fn flange_on(
        &mut self,
        edge: FreeEdge,
        height: f64,
        angle: f64,
        radius: f64,
        position: &str,
        from: HeightFrom,
        flip: bool,
    ) -> Result<(usize, Vec<SquareSides>)> {
        let (made, square) =
            self.flanges_on(edge, &[(WHOLE_EDGE.0, WHOLE_EDGE.1, height, angle, flip)], radius, position, 0.0, FlangeEnds::default(), from)?;
        let joint = made.first().copied().ok_or_else(|| DocError::Invalid("the flange has no bend".into()))?;
        Ok((joint, square))
    }

    /// How far in from the end `p` of an edge of panel `panel`, which runs along `d`, its flat ends:
    /// past a bend at that end, the bend's tangent line, its setback in from the sharp the panel's
    /// outline runs to. An edge flange's set-back counts from there.
    fn bent_back(&self, panel: usize, d: Vec2, p: Vec2) -> f64 {
        let t = self.sheet.thickness;
        let joints = self.sheet.joints.iter();
        joints
            .filter_map(|j| match &j.kind {
                JointKind::Bend(bend) => [&j.a, &j.b]
                    .into_iter()
                    .filter(|an| an.panel == panel)
                    .find_map(|an| cad_geom::sketch::sine_onto_segment(p, d, an.origin, an.dir, bend.length, 1e-6))
                    .map(|sine| bend.setback(t) / sine),
                _ => None,
            })
            .fold(0.0, f64::max)
    }

    /// Flanges on stretches of the free edge `edge`, as [`SurfaceSheet::flange_on`] makes one on
    /// all of it: `runs` tile the edge in order along it, each `(from, to, height, angle, flip)`
    /// the stretch from the fraction `from` of the edge to the fraction `to`, with its own height,
    /// angle and side (`flip` as `flange_on` takes it). The fractions run from the edge's end `b`
    /// to its end `a`: with the material on their left seen from outside the sheet's surface (a
    /// panel's chart has it on the right there, its material lying on the side `u × v` points to),
    /// as a base flange's sketch outline runs, counterclockwise, seen from the sketch's side. The
    /// first run starts at 0, each next one where the one before it ends, and the last ends at 1;
    /// one run from 0 to 1 is `flange_on`'s flange. Every run is worked out on the sheet as it is,
    /// before any of them moves the edge: at an end of the edge its anchor, its strip of the edge
    /// and its flange's side end as the whole edge's would there (see `moved_ends`); where two
    /// runs meet, at a junction inside the edge, each ends square across the edge. So the panel
    /// moves by each run's own setback over that run's stretch only, and steps where their
    /// setbacks differ. The two bends at a junction butt (see [`SurfaceSheet::junctions`]): no
    /// corner is closed and no bend relief is cut there. Their corners elsewhere are not closed
    /// yet (see [`SurfaceSheet::close_flange_corners`]). The new bends' joints, in the order of
    /// `runs`, and the flanges among them laid on with square sides for now, which
    /// [`SurfaceSheet::slant_open_sides`] settles once the corners are closed. `offset` moves every
    /// bend that far out past where `position` starts it (in where negative), the panel growing,
    /// or shrinking, by the strip between.
    #[allow(clippy::too_many_arguments)]
    pub fn flanges_on(
        &mut self,
        edge: FreeEdge,
        runs: &[(f64, f64, f64, f64, bool)],
        radius: f64,
        position: &str,
        offset: f64,
        ends: FlangeEnds,
        from: HeightFrom,
    ) -> Result<(Vec<usize>, Vec<SquareSides>)> {
        self.flanges_on_checked(edge, runs, radius, position, offset, ends, from, true)
    }

    /// [`Self::flanges_on`], refusing a bend that overlaps the bend before it on the panel only
    /// when `check_overlap` is set: a flange from a profile first lays one on the whole edge to
    /// read its chart, before the stretch its own bend runs along is known.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn flanges_on_checked(
        &mut self,
        edge: FreeEdge,
        runs: &[(f64, f64, f64, f64, bool)],
        radius: f64,
        position: &str,
        offset: f64,
        ends: FlangeEnds,
        from: HeightFrom,
        check_overlap: bool,
    ) -> Result<(Vec<usize>, Vec<SquareSides>)> {
        ends.check()?;
        let ends = FlangeEnds { setback: (ends.setback.1, ends.setback.0), extension: (ends.extension.1, ends.extension.0) };
        if runs.iter().any(|&(_, _, _, angle, _)| !(angle > 1e-6 && angle <= std::f64::consts::PI - 1e-6)) {
            return err("the flange angle must be between 0 and 180°");
        }
        if !offset.is_finite() {
            return err("the flange offset must be a finite length");
        }
        if !(radius >= 0.0) {
            return err("the bend radius must not be negative");
        }
        if radius == 0.0 {
            return err(crate::sheet::KNIFE_EDGE);
        }
        let (a, b, d) = straight(&edge)?;
        let t = self.sheet.thickness;
        let out = Vec2::new(d.y, -d.x);
        // The point of the edge at the fraction `s` of it, from `b`: its ends exactly.
        let point = |s: f64| {
            if s <= WHOLE_EDGE.0 {
                b
            } else if s >= WHOLE_EDGE.1 {
                a
            } else {
                b.lerp(a, s)
            }
        };
        // The lines of the outline beside the edge, read once off the edge as drawn: a run that
        // moves its stretch of the edge cuts its corners off before the next run, or its own
        // flange, is laid on.
        let slants = self.edge_slants(edge.panel, (a, b, d));
        // On a hole's edge the flange gives up the rule's relief width at each end of the edge (a
        // corner of the hole), and its bend reliefs lie there, inside the hole beside it: cut
        // beside a bend as long as the edge, they would step the hole's sides out. Under the bend,
        // below the hole's edge, they notch the panel to their depth, as any bend relief does. An
        // end set back stands where its set-back puts it instead (see below). Where the hole's
        // side beside the edge heads away into the panel (a slit or a slot run out from the hole's
        // corner, #11903), that side parts the bend's end from the panel already: the flange gives
        // up nothing there, and its bend's end follows that side, as beside a slanted edge of an
        // outline. A square relief there would leave a sliver of the zone between the two.
        let hole = self.sheet.panels.get(edge.panel).and_then(|x| edge_hole(&x.region, a, b));
        let width = match hole {
            Some(_) if self.reliefs.width >= crate::sheet_surface_convert::MIN_RELIEF => self.reliefs.width,
            _ => 0.0,
        };
        // At each end, whether the hole's side there heads away into the panel (`out` is away
        // from its material), read where the side leaves the corner.
        let parted = match hole.map(|l| &l.segs) {
            Some(segs) if width > 0.0 => {
                let n = segs.len();
                let k = segs.iter().position(|s| matches!(*s, Seg2::Line { a: x, b: y } if x.dist(a) <= 1e-9 && y.dist(b) <= 1e-9));
                let into_panel = |s: Option<&Seg2>, corner: Vec2, from_end: bool| {
                    s.and_then(|s| (s.point_at(if from_end { 1.0 - 1e-3 } else { 1e-3 }) - corner).normalized()).is_some_and(|w| w.dot(out) < -0.1)
                };
                match k {
                    Some(k) => (into_panel(segs.get((k + n - 1) % n), a, true), into_panel(segs.get((k + 1) % n), b, false)),
                    None => (false, false),
                }
            }
            _ => (false, false),
        };
        let inset = (if parted.0 { 0.0 } else { width }, if parted.1 { 0.0 } else { width });
        let bent_back = |p: Vec2| self.bent_back(edge.panel, d, p);
        // How far in behind the edge the panel reaches at most, across its whole outline. A bend
        // starting deeper in than that would start before the sheet does: its zone would take
        // more than the panel has, and the flange would stand on a base that is not there
        // (#34690). `None` where the outline's reach cannot be told: nothing is refused then.
        let behind = self.sheet.panels.get(edge.panel).and_then(|x| solidcraft_kernel::affine::region_reach_behind(&x.region, a, out, 1e-9));
        // Each run's stretch as its bend's anchors run, from `a` to `b`: it starts at its `to`
        // (`hi`) and ends at its `from` (`lo`).
        let mut plans = Vec::with_capacity(runs.len());
        for &(lo, hi, height, angle, flip) in runs {
            if !(hi > lo) {
                return err("a segment of the edge has no length");
            }
            let half = (angle / 2.0).det_tan();
            // How far inside the edge the bend starts, as a flange-built sheet has it.
            let start = match position {
                "inside" | "" => (radius + t) * half,
                "outside" => 0.0,
                "middle" | "mid" => (radius + t) * half / 2.0,
                "material_outside" => radius * half,
                "tangent" if angle < std::f64::consts::FRAC_PI_2 => (radius + t) * angle.det_sin(),
                "tangent" => radius + t,
                other => return err(format!("unknown bend position `{other}` (inside, outside, middle, material_outside or tangent)")),
            } - offset;
            // On the side of the face picked: toward the material from the face a thickness in.
            let toward = edge.far_face != flip;
            // The panels' surface is the bend's outside where it turns toward the material: the
            // anchors mark that surface's virtual sharp, this far past the bend's start.
            let sharp = if toward { (radius + t) * half } else { radius * half };
            let leg = height - from.before_leg(angle, radius, t);
            if !(leg >= -1e-9) {
                let datum = match from {
                    HeightFrom::Outer => String::new(),
                    other => format!(" from {}", other.datum()),
                };
                return err(format!("the flange height{datum} must be at least {:.3} mm for this bend", from.before_leg(angle, radius, t)));
            }
            let by = sharp - start;
            // The anchor runs where the edge's neighbours meet its line moved to the sharp (on a
            // slanted edge, not square across from its ends); at a junction, square across from
            // the junction.
            let (p, q) = self.moved_ends(edge.panel, (a, b, d), by, start);
            let (r0, r1) = self.round_ends(edge.panel, (a, b, d), start, sharp);
            let run_slants = (r0.map_or(slants.0, |(_, _, k)| k), r1.map_or(slants.1, |(_, _, k)| k));
            let junction = (hi < WHOLE_EDGE.1, lo > WHOLE_EDGE.0);
            let own = FlangeEnds {
                setback: (if junction.0 { 0.0 } else { ends.setback.0 }, if junction.1 { 0.0 } else { ends.setback.1 }),
                extension: (if junction.0 { 0.0 } else { ends.extension.0 }, if junction.1 { 0.0 } else { ends.extension.1 }),
            };
            let set = (own.setback.0 > 0.0, own.setback.1 > 0.0);
            let (x0, x1) = (
                if set.0 { a + d * (own.setback.0 + bent_back(a)) } else { point(hi) },
                if set.1 { b - d * (own.setback.1 + bent_back(b)) } else { point(lo) },
            );
            // An end at a junction or set back ends square across the edge there; any other end
            // on a hole's edge gives up the relief width at the hole's corner (`inset`).
            let cut = (junction.0 || set.0, junction.1 || set.1);
            let mut anchor = (if cut.0 { x0 + out * by } else { p + d * inset.0 }, if cut.1 { x1 + out * by } else { q - d * inset.1 });
            let mut strip = (
                if cut.0 { x0 } else { a + d * (r0.map_or(0.0, |(_, so, _)| so) + inset.0) },
                if cut.1 { x1 } else { b + d * (r1.map_or(0.0, |(_, so, _)| so) - inset.1) },
            );
            let mut square_end = junction;
            // An edge moved out to its sharp, at an end where a straight rip of the panel ends (a
            // mitred corner whose rip runs up the panel's side to this edge): the rip's lap takes
            // the side back from the rip's edge, so the strip and the bend start on the lap's
            // inner line, as they do on a side set back past a shorter rip. Started on the rip's
            // edge, the strip would add metal past the rip's end, which no cut takes, under the
            // bend's end (#23534). A set-back there shorter than the lap starts on the lap's
            // line too; a longer one keeps its own place.
            let past_rip = |at: Vec2, into: Vec2| -> f64 {
                let mut most: f64 = 0.0;
                for joint in &self.sheet.joints {
                    let JointKind::Rip(rip) = &joint.kind else { continue };
                    for (on, on_a) in [(&joint.a, true), (&joint.b, false)] {
                        let Some(band) = lap_band(rip, on_a, t).filter(|band| on.panel == edge.panel && band.cut.is_finite() && band.cut > ON_LAP)
                        else {
                            continue;
                        };
                        let ends = [band.start, band.start + band.way * band.length];
                        if !(ends.iter().any(|e| e.dist(at) <= ON_LAP) && band.into.dot(into) > 0.0) {
                            continue;
                        }
                        if let Some(x) = cross_lines((at, d), (band.inner(0.0), band.way)) {
                            most = most.max((x - at).dot(into));
                        }
                    }
                }
                most
            };
            if by > 1e-9 {
                let (s0, s1) = (
                    if junction.0 { 0.0 } else { (past_rip(a, d) - if set.0 { own.setback.0 + bent_back(a) } else { 0.0 }).max(0.0) },
                    if junction.1 { 0.0 } else { (past_rip(b, -d) - if set.1 { own.setback.1 + bent_back(b) } else { 0.0 }).max(0.0) },
                );
                anchor = (anchor.0 + d * s0, anchor.1 - d * s1);
                strip = (strip.0 + d * s0, strip.1 - d * s1);
            }
            // A flange turning away from an existing bend at an end of this edge cannot close a
            // corner with it and must not run into its bend zone (#23366): stop this run at the
            // existing bend's tangent line on the panel, clear of its zone across the whole width
            // of this bend's own band, with a square end there.
            let edge_len = a.dist(b);
            let anchor_base = a + out * by;
            let band_lines = [a, anchor_base, anchor_base + d.perp() * sharp];
            for joint in &self.sheet.joints {
                let JointKind::Bend(ob) = &joint.kind else { continue };
                if ob.datum != Datum::Sharp || ob.toward_material == toward {
                    continue;
                }
                let (on_q, side_q) = if joint.a.panel == edge.panel {
                    (joint.a, 1.0)
                } else if joint.b.panel == edge.panel {
                    (joint.b, -1.0)
                } else {
                    continue;
                };
                let Some(c_edge) = cross_lines((a, d), (on_q.origin, on_q.dir)) else { continue };
                let reach = (ob.radius + t) * (ob.angle / 2.0).det_tan() + (radius + t) * half + t;
                let s_edge = (c_edge - a).dot(d);
                let at_start = s_edge < edge_len / 2.0;
                let e_edge = if at_start { 0.0 } else { edge_len };
                if (s_edge - e_edge).abs() > reach {
                    continue;
                }
                let in_q = on_q.dir.perp() * side_q;
                let sharp_q = (on_q.origin, on_q.dir);
                let tan_q = (on_q.origin + in_q * ob.setback(t), on_q.dir);
                let (mut q_min, mut q_max) = (f64::INFINITY, f64::NEG_INFINITY);
                for &orig in &band_lines {
                    for line_q in [sharp_q, tan_q] {
                        if let Some(h) = cross_lines((orig, d), line_q) {
                            let q = (h - on_q.origin).dot(on_q.dir);
                            q_min = q_min.min(q);
                            q_max = q_max.max(q);
                        }
                    }
                }
                if q_max <= -1e-6 || q_min >= ob.length + 1e-6 {
                    continue;
                }
                let s_q = (c_edge - on_q.origin).dot(on_q.dir);
                let e_q = if s_q < ob.length / 2.0 { 0.0 } else { ob.length };
                let into_self = if at_start { d } else { -d };
                let into_other = if e_q == 0.0 { on_q.dir } else { -on_q.dir };
                if !(into_other.dot(d.perp()) > 1e-9 && into_self.dot(in_q) > 1e-9) {
                    continue;
                }
                let hits = band_lines.iter().filter_map(|&orig| cross_lines((orig, d), tan_q).map(|h| (h - orig).dot(d)));
                if at_start {
                    let Some(s_cut) = hits.reduce(f64::max) else { continue };
                    if s_cut > (anchor.0 - anchor_base).dot(d) + 1e-9 {
                        anchor.0 = anchor_base + d * s_cut;
                        square_end.0 = true;
                    }
                    if s_cut > (strip.0 - a).dot(d) + 1e-9 {
                        strip.0 = a + d * s_cut;
                    }
                } else {
                    let Some(s_cut) = hits.reduce(f64::min) else { continue };
                    if s_cut < (anchor.1 - anchor_base).dot(d) - 1e-9 {
                        anchor.1 = anchor_base + d * s_cut;
                        square_end.1 = true;
                    }
                    if s_cut < (strip.1 - a).dot(d) - 1e-9 {
                        strip.1 = a + d * s_cut;
                    }
                }
            }
            // On the far edge of a flange, the bend before it took its own setback off the
            // panel's flat: beside it, this bend must start within what is left, or the two
            // overlap (#28156). Only the stretch this bend runs along counts, its ends set back.
            if check_overlap
                && let Some(room) = self.flat_past_parallel_bend(edge.panel, (anchor.0 - out * by, anchor.1 - out * by))
                && start > room + ROUNDED_SIZE
            {
                // Rounded up, so that a part made that much wider has room.
                let lacks = ((start - room) * 1e3 - 1e-6).ceil() / 1e3;
                return err(format!(
                    "the bend starts {start:.3} mm in from the edge, but the panel is flat for only {room:.3} mm past the bend before it, so the two bends would overlap: make the part between the two bends at least {lacks:.3} mm wider"
                ));
            }
            // The bend's tangent line on the panel lies `start` in from the edge (its sharp `by`
            // out from the edge, less `sharp`): the panel must reach that far behind the edge.
            // Asked last: beside a bend, the overlap above says how much wider the part must be.
            if let Some(deep) = behind
                && deep < start - 1e-6
            {
                return err(format!(
                    "the sheet must reach at least {start:.3} mm in from the edge for this bend to start on it: it reaches {deep:.3} mm"
                ));
            }
            plans.push(FlangeRun { angle, ends: own, toward, sharp, leg, by, junction: square_end, anchor, strip, slants: run_slants });
        }
        if inset.0.max(inset.1) > 0.0 && plans.iter().any(|run| (run.anchor.1 - run.anchor.0).dot(d) <= 1e-9) {
            return err(format!(
                "a flange on a hole's edge gives up the bend relief's width, {width:.3} mm, at each corner of the hole: this edge, {:.3} mm long, leaves it no width",
                a.dist(b)
            ));
        }
        for run in &plans {
            let (origin, to) = run.anchor;
            if !((to - origin).dot(d) > 1e-9) {
                return err("the edge's neighbours leave its flange no length at its bend");
            }
        }
        let mut made = Vec::with_capacity(plans.len());
        let mut square = Vec::new();
        for run in plans {
            let (origin, to) = run.anchor;
            let len = (to - origin).dot(d);
            // A sharp inside the edge by no more than the thickness needs no cut: the bend's band
            // runs a thickness past its anchor and takes that strip, leaving the panel's other
            // edges (and the rips along them) as they are.
            if (run.by > 0.0 || run.by < -t - 1e-9) && (run.strip.1 - run.strip.0).dot(d) > 1e-9 {
                self.move_stretch(edge.panel, run.strip, run.anchor, run.by)?;
            }
            let bend = Bend {
                angle: run.angle,
                radius,
                toward_material: run.toward,
                datum: Datum::Sharp,
                length: len,
                ends: ZoneEnds { near: (0.0, len), far: (0.0, len) },
                tails: (Tail::Keep, Tail::Keep),
                relief: (Relief::None, Relief::None),
                k_factor: None,
                keeps_overhang: [[false; 2]; 2],
            };
            // Its sides carry on the edges beside it on the part's surfaces: the plate's and the
            // flange's surfaces unfolded about the sharp, each side runs straight on from the
            // plate's, `slant` along for each mm out (square where those edges are, and at a
            // junction, where the next stretch's flange stands beside it). The bend carries them
            // through its zone; the flat follows from that, whatever its rule.
            let (k0, k1) = run.slants;
            let square_at = |end: usize| {
                let (j, s, e) = if end == 0 {
                    (run.junction.0, run.ends.setback.0, run.ends.extension.0)
                } else {
                    (run.junction.1, run.ends.setback.1, run.ends.extension.1)
                };
                j || s > 0.0 || e > 0.0
            };
            let (k0, k1) = (if square_at(0) { 0.0 } else { k0 }, if square_at(1) { 0.0 } else { k1 });
            let depth = run.leg.max(0.0) + run.sharp;
            let at = |y: f64| (-k0 * y, len - k1 * y);
            let ((p0, p1), (q0, q1)) = (at(0.0), at(-depth));
            // Sides that would cross before the flange reaches its height are laid on square for
            // now: a bend that meets the flange at a corner replaces its side there, and only a
            // side none meets is refused (see `slant_open_sides`).
            let crossing = !(p1 - p0 > 1e-9 && q1 - q0 > 1e-9);
            let (q0, q1) = if crossing { (p0, p1) } else { (q0, q1) };
            let n = self.add_panel("flange", &edge, origin, d, len, depth, bend);
            if let Some(panel) = self.sheet.panels.get_mut(n) {
                let (e0, e1) = run.ends.extension;
                let tangent = -run.sharp.min(depth);
                let mut corners = vec![Vec2::new(p0, 0.0)];
                if e0 > 0.0 {
                    corners.extend([Vec2::new(p0, tangent), Vec2::new(p0 - e0, tangent), Vec2::new(q0 - e0, -depth)]);
                } else {
                    corners.push(Vec2::new(q0, -depth));
                }
                if e1 > 0.0 {
                    corners.extend([Vec2::new(q1 + e1, -depth), Vec2::new(p1 + e1, tangent), Vec2::new(p1, tangent)]);
                } else {
                    corners.push(Vec2::new(q1, -depth));
                }
                corners.push(Vec2::new(p1, 0.0));
                panel.region = Region2 { outer: Loop2::polygon(&corners).ccw(), holes: Vec::new() };
            }
            let joint = self.sheet.joints.len() - 1;
            if crossing {
                let side = |x: f64| [Vec2::new(x, 0.0), Vec2::new(x, -depth)];
                square.push(SquareSides { joint, slants: (k0, k1), sides: [side(p0), side(p1)] });
            }
            let (s, e) = (run.ends.setback, run.ends.extension);
            self.kept_ends.extend(
                [(joint, false), (joint, true)].into_iter().filter(|&(_, end)| if end { s.1 > 0.0 || e.1 > 0.0 } else { s.0 > 0.0 || e.0 > 0.0 }),
            );
            made.push(joint);
        }
        // Where two runs meet, their bends butt: the later run's, nearer `a`, ends there, and the
        // earlier one's starts there.
        for pair in made.windows(2) {
            if let [earlier, later] = pair {
                self.junctions.push([*later, *earlier]);
            }
        }
        Ok((made, square))
    }

    /// Gives the flanges `square` laid on with square sides (see [`SquareSides`]) their sides
    /// back, once their feature's corners are closed. A side another bend met at its corner (a
    /// mitre, or a flange cut back on the outside of a bend) keeps what closing the corner made of
    /// it. A flange no other bend met at either side is refused: its sides cross, as `flanges_on`
    /// found. Every other side carries on the edge beside it again, as `flanges_on` lays it, up
    /// to the flange's far edge; where it would cross the side another bend made before it gets
    /// there, the flange is refused.
    pub fn slant_open_sides(&mut self, square: &[SquareSides]) -> Result<()> {
        for s in square {
            let Some(Joint { b: an, kind: JointKind::Bend(bend), .. }) = self.sheet.joints.get(s.joint).cloned() else { continue };
            let met = [self.side_met(an.panel, s.sides[0]), self.side_met(an.panel, s.sides[1])];
            if met == [false, false] {
                return err("the edges beside it close the flange before it reaches its height");
            }
            for (end, slant, met) in [(0.0, s.slants.0, met[0]), (bend.length, s.slants.1, met[1])] {
                if slant == 0.0 || met {
                    continue;
                }
                let Some(region) = self.sheet.panels.get(an.panel).map(|p| p.region.clone()) else { continue };
                let Some(MovedSide { region, origins, .. }) =
                    to_line(&region, self.panel_origins(an.panel), &an, -1.0, end, end, an.dir * slant - an.dir.perp(), 0.0)?
                else {
                    return err("the edges beside it close the flange before it reaches its height");
                };
                self.set_panel_region(an.panel, region, origins)?;
            }
        }
        Ok(())
    }

    /// Whether closing the corners met the side `side` (its two ends, as `flanges_on` laid it) of
    /// panel `i`: the panel's outline no longer has it, or a rip starts at its foot (a mitre that
    /// runs square up from the bend's end, where the flange's side already was).
    fn side_met(&self, i: usize, [foot, top]: [Vec2; 2]) -> bool {
        let Some(panel) = self.sheet.panels.get(i) else { return true };
        let kept = panel.region.outer.segs.iter().any(|s| matches!(*s, Seg2::Line { a, b } if (a == foot && b == top) || (a == top && b == foot)));
        let ripped = self.sheet.joints.iter().any(|j| match &j.kind {
            JointKind::Rip(r) => {
                let at = |panel: usize, edge: &[Vec2]| panel == i && edge.contains(&foot);
                at(j.a.panel, &r.edges.0) || at(j.b.panel, &r.edges.1)
            }
            _ => false,
        });
        !kept || ripped
    }

    /// Closes the corners the bend `j`, a flange's just added, makes with the other bends standing
    /// on its panel, or on a panel its panel meets at a rip (a return beside another, on two walls
    /// mitred at a corner). Two bends whose anchors cross near an end of each, at a corner the
    /// panel's material fills (on one panel; across a rip, where their lines meet in space), with
    /// their flanges rising to the same side, share that corner: their flanges' surfaces meet along
    /// the line where their planes cross. Each bend's edge then runs
    /// to the corner and each flange to that line (see `to_line`), and a rip parts the two flanges
    /// along it, as far as both reach. Whatever made the other bend (Convert, Thicken or another
    /// flange), its panel is met alike. A panel whose side at the corner is no straight edge from
    /// its bend keeps it, and the corner stays open.
    ///
    /// Three bends can meet at one corner: a wall's bend on a panel, a flange on the panel's edge
    /// beside it, and a flange on the wall's end edge (side flanges across a bend). There neither
    /// new flange is closed against the other's panel, whose side at the corner the third bend
    /// holds; the two new flanges are closed against each other, across the wall's bend, and that
    /// bend runs to the corner too. Only bends before `j` are met: a later flange of the same
    /// feature meets `j` when its own corners are closed. Two such flanges on the outside of the
    /// bend across, which part as they rise, are left open (see [`OUTSIDE_BEND_OPEN`]): the
    /// corners that are, in the sheet's space.
    fn close_corners(&mut self, j: usize) -> Result<Vec<Vec3>> {
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let places = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places)?.places;
        let (junctions, kept) = (self.junctions.clone(), self.kept_ends.clone());
        let butt =
            move |joint: usize, at_end: bool| crate::sheet_surface_convert::butts(&junctions, joint, at_end) || kept.contains(&(joint, at_end));
        let sources = self.panel_origin_seeds();
        let before = self.sheet.joints.len();
        let (open, sources) = close_corners_on(&mut self.sheet, &sources, &places, self.reliefs.gap, j, None, &butt)?;
        let mut sources = sources.into_iter();
        for i in 0..self.sheet.panels.len() {
            self.remember_panel_origins(i, sources.next().unwrap_or_default());
        }
        for rip in before..self.sheet.joints.len() {
            if let Some((other, covering)) = self.covering_wall(j, rip) {
                // Where the wall can't run on over the other's end (it would run into another
                // panel, or its side has no room), the corner stays closed as it was.
                let _ = self.set_corner_join([j, other], covering, CornerJoinKind::FullOverlap, None, None);
            }
        }
        Ok(open)
    }

    /// Where the flanges of bend `j` and of one before it, just parted by joint `rip`, stand at
    /// such different angles that one ends square to its bend and the other slanted far off that (a
    /// 45° flange beside a 90° wall): that other bend, and the one of the two whose flange has the
    /// slanted end. Cut back alike, the two would leave a slot as deep as the sheet is thick; the
    /// slanted end runs on over the other flange's instead (#34869), as a Corner's Full overlap has
    /// it. It turns on the two flanges alone, not on which was made first. A wall a conversion made
    /// keeps the corner its body had.
    fn covering_wall(&self, j: usize, rip: usize) -> Option<(usize, usize)> {
        let Some(Joint { a, b, kind: JointKind::Rip(_) }) = self.sheet.joints.get(rip) else { return None };
        let panels = [a.panel, b.panel];
        let other = (0..j).find(|&k| self.corner_panels(j, k) == Some(panels))?;
        let converted = |joint: &Joint| {
            self.sheet.panels.get(joint.b.panel).is_some_and(|panel| {
                self.recipes.iter().any(|(key, made)| key == &panel.name && matches!(made, crate::sheet_surface_convert::PanelMade::Converted { .. }))
            })
        };
        // How the corner's line on each flange lies to its bend: the sine of the angle between.
        let lean = |joint: usize, line: &Anchor| {
            let bend = self.sheet.joints.get(joint).filter(|bend| !converted(bend) && bend.b.panel == line.panel)?;
            cad_geom::sheet_corner::meeting_lean(line.dir, bend.b.dir)
        };
        let (new, old) = (lean(j, a)?, lean(other, b)?);
        if new < SLANTED_SIN && old >= SQUARE_SIN {
            Some((other, j))
        } else if old < SLANTED_SIN && new >= SQUARE_SIN {
            Some((other, other))
        } else {
            None
        }
    }

    /// A hem on the free edge at `pick`: half a turn at the edge back over the face opposite the
    /// one picked (over it when `flip`), its leg `gap` off that face (the bend's inside radius is
    /// half the gap), `length` to its outer face. The new panel's index.
    /// Folds the sheet along the line from `a` to `b` (the body's coordinates) on a face of one of
    /// its flat panels: the panel is cut in two there, its bend zone where `position` puts it from
    /// the line (`centerline`, `start`, `end` or `mould`, its outside mould line), and the side
    /// `stays` (left or right of the line as drawn, seen from the sheet's surface: see
    /// [`FoldSide`]) stays put while the other bends by `angle` at `radius`, toward the material
    /// or, `flip`, away from it, with every panel joined beyond it. The zone is the panel's own
    /// material, so the flat stays as drawn: where the outline crosses the zone on a slanted or a
    /// curved edge, the zone's end follows it, and where a rip of the panel (a wall mitred to the
    /// next) crosses the zone, it follows the rip's cut; a fold that would turn the wall into the
    /// next one is refused. What bends is what the line parts (#9245): the stretches of the line
    /// through material (its chords, ending at the outline or at a cut-out) that the drawn line
    /// touches, and as few more as it takes for each to part the panel; on the side that moves,
    /// each piece they free folds on its own bend, and a piece that still reaches across the line
    /// (a tab beside them on the same line, the plate round a tongue's slot) stays. Where that
    /// leaves the side that stays in pieces, a piece that hangs only from the bend goes with it
    /// however far back past the line's ends it reaches (a lip's wings, #20001). A fold that
    /// would leave the side that stays in pieces, or free nothing on the side that moves, is
    /// refused: the side was chosen when the fold was made ([`SurfaceSheet::fold_side`]) so that
    /// it does not, and it is never chosen again. Returns the fold's joint.
    #[allow(clippy::too_many_arguments)]
    pub fn add_fold(&mut self, a: Vec3, b: Vec3, angle: f64, radius: f64, position: &str, flip: bool, stays: FoldSide) -> Result<usize> {
        let f = self.fold_setup(a, b, angle, radius, flip)?;
        let n = if stays == FoldSide::Left { f.across } else { -f.across };
        match self.plan_fold_kept(&f, n, position)? {
            Ok(plan) => Ok(self.apply_fold(&f, plan)),
            Err(why) => err(why),
        }
    }

    /// Three 3D reference points `(mid, moving_side, bend_direction)` capturing the orientation of
    /// a fold on its panel, so Pattern and Mirror can transform them by any rigid motion or
    /// reflection and replay the fold with the matching side and bend direction (#25429).
    #[allow(clippy::too_many_arguments)]
    pub fn fold_markers(&self, a: Vec3, b: Vec3, angle: f64, radius: f64, flip: bool, stays: FoldSide) -> Result<[Vec3; 3]> {
        let f = self.fold_setup(a, b, angle, radius, flip)?;
        let mid = (f.line[0] + f.line[1]) * 0.5;
        let n = if stays == FoldSide::Left { f.across } else { -f.across };
        let z_face = f.place.inverse().point(a).z;
        Ok([
            f.place.point(Vec3::new(mid.x, mid.y, z_face)),
            f.place.point(Vec3::new(mid.x + n.x, mid.y + n.y, z_face)),
            f.place.point(Vec3::new(mid.x, mid.y, z_face + if flip { 1.0 } else { -1.0 })),
        ])
    }

    /// Replay a patterned or mirrored fold on `a`..`b`, recovering its `stays` side and `flip`
    /// from the transformed [`Self::fold_markers`] in the target panel's frame (#25429).
    #[allow(clippy::too_many_arguments)]
    pub fn add_copied_fold(&mut self, a: Vec3, b: Vec3, angle: f64, radius: f64, position: &str, markers: [Vec3; 3]) -> Result<usize> {
        let mut f = self.fold_setup(a, b, angle, radius, false)?;
        let back = f.place.inverse();
        let (qm, qn, qb) = (back.point(markers[0]), back.point(markers[1]), back.point(markers[2]));
        f.bend.toward_material = qb.z > qm.z;
        let stays = if (qn.x - qm.x) * f.across.x + (qn.y - qm.y) * f.across.y > 0.0 { FoldSide::Left } else { FoldSide::Right };
        let n = if stays == FoldSide::Left { f.across } else { -f.across };
        match self.plan_fold_kept(&f, n, position)? {
            Ok(plan) => Ok(self.apply_fold(&f, plan)),
            Err(why) => err(why),
        }
    }

    /// The plan of the fold `f` whose moving side, along `n`, is already chosen
    /// ([`Self::fold_side`]): the pieces past the line where they can be the ones that move,
    /// else those that reach back past its ends too.
    fn plan_fold_kept(&self, f: &FoldSetup, n: Vec2, position: &str) -> Result<std::result::Result<FoldPlan, &'static str>> {
        let plan = |frees: Frees| self.plan_fold(f.i, (&f.place, f.places.as_slice()), (&f.region, &f.cuts), f.line, n, &f.bend, position, frees);
        match plan(Frees::PastLine)? {
            Ok(plan) => Ok(Ok(plan)),
            Err(why) => Ok(plan(Frees::ReachingBack)?.map_err(|_| why)),
        }
    }

    /// Which side of the fold line from `a` to `b` stays put (see [`SurfaceSheet::add_fold`]),
    /// decided once, when a fold is made: the side `fixed` lies on; else the side with more of the
    /// sheet joined to it, the panel's own material there and every panel bends and seams join to
    /// the panel on that side (on a panel bent from another, the side toward that bend; on a lone
    /// panel, the larger side), a tie keeping the line's left. Where that side would fall apart
    /// (a tab on an inside edge of an L, the fixed point on the far leg), the other side's pieces
    /// the line frees fold instead: the other side is the one that stays, so long as the fixed
    /// point's material does (#639). Where neither side can move so without the fixed point's
    /// material, the side that moves may hold material that reaches back past the ends of the
    /// line (a lip whose wings hang down beside the strip that bends, the fixed point on the
    /// plate: #20001). Where the fixed point's material would move all the same (the fixed point
    /// on a tongue the line frees from the plate round it), the fold is refused.
    /// `as_before` (a fold saved before folds kept their side, with no fixed point: see
    /// `FeatureKind::SheetFold::side_as_before`) weighs the sides as the builds that saved such
    /// folds did ([`Self::held_before`]).
    #[allow(clippy::too_many_arguments)]
    pub fn fold_side(
        &self,
        a: Vec3,
        b: Vec3,
        angle: f64,
        radius: f64,
        position: &str,
        flip: bool,
        fixed: Option<Vec3>,
        as_before: bool,
    ) -> Result<FoldSide> {
        let f = self.fold_setup(a, b, angle, radius, flip)?;
        let from = f.line[0].dot(f.across);
        let fixed = fixed.map(|p| {
            let q = f.place.inverse().point(p);
            Vec2::new(q.x, q.y)
        });
        // The side that moves lies along `n` from the line.
        let moves_across = match fixed {
            Some(q) => q.dot(f.across) < from,
            None => {
                let (along, against) = self.held_beside(&f, from, as_before)?;
                along <= against
            }
        };
        let n = if moves_across { f.across } else { -f.across };
        let plan =
            |n: Vec2, frees: Frees| self.plan_fold(f.i, (&f.place, f.places.as_slice()), (&f.region, &f.cuts), f.line, n, &f.bend, position, frees);
        // Whether a plan turns the material at `q`: a piece that moves holds it, or the zone of
        // that piece's bend does.
        let turns = |plan: &FoldPlan, q: Vec2| {
            let s = q.dot(plan.n) - plan.s0;
            plan.moves.iter().any(|m| {
                let t = q.dot(plan.u) - m.start;
                crate::sheet_surface_cuts::region_holds(&m.region, q) || (s > -1e-9 && s < plan.ba + 1e-9 && t > -1e-9 && t < m.bend.length + 1e-9)
            })
        };
        let n = match plan(n, Frees::PastLine)? {
            Ok(_) => n,
            Err(why) => match plan(-n, Frees::PastLine) {
                Ok(Ok(other)) if fixed.is_none_or(|q| !turns(&other, q)) => -n,
                other => {
                    // The side that moves may reach back past the line's ends, so long as the
                    // material of the fixed point, if any, stays.
                    let holds_still =
                        |n: Vec2| -> Result<bool> { Ok(plan(n, Frees::ReachingBack)?.is_ok_and(|p| fixed.is_none_or(|q| !turns(&p, q)))) };
                    let back = holds_still(n);
                    if matches!(back, Ok(true)) {
                        n
                    } else if matches!(holds_still(-n), Ok(true)) {
                        -n
                    } else {
                        return match other {
                            // The fixed point's own side is the one that frees a piece: the other
                            // can't fold for a reason of its own, or the fold can't keep the
                            // fixed point still (it lies on a tongue the line frees).
                            Ok(Ok(_)) => back.and_then(|_| err(FOLD_FIXED_ON_FREED)),
                            // The other side would free a piece but can't fold it (a slit's end in
                            // its zone, #11903's collar tabs): its own reason says what to change,
                            // the first side's only that it can't be the one that moves.
                            Err(e) => Err(e),
                            Ok(Err(_)) => err(why),
                        };
                    }
                }
            },
        };
        // The side that stays lies against `n`; the line's left, seen from the surface (against
        // the panel's material normal), lies against `across`.
        Ok(if n.dot(f.across) > 0.0 { FoldSide::Left } else { FoldSide::Right })
    }

    /// Where a fold along the line from `a` to `b` lies when the side `stays` stays (see
    /// [`SurfaceSheet::add_fold`]): where the panel it folds lies in space, the unit vector across
    /// the line toward the side that moves, in that panel's chart, and how far the panel reaches
    /// from the line on the side that stays and on the side that moves. In place of `stays`, the
    /// fixed point, if any, that [`Self::fold_side`] picks a side by: the side it tries first.
    pub(crate) fn fold_toward(
        &self,
        (a, b): (Vec3, Vec3),
        angle: f64,
        radius: f64,
        flip: bool,
        stays: std::result::Result<FoldSide, Option<Vec3>>,
    ) -> Result<(Rigid3, Vec2, [f64; 2])> {
        let f = self.fold_setup(a, b, angle, radius, flip)?;
        let moves_across = match stays {
            Ok(side) => side == FoldSide::Left,
            Err(Some(fixed)) => {
                let q = f.place.inverse().point(fixed);
                cad_geom::sketch::width_across(f.line[0], f.line[1], Vec2::new(q.x, q.y)) < 0.0
            }
            Err(None) => {
                let (along, against) = self.held_beside(&f, cad_geom::sketch::along(f.line[0], f.across), false)?;
                along <= against
            }
        };
        let n = if moves_across { f.across } else { -f.across };
        let (from, (lo, hi)) = (cad_geom::sketch::along(f.line[0], n), extent(&f.region, n));
        Ok((f.place, n, [from - lo, hi - from]))
    }

    /// What a fold works on, whichever side stays (see [`SurfaceSheet::add_fold`]).
    fn fold_setup(&self, a: Vec3, b: Vec3, angle: f64, radius: f64, flip: bool) -> Result<FoldSetup> {
        let half_turn = std::f64::consts::PI;
        if !(angle > 1e-6 && angle <= half_turn + HALF_TURN_ROUNDING) {
            return err("the fold angle must be more than 0° and at most 180°");
        }
        let angle = angle.min(half_turn);
        if !(radius >= 0.0) {
            return err("the bend radius must not be negative");
        }
        if radius == 0.0 {
            return err(crate::sheet::KNIFE_EDGE);
        }
        let t = self.sheet.thickness;
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places)?;
        // The panel the line lies on: both its ends on one face of the panel, the line across it.
        let on_face = |z: f64| z.abs() < 1e-4 || (z - t).abs() < 1e-4;
        // Where the line lies across panels in one plane (coplanar panels side by side), the one
        // its drawn stretch crosses; which to fold is never a matter of the panels' order, so
        // more than one is refused.
        let mut found = Vec::new();
        for (i, (panel, place)) in self.sheet.panels.iter().zip(&folded.places).enumerate() {
            let (Surface::Plane, Some(place)) = (&panel.surface, place) else { continue };
            let back = place.inverse();
            let (qa, qb) = (back.point(a), back.point(b));
            if !(on_face(qa.z) && on_face(qb.z) && (qa.z - qb.z).abs() < 1e-4) {
                continue;
            }
            let (a2, b2) = (Vec2::new(qa.x, qa.y), Vec2::new(qb.x, qb.y));
            let Some(d) = (b2 - a2).normalized() else { return err("the fold line has no length") };
            if let Some((lo, hi)) = crate::sheet_surface_convert::extent_across(&panel.region, (a2, d)) {
                let drawn_across = hi >= -1e-9 && lo <= a2.dist(b2) + 1e-9;
                found.push(((i, *place, [a2, b2], d), drawn_across));
            }
        }
        if found.len() > 1 {
            found.retain(|(_, drawn_across)| *drawn_across);
        }
        let (i, place, line, d) = match found.as_slice() {
            [(one, _)] => *one,
            [] => return err("the fold line must lie on a flat face of the sheet"),
            _ => return err("not supported yet: a fold line drawn across more than one panel"),
        };
        let region = entry(&self.sheet.panels, i, "panel")?.region.clone();
        let bend = Bend {
            angle,
            radius,
            // Up from the sheet's surface, its top, as a flange rises; toward the material when
            // flipped.
            toward_material: flip,
            datum: Datum::Tangent,
            length: 0.0,
            ends: ZoneEnds { near: (0.0, 0.0), far: (0.0, 0.0) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        let flat_area = dev.panels.iter().map(|p| p.as_ref().map_or(0.0, |p| p.region.area())).collect();
        // The sheet's cuts across joints, each drawn in the chart of a panel it reaches, in this
        // panel's chart: through the flat, where every panel's chart has its place.
        let back = dev.placements.get(i).copied().flatten().map(|p| p.inverse());
        let cuts = self
            .sheet
            .cuts
            .iter()
            .filter_map(|c| match (c.panel == i, back, dev.placements.get(c.panel).copied().flatten()) {
                (true, _, _) => Some(c.region.clone()),
                (false, Some(back), Some(there)) => Some(back.region(&there.region(&c.region))),
                _ => None,
            })
            .collect();
        let piece =
            dev.pieces.into_iter().find(|piece| piece.contains(&i)).ok_or_else(|| DocError::Invalid("the panel has no sheet piece".into()))?;
        Ok(FoldSetup { i, piece, place, places: folded.places, region, cuts, line, across: d.perp(), bend, flat_area })
    }

    /// How much of the sheet lies on either side of a fold's line `x · across = from` in its
    /// panel's chart: the panel's own material there, and the flat material of every panel that
    /// bends and seams join to the panel on that side, through any panels beyond it (a rip holds
    /// nothing). Along `across` first. `as_before`: as [`Self::held_before`] weighs them.
    fn held_beside(&self, f: &FoldSetup, from: f64, as_before: bool) -> Result<(f64, f64)> {
        let n = f.across;
        // The panels joined on either side, never the fold's own.
        let joined = [1.0, -1.0].map(|sign: f64| {
            let mut queue: Vec<usize> = Vec::new();
            for joint in &self.sheet.joints {
                let length = match &joint.kind {
                    JointKind::Bend(b) => b.length,
                    JointKind::Seam => 0.0,
                    JointKind::Rip(_) => continue,
                };
                for (an, other) in [(&joint.a, joint.b.panel), (&joint.b, joint.a.panel)] {
                    let mid = an.origin + an.dir * (length / 2.0);
                    if an.panel == f.i && other != f.i && sign * (mid.dot(n) - from) > 0.0 {
                        queue.push(other);
                    }
                }
            }
            let mut reached = std::collections::BTreeSet::new();
            while let Some(p) = queue.pop() {
                if p == f.i || !reached.insert(p) {
                    continue;
                }
                for joint in self.sheet.joints.iter().filter(|j| !matches!(j.kind, JointKind::Rip(_))) {
                    if joint.a.panel == p {
                        queue.push(joint.b.panel);
                    } else if joint.b.panel == p {
                        queue.push(joint.a.panel);
                    }
                }
            }
            reached
        });
        if as_before {
            return self.held_before(f, from, &joined);
        }
        let mut held = [area(&half(&f.region, n, from)?), area(&half(&f.region, -n, -from)?)];
        for (slot, panels) in held.iter_mut().zip(&joined) {
            *slot += panels.iter().filter_map(|p| f.flat_area.get(*p)).sum::<f64>();
        }
        let [along, against] = held;
        Ok((along, against))
    }

    /// How builds before folds kept their side (format 61 and older) weighed the two sides of a
    /// fold's line with no fixed point, along `across` first, `joined` the panels joined on
    /// either side: on the sheet's first panel (its base), the panel's own outline on either
    /// side, the larger side staying; on another panel, the side the way back to the first panel
    /// leaves by (toward the panel's own bend), else its own outline as on the first.
    fn held_before(&self, f: &FoldSetup, from: f64, joined: &[std::collections::BTreeSet<usize>; 2]) -> Result<(f64, f64)> {
        let outline = Region2 { outer: f.region.outer.clone(), holes: Vec::new() };
        let own = (area(&half(&outline, f.across, from)?), area(&half(&outline, -f.across, -from)?));
        if f.i == 0 {
            return Ok(own);
        }
        Ok(match joined.each_ref().map(|panels| panels.contains(&0)) {
            [true, false] => (1.0, 0.0),
            [false, true] => (0.0, 1.0),
            _ => own,
        })
    }

    /// How a fold folds panel `i` (its region `region`, and the sheet's cuts across joints in its
    /// chart, `sheet_cuts`; where it and every panel lie in space, `at`) along `line` (in the panel's
    /// chart), the side along `n` moving: worked out before
    /// anything of the sheet changes (see [`SurfaceSheet::add_fold`]). `Ok(Err(why))` where that
    /// side can't be the one that moves, the other side perhaps can: the side that stays falls
    /// apart, or nothing on the moving side is freed (it all runs back across the line). `frees`:
    /// which pieces the line frees on the side that moves.
    #[allow(clippy::too_many_arguments)]
    fn plan_fold(
        &self,
        i: usize,
        (here, places): (&Rigid3, &[Option<Rigid3>]),
        (region, sheet_cuts): (&Region2, &[Region2]),
        line: [Vec2; 2],
        n: Vec2,
        bend: &Bend,
        position: &str,
        frees: Frees,
    ) -> Result<std::result::Result<FoldPlan, &'static str>> {
        let planned = self.plan_fold_drawn(i, (here, places), (region, sheet_cuts), line, n, bend, position, frees);
        // A round-ended notch can connect the zone while separating the material beyond it
        // (#18560). Close its mouth for the panel/joint recipe, then keep the original notch
        // as a cross-joint cut: the rebuilt surface model cuts it from panels and bends alike.
        // A notch whose round end lies inside the zone leaves a chord with a piece on each side
        // of it beyond the line, joined through the zone under the notch's end: the chord rule
        // refuses that as material running round, which is the case this path closes.
        if !matches!(&planned, Err(DocError::Invalid(m)) if m.starts_with(FOLD_ROUND_MATERIAL)) {
            return planned;
        }
        let ba = bend.allowance(self.sheet.thickness, self.sheet.k_factor);
        let Some(s0) = zone_start(position, (line[0].dot(n), n), ba, bend, self.sheet.thickness, region)? else { return planned };
        let Some((outer, origins, notches)) = notches_across(&region.outer, self.panel_origins(i), n, s0, ba) else { return planned };
        // Closing a notch must not also fold tabs the drawn line did not reach.
        let parts = band(&Region2 { outer: region.outer.clone(), holes: Vec::new() }, n, s0, s0 + ba)?;
        let u = n.perp();
        let (a, b) = (line[0].dot(u), line[1].dot(u));
        if parts.len() > 1
            && parts.iter().any(|p| {
                let (lo, hi) = extent(p, u);
                hi.min(a.max(b)) - lo.max(a.min(b)) <= 1e-6
            })
        {
            return planned;
        }
        let closed = Region2 { outer, holes: region.holes.clone() };
        match self.plan_fold_outline(i, (here, places), (&closed, sheet_cuts), origins, line, n, bend, position, frees)? {
            Ok(mut plan) => {
                plan.cuts.extend(notches.into_iter().map(|outer| Region2 { outer, holes: Vec::new() }));
                Ok(Ok(plan))
            }
            Err(_) => planned,
        }
    }

    /// The fold planned for `line` as drawn; where that can't be made, for the line pulled in
    /// from each end by a hair. A line drawn exactly to the far edges of the cut-outs at its ends
    /// (across a tongue, from one side of its slot to the other) also touches the material past
    /// them, which the fold then takes (its chords touch the line); pulled in, it crosses only
    /// the tongue.
    #[allow(clippy::too_many_arguments)]
    fn plan_fold_drawn(
        &self,
        i: usize,
        (here, places): (&Rigid3, &[Option<Rigid3>]),
        (region, sheet_cuts): (&Region2, &[Region2]),
        line: [Vec2; 2],
        n: Vec2,
        bend: &Bend,
        position: &str,
        frees: Frees,
    ) -> Result<std::result::Result<FoldPlan, &'static str>> {
        let planned = self.plan_fold_outline(i, (here, places), (region, sheet_cuts), self.panel_origins(i), line, n, bend, position, frees);
        if matches!(planned, Ok(Ok(_))) {
            return planned;
        }
        let hair = (bend.allowance(self.sheet.thickness, self.sheet.k_factor).max(self.sheet.thickness) * 1e-4).max(1e-6);
        let length = line[0].dist(line[1]);
        if length > 4.0 * hair {
            let d = (line[1] - line[0]) * (hair / length);
            let inner = [line[0] + d, line[1] - d];
            if let Ok(Ok(plan)) =
                self.plan_fold_outline(i, (here, places), (region, sheet_cuts), self.panel_origins(i), inner, n, bend, position, frees)
            {
                return Ok(Ok(plan));
            }
        }
        planned
    }

    #[allow(clippy::too_many_arguments)]
    fn plan_fold_outline(
        &self,
        i: usize,
        (here, places): (&Rigid3, &[Option<Rigid3>]),
        (region, sheet_cuts): (&Region2, &[Region2]),
        origin: RegionOrigins,
        line: [Vec2; 2],
        n: Vec2,
        bend: &Bend,
        position: &str,
        frees: Frees,
    ) -> Result<std::result::Result<FoldPlan, &'static str>> {
        let t = self.sheet.thickness;
        let ba = bend.allowance(t, self.sheet.k_factor);
        let l = line[0].dot(n);
        let Some(s0) = zone_start(position, (l, n), ba, bend, t, region)? else {
            return err(format!("unknown fold position `{position}` (centerline, start, end or mould)"));
        };
        // The zone runs from the line `x · n = s0` (on the side that stays) to `s0 + ba`; its
        // anchors run along `u`, the side that stays on their left.
        let u = n.perp();
        let tol = (ba.max(t) * 1e-6).max(1e-9);
        let side = |q: Vec2| q.dot(n) - s0;
        let moving = half(region, n, s0 + ba)?;
        if moving.is_empty() {
            return err("the fold leaves nothing on its moving side");
        }
        // The panel's material: its region less the sheet's cuts on it that reach the zone (a slot
        // cut after the base flange frees a tongue as one drawn in its sketch does). A cut clear of
        // the zone parts nothing the line crosses and stays a cut of its own, going with its piece.
        // A cut that meets one taken is taken too: a slot made of several cuts, its legs across the
        // zone and its crossbar past it, frees its tongue all the same.
        let mine: Vec<&Region2> = self.sheet.cuts.iter().filter(|c| c.panel == i).map(|c| &c.region).collect();
        let mut taken_cut: Vec<bool> = mine
            .iter()
            .map(|r| {
                let (lo, hi) = extent(r, n);
                hi > s0 + tol && lo < s0 + ba - tol
            })
            .collect();
        loop {
            let mut grew = false;
            for k in 0..mine.len() {
                if taken_cut.get(k).copied().unwrap_or(true) {
                    continue;
                }
                let Some(r) = mine.get(k) else { continue };
                for (j, other) in mine.iter().enumerate() {
                    if !taken_cut.get(j).copied().unwrap_or(false) {
                        continue;
                    }
                    let meet = solidcraft_kernel::planar_regions_boolean(&[(*r).clone()], &[(*other).clone()], BoolOp::Intersect, 1e-9)?;
                    if meet.iter().any(|g| g.area() > 0.0) {
                        if let Some(slot) = taken_cut.get_mut(k) {
                            *slot = true;
                        }
                        grew = true;
                        break;
                    }
                }
            }
            if !grew {
                break;
            }
        }
        let own_cuts: Vec<Region2> = mine.iter().zip(&taken_cut).filter(|(_, t)| **t).map(|(r, _)| (*r).clone()).collect();
        let (material, material_origins): (Vec<_>, Vec<_>) = if own_cuts.is_empty() {
            (vec![region.clone()], vec![origin])
        } else {
            let material = compose_regions(
                solidcraft_kernel::planar_regions_boolean_with_history(std::slice::from_ref(region), &own_cuts, BoolOp::Cut, 1e-9)?,
                &[origin],
                &[],
                &mut crate::sheet::FlatWork::new(),
            );
            material.geometry.into_iter().zip(material.origins).filter(|(g, _)| width(g) > SLIVER).unzip()
        };
        // 1. The chords (#9245): the material between the zone's lines, each a stretch of the
        // line through material, ending where the material ends, at the outline or at a cut-out
        // across the zone. A piece of no width, where an edge of the panel runs along a line of
        // the zone, is none.
        // The outline's band first, its cut-outs taken from it after: a cut-out's curve grazing
        // a line of the zone is then cut from a strip, which the planar booleans take more surely
        // than a strip cut from a panel with that curve in it.
        let outline_band = band(&Region2 { outer: region.outer.clone(), holes: Vec::new() }, n, s0, s0 + ba)?;
        let cut_outs: Vec<Region2> = region
            .holes
            .iter()
            .map(|h| Region2 { outer: Loop2 { segs: h.segs.iter().rev().map(Seg2::reversed).collect() }.ccw(), holes: Vec::new() })
            .chain(own_cuts.iter().cloned())
            .collect();
        let chords: Vec<Region2> =
            if cut_outs.is_empty() { outline_band } else { solidcraft_kernel::planar_regions_boolean(&outline_band, &cut_outs, BoolOp::Cut, 1e-9)? }
                .into_iter()
                .filter(|p| {
                    let (lo, hi) = extent(p, n);
                    hi - lo > tol
                })
                .collect();
        if chords.is_empty() {
            return err("the fold's bend zone runs off its panel");
        }
        // Which of the zone's lines a piece's edges lie on, to a looser rounding than the rest: a
        // cut-out grazing a line by a few microns leaves the edge on it in two, not off it.
        let on_tol = (ba * 1e-4).max(tol);
        let near: Vec<Vec<(f64, f64)>> = chords.iter().map(|p| edges_on(p, (n, u), s0, on_tol)).collect();
        let far: Vec<Vec<(f64, f64)>> = chords.iter().map(|p| edges_on(p, (n, u), s0 + ba, on_tol)).collect();
        // A piece of the zone's material that only one side of it holds (a tongue's tip inside the
        // zone, a sliver between two cut-outs meeting on the line) crosses no stretch of the line:
        // it is no chord. It stays with what holds it, or lies in the zone of a bend either side of
        // it.
        let crosses: Vec<bool> = near.iter().zip(&far).map(|(a, b)| !a.is_empty() && !b.is_empty()).collect();
        let is_chord = |c: usize| crosses.get(c).copied().unwrap_or(false);
        if !(0..chords.len()).any(is_chord) {
            return err("not supported yet: material in the fold's bend zone that only one side of the bend holds");
        }
        let spans: Vec<(f64, f64)> = chords.iter().map(|p| extent(p, u)).collect();
        // 2. The chords the drawn stretch touches are picked, each whole: by where each crosses the
        // line itself (in the zone, where the line lies on one of its edges), not by its reach over
        // the zone, which a slanted cut-out widens.
        let drawn = {
            let (p, q) = (line[0].dot(u), line[1].dot(u));
            (p.min(q), p.max(q))
        };
        let level = {
            let l = line[0].dot(n);
            if l > s0 + tol && l < s0 + ba - tol { l } else { s0 + ba / 2.0 }
        };
        // A line on one of the zone's edges (a fold at its `start` or `end`) reads where each chord
        // meets that edge, not the zone's middle, which a slanted cut-out shifts along the line.
        let edge = {
            let l = line[0].dot(n);
            if (l - s0).abs() <= tol {
                Some(&near)
            } else if (l - s0 - ba).abs() <= tol {
                Some(&far)
            } else {
                None
            }
        };
        let on_line: Vec<Option<(f64, f64)>> = chords
            .iter()
            .enumerate()
            .map(|(c, ch)| {
                if !is_chord(c) {
                    return None;
                }
                match edge.and_then(|e| e.get(c)) {
                    Some(es) => es.iter().fold(None, |acc: Option<(f64, f64)>, &(a, b)| Some(acc.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b))))),
                    None => crate::sheet_surface_convert::extent_across(ch, (n * level, u)),
                }
            })
            .collect();
        let gap_of = |s: (f64, f64)| (s.0 - drawn.1).max(drawn.0 - s.1).max(0.0);
        let gap = |c: usize| on_line.get(c).copied().flatten().map_or(f64::INFINITY, gap_of);
        let mut picked: Vec<bool> = (0..chords.len()).map(|c| gap(c) <= tol).collect();
        // A line drawn wholly inside a cut-out on it, between two chords (along a slit that
        // relieves the bend, the material bending at the bridges past its ends), takes the chords
        // either side of it. One drawn off the panel takes nothing.
        if !picked.contains(&true) {
            let at = |c: usize| on_line.get(c).copied().flatten();
            let before = (0..chords.len())
                .filter_map(|c| at(c).filter(|s| s.1 <= drawn.0 + tol).map(|s| (c, s.1)))
                .max_by(|x, y| x.1.total_cmp(&y.1))
                .map(|(c, _)| c);
            let after = (0..chords.len())
                .filter_map(|c| at(c).filter(|s| s.0 >= drawn.1 - tol).map(|s| (c, s.0)))
                .min_by(|x, y| x.1.total_cmp(&y.1))
                .map(|(c, _)| c);
            let mid = n * level + u * ((drawn.0 + drawn.1) / 2.0);
            let inside = crate::sheet_surface_cuts::region_holds(&Region2 { outer: region.outer.clone(), holes: Vec::new() }, mid);
            if let (true, Some(b), Some(a)) = (inside, before, after) {
                for c in [b, a] {
                    if let Some(slot) = picked.get_mut(c) {
                        *slot = true;
                    }
                }
            }
        }
        if !picked.contains(&true) {
            return err("the fold's line as drawn crosses no material of its panel");
        }
        // Where along the line as drawn a chord starts (from its first point to its second), never
        // as the planar booleans list them.
        let way = line[1] - line[0];
        let along_way = |c: usize| spans.get(c).map_or(f64::INFINITY, |s| if way.dot(u) >= 0.0 { s.0 } else { -s.1 });
        // 3. Each picked chord must part the panel: a different piece on each of its sides. Where
        // one doesn't (the material runs round a cut-out from one side of it to the other), the
        // bend carries on along the line, taking as few more chords as it needs, the nearest first,
        // then the first along the line. With every chord taken the line parts the panel, so a
        // fold never fails here. Which chords part is read off the pieces left with every chord
        // cut, once: a chord not taken joins the pieces on its two sides again.
        let touching = |pieces: &[Region2], edges: &[(f64, f64)], level: f64| -> Vec<usize> {
            (0..pieces.len()).filter(|k| pieces.get(*k).is_some_and(|g| overlap(edges, &edges_on_any(g, (n, u), level, tol), tol))).collect()
        };
        let all_cut = compose_regions(
            solidcraft_kernel::planar_regions_boolean_with_history(&material, &chords, BoolOp::Cut, 1e-9)?,
            &material_origins,
            &[],
            &mut crate::sheet::FlatWork::new(),
        );
        let (all_cut, all_cut_origins): (Vec<_>, Vec<_>) =
            all_cut.geometry.into_iter().zip(all_cut.origins).filter(|(g, _)| width(g) > SLIVER).unzip();
        let all_sides: Vec<(Vec<usize>, Vec<usize>)> = (0..chords.len())
            .map(|c| match (near.get(c), far.get(c)) {
                (Some(nc), Some(fc)) => (touching(&all_cut, nc, s0), touching(&all_cut, fc, s0 + ba)),
                _ => (Vec::new(), Vec::new()),
            })
            .collect();
        let parts = |taken: &[bool]| -> bool {
            let mut root: Vec<usize> = (0..all_cut.len()).collect();
            fn find(root: &mut [usize], mut x: usize) -> usize {
                while let Some(&up) = root.get(x) {
                    if up == x {
                        break;
                    }
                    let upper = root.get(up).copied().unwrap_or(up);
                    if let Some(slot) = root.get_mut(x) {
                        *slot = upper;
                    }
                    x = up;
                }
                x
            }
            for (c, (below, beyond)) in all_sides.iter().enumerate() {
                if taken.get(c).copied().unwrap_or(false) {
                    continue;
                }
                let mut joined = below.iter().chain(beyond);
                if let Some(&first) = joined.next() {
                    for &k in joined {
                        let (x, y) = (find(&mut root, first), find(&mut root, k));
                        if let Some(slot) = root.get_mut(x) {
                            *slot = y;
                        }
                    }
                }
            }
            all_sides.iter().enumerate().filter(|(c, _)| taken.get(*c).copied().unwrap_or(false)).all(|(_, (below, beyond))| {
                let below: Vec<usize> = below.iter().map(|k| find(&mut root, *k)).collect();
                !below.is_empty() && !beyond.is_empty() && beyond.iter().all(|k| !below.contains(&find(&mut root, *k)))
            })
        };
        let taken: Option<Vec<bool>> = if parts(&picked) {
            Some(picked.clone())
        } else {
            let mut rest: Vec<usize> = (0..chords.len()).filter(|c| is_chord(*c) && !picked.get(*c).copied().unwrap_or(true)).collect();
            let near_first = |x: &usize, y: &usize| gap(*x).total_cmp(&gap(*y)).then(along_way(*x).total_cmp(&along_way(*y)));
            rest.sort_by(near_first);
            // The sets of more chords to try, fewest first, then nearest, then first along the
            // line; past a few chords, the nearest one, two, ... of them.
            let with = |set: &[usize]| {
                let mut more = picked.clone();
                for c in set {
                    if let Some(slot) = more.get_mut(*c) {
                        *slot = true;
                    }
                }
                more
            };
            let reach = |set: &Vec<usize>| set.iter().map(|c| gap(*c)).sum::<f64>();
            let first_along = |set: &Vec<usize>| set.iter().map(|c| along_way(*c)).fold(f64::INFINITY, f64::min);
            let mut found = None;
            if rest.len() <= MOST_CHORDS_TRIED {
                // Size by size, each size's sets made only when the smaller ones have all failed.
                for size in 1..=rest.len() {
                    let mut sets: Vec<Vec<usize>> = Vec::new();
                    let mut pick: Vec<usize> = (0..size).collect();
                    loop {
                        sets.push(pick.iter().filter_map(|k| rest.get(*k).copied()).collect());
                        // The next `size` of `rest.len()` in order, the last place that can move
                        // moving on and those after it following it.
                        let Some(i) = (0..size).rev().find(|&i| pick.get(i).is_some_and(|&v| v < rest.len() - size + i)) else { break };
                        let start = pick.get(i).copied().unwrap_or(0) + 1;
                        for (k, slot) in pick.iter_mut().enumerate().skip(i) {
                            *slot = start + (k - i);
                        }
                    }
                    sets.sort_by(|a, b| reach(a).total_cmp(&reach(b)).then(first_along(a).total_cmp(&first_along(b))));
                    if let Some(set) = sets.iter().find(|set| parts(&with(set))) {
                        found = Some(with(set));
                        break;
                    }
                }
            } else {
                // The nearest one, two, ... until they part the panel; then each of them, farthest
                // first, left out again where the panel parts without it, so that no chord bends
                // that the parting doesn't need (a tab beside the line nearer than the chord that
                // frees the piece).
                found = (1..=rest.len()).map(|k| (k, with(&rest.iter().take(k).copied().collect::<Vec<_>>()))).find(|(_, more)| parts(more)).map(
                    |(k, mut more)| {
                        for c in rest.iter().take(k).rev() {
                            if let Some(slot) = more.get_mut(*c) {
                                *slot = false;
                            }
                            if !parts(&more)
                                && let Some(slot) = more.get_mut(*c)
                            {
                                *slot = true;
                            }
                        }
                        more
                    },
                );
            }
            found
        };
        let Some(taken) = taken else {
            return err("not supported yet: a fold line that doesn't part its panel");
        };
        // The panel cut along the chords taken, and the zone's other material lying between two of
        // them or beside one along the line (it lies in that bend's zone): its pieces, and each
        // chord's sides among them.
        let taken_spans: Vec<(f64, f64)> = spans.iter().zip(&taken).filter(|(_, t)| **t).map(|(s, _)| *s).collect();
        let into_zone: Vec<bool> = (0..chords.len())
            .map(|c| {
                taken.get(c).copied().unwrap_or(false)
                    || (!is_chord(c)
                        && spans.get(c).is_some_and(|s| {
                            let beside = taken_spans.iter().any(|t| t.0 < s.1 - tol && t.1 > s.0 + tol);
                            let between = taken_spans.iter().any(|t| t.1 <= s.0 + tol) && taken_spans.iter().any(|t| t.0 >= s.1 - tol);
                            beside || between
                        }))
            })
            .collect();
        let cut: Vec<Region2> = chords.iter().zip(&into_zone).filter(|(_, p)| **p).map(|(c, _)| c.clone()).collect();
        let (pieces, piece_origins): (Vec<Region2>, Vec<RegionOrigins>) = if into_zone.iter().all(|t| *t) {
            (all_cut.clone(), all_cut_origins)
        } else {
            let result = compose_regions(
                solidcraft_kernel::planar_regions_boolean_with_history(&material, &cut, BoolOp::Cut, 1e-9)?,
                &material_origins,
                &[],
                &mut crate::sheet::FlatWork::new(),
            );
            result.geometry.into_iter().zip(result.origins).filter(|(g, _)| width(g) > SLIVER).unzip()
        };
        let sides: Vec<(Vec<usize>, Vec<usize>)> = (0..chords.len())
            .map(|c| match (taken.get(c).copied().unwrap_or(false), near.get(c), far.get(c)) {
                (true, Some(nc), Some(fc)) => (touching(&pieces, nc, s0), touching(&pieces, fc, s0 + ba)),
                _ => (Vec::new(), Vec::new()),
            })
            .collect();
        if sides
            .iter()
            .zip(&taken)
            .any(|((below, beyond), t)| *t && (below.is_empty() || beyond.is_empty() || below.iter().any(|k| beyond.contains(k))))
        {
            return err("not supported yet: a fold line that doesn't part its panel");
        }
        // A corner of the material inside the bend zone, within the chords `of` reach (a fold right
        // at a tab's root, or at a slot's end): the zone would not be a strip of the panel, and the
        // material beside it would be lost. Named nearest the middle of the line, of two as near
        // (a tab's root) the first along the line as drawn, with how far the line has to move to
        // clear them all.
        // With `cut_outs`, the corners of the panel's cut-outs too: only where a cut-out ends
        // inside the zone and leaves two pieces beyond a chord; a cut-out crossing a zone that bends
        // is cut from it, as the outline past a slanted end is.
        let outline = outline_corners(&region.outer);
        let corner_error = |of: &[usize], cut_outs: bool| -> Option<String> {
            let folds = |q: Vec2| of.iter().any(|c| spans.get(*c).is_some_and(|s| q.dot(u) >= s.0 - tol && q.dot(u) <= s.1 + tol));
            let mut all = outline.clone();
            if cut_outs {
                all.extend(material.iter().flat_map(|m| std::iter::once(&m.outer).chain(&m.holes)).flat_map(outline_corners));
            }
            let mut corners: Vec<(Vec2, f64)> = Vec::new();
            for c in all {
                let sc = side(c);
                if sc > 1e-6 && sc < ba - 1e-6 && folds(c) && !corners.iter().any(|(q, _)| q.dist(c) <= tol) {
                    corners.push((c, sc));
                }
            }
            let mid = Vec2::new((line[0].x + line[1].x) / 2.0, (line[0].y + line[1].y) / 2.0);
            let nearest = corners.iter().min_by(|x, y| {
                let (dx, dy) = (x.0.dist(mid), y.0.dist(mid));
                if (dx - dy).abs() <= tol { x.0.dot(way).total_cmp(&y.0.dot(way)) } else { dx.total_cmp(&dy) }
            });
            nearest.map(|&(c, _)| {
                let to_fold = corners.iter().fold(0.0_f64, |m, (_, s)| m.max(*s));
                let to_stay = corners.iter().fold(0.0_f64, |m, (_, s)| m.max(ba - *s));
                // Where it lies on the sheet's surface.
                let w = here.point(Vec3::new(c.x, c.y, 0.0));
                let of = if outline.iter().any(|q| q.dist(c) <= tol) { "the sheet's outline" } else { "a cut-out" };
                // A chord spanning the opening cannot carry both pieces. Round up
                // so that moving by the printed distance clears the corner.
                if cut_outs {
                    let clearance = (to_stay * 1000.0).ceil() / 1000.0;
                    let advice = match solidcraft_kernel::affine::region_extent_along(region, n, tol) {
                        Some((edge, _)) if s0 - clearance > edge + tol => {
                            format!("To clear the opening, move the fold line at least {clearance:.3} mm toward the side that stays")
                        }
                        Some(_) => "There is too little room for the bend between the opening and the fixed edge".to_owned(),
                        None => "Move the fold line clear of the opening".to_owned(),
                    };
                    return format!(
                        "the bend zone ({ba:.3} mm wide) reaches a corner of {of} at ({:.3}, {:.3}, {:.3}). \
                         One bend reaches separate pieces on the moving side. {advice}",
                        w.x, w.y, w.z
                    );
                }
                format!(
                    "the bend zone ({ba:.3} mm wide) reaches a corner of {of} at ({:.3}, {:.3}, {:.3}): \
                     move the fold line at least {to_fold:.3} mm toward the side that folds or {to_stay:.3} mm toward the side that stays",
                    w.x, w.y, w.z
                )
            })
        };
        // 4. The side along `n` folds: each piece freed on it (wholly past the zone) turns on its
        // own bend, along the chords taken that it hangs from; where it hangs from several, the
        // gaps between them are cut-outs across that one bend. A piece that still reaches across
        // the line stays.
        // A piece past the zone's near line that hangs only from the far side of the chords taken
        // is freed too, with its material beside the zone past the line's end (a leg that runs on
        // past its bend beside a relief notch, #6842): the notch parts it from what stays there,
        // so it turns with the rest of the piece.
        let held_below: Vec<bool> = (0..pieces.len()).map(|k| sides.iter().any(|(below, _)| below.contains(&k))).collect();
        let hung_beyond: Vec<bool> = (0..pieces.len()).map(|k| sides.iter().any(|(_, beyond)| beyond.contains(&k))).collect();
        // Where the fold may free material that reaches back past the line's ends (a lip's wings,
        // hanging down beside the strip that bends), so is a piece that hangs only from the far
        // side of the chords, however far back it reaches. The bend is then only as long as the
        // line was drawn: where the two sides also join round its end, so that it took more
        // chords to part them, none is. Nor is a ring round another piece (the plate round a
        // tongue's slot).
        let rings = |k: usize, g: &Region2| {
            g.holes.iter().any(|h| {
                let inside = Region2 { outer: h.ccw(), holes: Vec::new() };
                let within = |o: &Region2| o.outer.segs.iter().any(|s| crate::sheet_surface_cuts::region_holds(&inside, s.point_at(0.5)));
                pieces.iter().enumerate().any(|(j, o)| j != k && within(o))
            })
        };
        let reaching = frees == Frees::ReachingBack && taken == picked;
        let hangs_only = |k: usize| hung_beyond.get(k).copied().unwrap_or(false) && !held_below.get(k).copied().unwrap_or(true);
        let freed: Vec<bool> = pieces
            .iter()
            .enumerate()
            .map(|(k, g)| {
                let from = extent(g, n).0;
                from >= s0 + ba - tol || (hangs_only(k) && (from > s0 + tol || (reaching && !rings(k, g))))
            })
            .collect();
        let mut hangs: Vec<Vec<usize>> = vec![Vec::new(); pieces.len()];
        let mut split = Vec::new();
        for (c, (_, beyond)) in sides.iter().enumerate() {
            match beyond.as_slice() {
                [] => {}
                [k] if freed.get(*k).copied().unwrap_or(false) => {
                    if let Some(h) = hangs.get_mut(*k) {
                        h.push(c);
                    }
                }
                [_] => {}
                _ => split.push(c),
            }
        }
        // Locate the conflict on the fold line where it crosses the chord.
        let contact = |c| {
            let Some((lo, hi)) = on_line.get(c).copied().flatten() else { return String::new() };
            let height = if edge.is_some() { l } else { level };
            let q = n * height + u * f64::midpoint(lo, hi);
            let p = here.point(Vec3::new(q.x, q.y, 0.0));
            format!(" at ({:.3}, {:.3}, {:.3})", p.x, p.y, p.z)
        };
        // A chord holding two pieces beyond it: a cut-out ends inside the zone.
        if let Some(&chord) = split.first() {
            return err(corner_error(&split, true).unwrap_or_else(|| {
                format!("{FOLD_ROUND_MATERIAL}. One bend reaches two pieces{}. Move the fold line clear of the opening.", contact(chord))
            }));
        }
        // What stays: every piece not freed, which must be one.
        let mut history_work = crate::sheet::FlatWork::new();
        let mut kept = pieces.iter().zip(&piece_origins).zip(&freed).filter(|(_, f)| !**f).map(|((g, o), _)| (g.clone(), o));
        let (stays, stays_source) = match (kept.next(), kept.next()) {
            (Some(one), None) => one,
            (None, _) => return err("the fold leaves nothing on its fixed side"),
            (Some(_), Some(_)) => return Ok(Err(FOLD_FIXED_APART)),
        };
        let stays_origin = copied_origins(stays_source, &mut history_work);
        // A piece freed that no chord holds (the panel's cuts had already parted it from the rest)
        // would be lost.
        if freed.iter().zip(&hangs).any(|(f, h)| *f && h.is_empty()) {
            return err("not supported yet: a piece of the panel past the fold's bend zone that no stretch of the bend holds");
        }
        // The pieces in their order along the line as drawn (from its first point to its second),
        // never as the planar booleans list them: each new panel's place among them is its ordinal.
        let reach_of = |cs: &[usize]| -> (f64, f64) {
            cs.iter().filter_map(|c| Some((chords.get(*c)?, spans.get(*c)?))).fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (ch, s)| {
                // Past a curved end a little more, so that the curve's bulge between the chords it
                // was measured on lies inside; what lies past the outline is cut off again below.
                let (past_lo, past_hi) = curved_ends(ch, u, s.0, s.1, tol);
                (lo.min(s.0 - if past_lo { CURVE_REACH } else { 0.0 }), hi.max(s.1 + if past_hi { CURVE_REACH } else { 0.0 }))
            })
        };
        let mut order: Vec<usize> = (0..pieces.len()).filter(|k| hangs.get(*k).is_some_and(|h| !h.is_empty())).collect();
        order.sort_by(|&x, &y| {
            let at = |k: usize| {
                let s = reach_of(hangs.get(k).map_or(&[][..], Vec::as_slice));
                if way.dot(u) >= 0.0 { s.0 } else { -s.1 }
            };
            at(x).total_cmp(&at(y))
        });
        let first = self.sheet.panels.len();
        let mut moves: Vec<FoldPiece> = Vec::new();
        let mut bent_chords: Vec<usize> = Vec::new();
        let mut cornered: Vec<usize> = Vec::new();
        for k in order {
            let (Some(piece), Some(cs)) = (pieces.get(k), hangs.get(k)) else { continue };
            // Where material of the panel lies between two of the chords it hangs from (the root
            // of a tongue inside the ring round its slot), one bend would lie over that material's
            // zone and two would close a ring of bends: refused. A gap that holds only a cut-out
            // is cut from the zone below.
            let mut along = cs.clone();
            along.sort_by(|x, y| spans.get(*x).map_or(0.0, |s| s.0).total_cmp(&spans.get(*y).map_or(0.0, |s| s.0)));
            let intervening = along.windows(2).find_map(|pair| {
                let &[before, after] = pair else { return None };
                let &(_, left) = spans.get(before)?;
                let &(right, _) = spans.get(after)?;
                spans
                    .iter()
                    .enumerate()
                    .filter(|&(x, &(lo, hi))| is_chord(x) && !cs.contains(&x) && lo < right - tol && hi > left + tol)
                    .map(|(x, _)| x)
                    .min_by(|&x, &y| along_way(x).total_cmp(&along_way(y)))
            });
            if let Some(chord) = intervening {
                return err(format!(
                    "{FOLD_ROUND_MATERIAL}. The bend would cross an intervening strip{}. Draw the fold across that strip alone, or add a relief cut to separate the pieces.",
                    contact(chord)
                ));
            }
            let (lo, hi) = reach_of(cs);
            let (plo, phi) = extent(piece, u);
            let mut bend = bend.clone();
            bend.length = hi - lo;
            bend.ends = ZoneEnds { near: (0.0, hi - lo), far: (0.0, hi - lo) };
            // A corner of the outline in the zone of a piece the line is drawn across the whole of
            // is the user's to fold: a stepped end or a notch wraps its corners onto the bend, the
            // zone's material as the outline has it (what it lacks of its reach is cut from the
            // flat below). Only a piece the zone reaches past the line as drawn is refused for one.
            if !(lo >= drawn.0 - tol && hi <= drawn.1 + tol) {
                cornered.extend(cs);
            }
            moves.push(FoldPiece {
                panel: first + moves.len(),
                region: piece.clone(),
                origins: piece_origins.get(k).map(|source| copied_origins(source, &mut history_work)).unwrap_or_default(),
                bend,
                start: lo,
                span: (lo.min(plo), hi.max(phi)),
            });
            bent_chords.extend(cs);
        }
        if moves.is_empty() {
            return err("the fold leaves nothing on its moving side");
        }
        // Two bends whose zones lie beside each other along the line (a slanted slit between two
        // pieces that fold) would lie over each other.
        for (k, a) in moves.iter().enumerate() {
            for b in moves.iter().skip(k + 1) {
                let (alo, ahi, blo, bhi) = (a.start, a.start + a.bend.length, b.start, b.start + b.bend.length);
                if ahi.min(bhi) - alo.max(blo) > tol {
                    return err("not supported yet: a fold whose bend zone's pieces lie beside each other along it");
                }
            }
        }
        // Zone material that only one side holds, taken into the zone between or beside chords:
        // it lies in a bend's zone only within that bend's reach. Between the bends of two pieces
        // (a short tab's tip between two tabs that fold) it lies in neither and would be lost.
        let unheld =
            (0..chords.len()).filter(|c| !is_chord(*c) && into_zone.get(*c).copied().unwrap_or(false) && !taken.get(*c).copied().unwrap_or(false));
        for s in unheld.filter_map(|c| spans.get(c)) {
            if !moves.iter().any(|m| m.start <= s.0 + tol && m.start + m.bend.length >= s.1 - tol) {
                return err("not supported yet: material in the fold's bend zone that only one side of the bend holds");
            }
        }
        if let Some(why) = corner_error(&cornered, false) {
            return err(why);
        }
        // What each zone lacks of its reach (the outline past a slanted or a curved end, a cut-out
        // across it) is cut from the flat: the zone is the panel's own material, the flat as drawn.
        // A sliver of no width, where an end of the reach lies on a straight edge, is none.
        // Each thing a zone lacks, and whether it is a gap among them: a cut-out across the zone
        // between its ends, not past an end.
        let mut lacking = Vec::new();
        let mut gaps = Vec::new();
        for m in &moves {
            let (lo, hi) = (m.start, m.start + m.bend.length);
            let reach = [n * s0 + u * lo, n * s0 + u * hi, n * (s0 + ba) + u * hi, n * (s0 + ba) + u * lo];
            let reach = Region2 { outer: Loop2::polygon(&reach).ccw(), holes: Vec::new() };
            let lacks = solidcraft_kernel::planar_regions_boolean(&[reach], std::slice::from_ref(region), BoolOp::Cut, 1e-9)?;
            for g in lacks.into_iter().filter(|g| width(g) > SLIVER) {
                let (glo, ghi) = extent(&g, u);
                let gap = glo > lo + tol && ghi < hi - tol;
                if gap {
                    gaps.push(g.clone());
                }
                lacking.push((g, gap));
            }
        }
        // The flat's cuts are cut from every piece they reach: where another panel or bend lies
        // flat across a gap in the zone (a tongue folded before, lying in its slot), the gap's cut
        // would take its material too. Refused for now. Past a zone's end (a slanted outline, a
        // slit's end) the cut is the corner's, as before chords, less what another panel or bend
        // holds there: at a corner of a collar, where the tab beside this one was folded first,
        // that tab's bend reaches across this one's past the slit, and the cut took a corner of
        // that bend with it, a notch in the flat beside the slit (#24259).
        let others: Vec<Region2> = if lacking.is_empty() {
            Vec::new()
        } else {
            let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
            match dev.placements.get(i) {
                Some(Some(at)) => {
                    let back = at.inverse();
                    (dev.panels.iter().enumerate())
                        .filter(|(p, _)| *p != i)
                        .filter_map(|(_, fp)| fp.as_ref().map(|fp| back.region(&fp.region)))
                        .chain(dev.zones.iter().map(|z| back.region(&z.region)))
                        .collect()
                }
                _ => Vec::new(),
            }
        };
        for (c, o) in gaps.iter().flat_map(|c| others.iter().map(move |o| (c, o))) {
            let hit = solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(c), std::slice::from_ref(o), BoolOp::Intersect, 1e-9)?;
            if hit.iter().any(|g| width(g) > SLIVER) {
                return err(FOLD_ZONE_OVER_FLAT_PANEL);
            }
        }
        let boxes: Vec<_> = others.iter().map(|o| crate::sheet_surface_cuts::loop_box(&o.outer)).collect();
        let mut cuts = Vec::new();
        for (g, gap) in lacking {
            if gap {
                cuts.push(g);
                continue;
            }
            // One at a time: the planar booleans don't take several tools that share an edge.
            let reach = crate::sheet_surface_cuts::loop_box(&g.outer);
            let mut left = vec![g];
            for (o, b) in others.iter().zip(&boxes) {
                if left.is_empty() {
                    break;
                }
                if b.max.x < reach.min.x || reach.max.x < b.min.x || b.max.y < reach.min.y || reach.max.y < b.min.y {
                    continue;
                }
                left = solidcraft_kernel::planar_regions_boolean(&left, std::slice::from_ref(o), BoolOp::Cut, 1e-9)?
                    .into_iter()
                    .filter(|g| width(g) > SLIVER)
                    .collect();
            }
            cuts.extend(left);
        }
        // What lay on the moving side goes with it: joints, cut-outs across joints, recesses and
        // loose pieces there; one in the zone itself has no one place, but for a rip, which parts
        // where the zone crosses it. What lies on a piece the line does not reach stays.
        // Decided by material: the piece that holds the point (or holds it a rounding away), none
        // where what stays holds it (the plate past a tongue's tip, inside the tongue's reach along
        // the line); only where no material holds it (an anchor beside the outline), by its place
        // along the line, where one piece alone reaches there.
        let piece_at = |q: Vec2| {
            // Across and along the line, and between: a bend's anchor at the corner of a slot (the
            // plate round a tongue already folded) has material only diagonally from it.
            let nudge = (tol * 10.0).max(1e-6);
            let at = [-1.0, 0.0, 1.0].map(|a| [-1.0, 0.0, 1.0].map(|b| q + (n * a + u * b) * nudge)).concat();
            let holds = |r: &Region2| at.iter().any(|p| crate::sheet_surface_cuts::region_holds(r, *p));
            if let Some(m) = moves.iter().find(|m| holds(&m.region)) {
                return Some(m.panel);
            }
            if holds(&stays) {
                return None;
            }
            match moves.iter().filter(|m| q.dot(u) >= m.span.0 - tol && q.dot(u) <= m.span.1 + tol).collect::<Vec<_>>().as_slice() {
                [one] => Some(one.panel),
                _ => None,
            }
        };
        // What lies on the material of a piece that reaches back past the line goes with it, on
        // either side of the zone or beside it (a flange or a hole on a lip's wing).
        let back: Vec<&FoldPiece> = moves.iter().filter(|m| frees == Frees::ReachingBack && extent(&m.region, n).0 < s0 + ba - tol).collect();
        let on_back = |pts: &[Vec2]| -> Option<usize> {
            let nudge = (tol * 10.0).max(1e-6);
            let near = [-1.0, 0.0, 1.0].map(|a| [-1.0, 0.0, 1.0].map(|b| (n * a + u * b) * nudge)).concat();
            let touches = |r: &Region2| pts.iter().any(|q| near.iter().any(|d| crate::sheet_surface_cuts::region_holds(r, *q + *d)));
            if touches(&stays) {
                return None;
            }
            // A piece a cut left loose touches nothing: it goes with the piece it was cut out of.
            let round = |r: &Region2| Region2 { outer: r.outer.clone(), holes: Vec::new() };
            let holder = back.iter().find(|m| touches(&m.region)).or_else(|| back.iter().find(|m| touches(&round(&m.region))));
            holder.map(|m| m.panel)
        };
        // A joint wholly past the zone goes with the piece whose outline it runs along, never the one
        // its ends lie across from along the line: a rim on a flared wall runs past the wall's root
        // at the bend, and goes up with the wall all the same (#15655). A joint whose anchor lies
        // beside the outline (a bend drawn inside the panel's edge) goes as its start lies.
        let piece_along = |a: Vec2, b: Vec2| moves.iter().find(|m| runs_along(&m.region, a, b)).map(|m| m.panel);
        // Whether the stretch from `a` to `b` crosses the zone where a chord bends: a joint across
        // the line on a stretch that doesn't bend stays with the panel.
        let on_bend = |a: Vec2, b: Vec2| {
            let (lo, hi) = (a.dot(u).min(b.dot(u)), a.dot(u).max(b.dot(u)));
            bent_chords.iter().filter_map(|c| spans.get(*c)).any(|s| lo <= s.1 + tol && hi >= s.0 - tol)
        };
        let mut anchors = Vec::new();
        // The rips the zone parts: the joint, its two stretches, and the panel beyond it with the
        // panel's cut edge on the piece that folds (a point of it and the way into the material).
        let mut rips = Vec::new();
        let mut beside = Vec::new();
        for (k, joint) in self.sheet.joints.iter().enumerate() {
            match &joint.kind {
                JointKind::Rip(rip) => {
                    for (on_a, an, edge) in [(true, &joint.a, &rip.edges.0), (false, &joint.b, &rip.edges.1)] {
                        if an.panel != i {
                            continue;
                        }
                        let s: Vec<f64> = edge.iter().map(|q| side(*q)).collect();
                        let through = !s.iter().all(|x| *x <= tol) && edge.windows(2).any(|w| matches!(w, [a, b] if on_bend(*a, *b)));
                        if s.iter().all(|x| *x >= ba - tol) {
                            if let Some(p) = edge.first().and_then(|q| piece_at(*q)) {
                                anchors.push((k, on_a, p));
                            }
                        } else if through {
                            let folds = edge.iter().find(|q| side(**q) >= ba - tol).and_then(|q| piece_at(*q));
                            let parted =
                                folds.filter(|_| joint.a.panel != joint.b.panel).and_then(|p| part_rip(joint, rip, on_a, p, (n, s0, ba), t, tol));
                            let (Some(p), Some((kept, moved, lap, cut_edge))) = (folds, parted) else { return err(ZONE_ON_JOINT) };
                            rips.push((k, kept, moved));
                            cuts.extend(lap);
                            beside.push((p, if on_a { joint.b.panel } else { joint.a.panel }, cut_edge));
                        } else if let Some(p) = on_back(edge) {
                            anchors.push((k, on_a, p));
                        }
                    }
                }
                kind => {
                    let length = match kind {
                        JointKind::Bend(b) => b.length,
                        _ => 0.0,
                    };
                    for (on_a, an) in [(true, &joint.a), (false, &joint.b)] {
                        if an.panel != i {
                            continue;
                        }
                        // Only what the sheet's cuts leave of a bend can be in the way: where a cut
                        // took the bend away, the fold may run past its line (#17543).
                        let left = crate::sheet_surface_convert::left_along(an, length, sheet_cuts, tol);
                        let left = if left.is_empty() { vec![(0.0, length)] } else { left };
                        let at = |x: f64| side(an.origin + an.dir * x);
                        let (s, e) = left.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &(a, b)| {
                            let (sa, sb) = (at(a), at(b));
                            (lo.min(sa).min(sb), hi.max(sa).max(sb))
                        });
                        if s.min(e) >= ba - tol {
                            if let Some(p) = piece_along(an.origin, an.origin + an.dir * length).or_else(|| piece_at(an.origin)) {
                                anchors.push((k, on_a, p));
                            }
                        } else if s.max(e) > tol && on_bend(an.origin, an.origin + an.dir * length) {
                            return err(if matches!(kind, JointKind::Bend(_)) { FOLD_THROUGH_BEND } else { ZONE_ON_JOINT });
                        } else if let Some(p) = on_back(&left.iter().map(|&(a, b)| an.origin + an.dir * f64::midpoint(a, b)).collect::<Vec<_>>()) {
                            anchors.push((k, on_a, p));
                        }
                    }
                }
            }
        }
        // A piece that folds must keep clear of the panel beyond each rip it parts from (a wall
        // mitred to the next): turning into it is refused. Where that panel is joined to the piece
        // by bends beyond it, it turns with the piece, and what stays turns the other way against
        // both: so the side that turns against the other panel is the piece's, or else the side
        // that stays.
        for &(p, other, _) in &beside {
            let Some(m) = moves.iter().find(|m| m.panel == p) else { continue };
            let mut rides = std::collections::BTreeSet::new();
            let mut queue: Vec<usize> = anchors
                .iter()
                .filter(|(_, _, q)| *q == p)
                .filter_map(|&(k, on_a, _)| {
                    let j = self.sheet.joints.get(k).filter(|j| !matches!(j.kind, JointKind::Rip(_)))?;
                    Some(if on_a { j.b.panel } else { j.a.panel })
                })
                .collect();
            while let Some(q) = queue.pop() {
                if q == i || !rides.insert(q) {
                    continue;
                }
                for j in self.sheet.joints.iter().filter(|j| !matches!(j.kind, JointKind::Rip(_))) {
                    if j.a.panel == q {
                        queue.push(j.b.panel);
                    } else if j.b.panel == q {
                        queue.push(j.a.panel);
                    }
                }
            }
            let turns_piece = !rides.contains(&other);
            // What turns, as the rips' laps leave it, and the zone less what is cut from it.
            let mut turning = vec![if turns_piece { m.region.clone() } else { stays.clone() }];
            for &(_, _, (at, into)) in beside.iter().filter(|b| b.0 == p) {
                turning = turning.iter().map(|r| half(r, into, at.dot(into))).collect::<Result<Vec<_>>>()?.concat();
            }
            let (lo, hi) = (m.start, m.start + m.bend.length);
            let reach = [n * s0 + u * lo, n * s0 + u * hi, n * (s0 + ba) + u * hi, n * (s0 + ba) + u * lo];
            let mut zone = vec![Region2 { outer: Loop2::polygon(&reach).ccw(), holes: Vec::new() }];
            for c in &cuts {
                zone = solidcraft_kernel::planar_regions_boolean(&zone, std::slice::from_ref(c), BoolOp::Cut, 1e-9)?;
            }
            let joint = Joint {
                a: Anchor { panel: i, origin: n * s0 + u * m.start, dir: u },
                b: Anchor { panel: p, origin: n * (s0 + ba) + u * m.start, dir: u },
                kind: JointKind::Bend(m.bend.clone()),
            };
            let there = places.get(other).copied().flatten().zip(self.sheet.panels.get(other)).filter(|(_, x)| x.surface == Surface::Plane);
            let clear = match (folded_joint(t, self.sheet.k_factor, &joint, *here, turns_piece), there) {
                (Some((turned, bent)), Some((there, x))) => {
                    turning.iter().all(|r| keeps_clear(&zone, r, (&bent, turned, *here), bend.toward_material, &x.region, there, t) == Some(true))
                }
                _ => false,
            };
            if !clear {
                return err(FOLD_INTO_NEIGHBOR);
            }
        }
        // Each outline of `of` (its points, where it is the panel's) that lies past the zone, by
        // its index: on the piece it goes with. So is one on a piece's material beside the zone
        // or before it. One across the zone stays, or is refused as `across` says.
        let beyond = |of: Vec<Option<(Vec<Vec2>, (f64, f64))>>, across: Option<&str>| -> Result<Vec<(usize, usize)>> {
            let mut out = Vec::new();
            for (k, pts) in of.into_iter().enumerate() {
                let Some((pts, (lo, hi))) = pts else { continue };
                let s: Vec<f64> = pts.iter().map(|q| side(*q)).collect();
                if s.iter().all(|x| *x >= ba - tol) {
                    if let Some(p) = pts.first().and_then(|q| piece_at(*q)) {
                        out.push((k, p));
                    }
                } else if !s.iter().all(|x| *x <= tol) && on_bend(u * lo, u * hi) {
                    if let Some(what) = across {
                        return err(format!("the fold's bend zone runs through {what}: not supported yet"));
                    }
                } else if let Some(p) = on_back(&pts) {
                    out.push((k, p));
                }
            }
            Ok(out)
        };
        // Each loop's points, and how far along the line it reaches.
        let starts = |mine: bool, l: &Loop2| {
            mine.then(|| (l.segs.iter().map(|g| g.start()).collect::<Vec<Vec2>>(), extent(&Region2 { outer: l.clone(), holes: Vec::new() }, u)))
        };
        let circle = |center: Vec2, r: f64| {
            let along = center.dot(u);
            (vec![center + n * r, center - n * r, center + u * r, center - u * r], (along - r, along + r))
        };
        // A drill must move as a whole with the seam. Its one arc's start alone
        // does not say which side it is on, or whether the bend touches the rim.
        let mut outlines = Vec::new();
        let mut moved_cuts = Vec::new();
        for (k, c) in self.sheet.cuts.iter().enumerate() {
            if let Some(d) = self.seam_drills.iter().find(|d| d.panel == i && d.is_cut(c)) {
                let (pts, (lo, hi)) = circle(d.center, d.radius);
                if !pts.iter().all(|q| side(*q) > ba + tol) && !pts.iter().all(|q| side(*q) < -tol) && on_bend(u * lo, u * hi) {
                    return err("the fold's bend zone reaches a drilled hole on the seam. Move the fold clear of the hole");
                }
                // Its centre, or the first point on the rim, can lie on the
                // roll. The seam's own anchor identifies the moving piece.
                if let Some(&(_, _, p)) = anchors.iter().find(|(j, _, _)| self.sheet.joints.get(*j).is_some_and(|j| d.on_seam(j))) {
                    moved_cuts.push((k, p));
                }
                outlines.push(None);
            } else {
                outlines.push(starts(c.panel == i, &c.region.outer));
            }
        }
        moved_cuts.extend(beyond(outlines, None)?);
        let recesses = beyond(self.recesses.iter().map(|r| starts(r.panel == i, &r.region.outer)).collect(), Some("a pocket"))?;
        let countersinks =
            beyond(self.countersinks.iter().map(|c| (c.panel == i).then(|| circle(c.center, c.outer_radius))).collect(), Some("a countersink"))?;
        let loose = beyond(self.loose.iter().map(|l| starts(l.panel == i, &l.region.outer)).collect(), Some("a loose piece of the sheet"))?;
        let t = self.sheet.thickness;
        let beads = beyond(self.beads.iter().map(|b| b.footprint_loop(t).and_then(|l| starts(b.panel == i, &l))).collect(), Some("a bead"))?;
        Ok(Ok(FoldPlan { n, u, s0, ba, stays, stays_origin, moves, cuts, anchors, rips, moved_cuts, recesses, countersinks, loose, beads }))
    }

    /// Makes the fold `plan` of panel `i` (see [`SurfaceSheet::add_fold`]). Returns the fold's
    /// first joint.
    fn apply_fold(&mut self, f: &FoldSetup, plan: FoldPlan) -> usize {
        let i = f.i;
        let FoldPlan { n, u, s0, ba, stays, stays_origin, moves, cuts, anchors, rips, moved_cuts, recesses, countersinks, loose, beads } = plan;
        for (k, on_a, p) in anchors {
            if let Some(joint) = self.sheet.joints.get_mut(k) {
                if on_a {
                    joint.a.panel = p;
                } else {
                    joint.b.panel = p;
                }
            }
        }
        for (k, kept, _) in &rips {
            if let Some(joint) = self.sheet.joints.get_mut(*k) {
                *joint = kept.clone();
            }
        }
        for (k, p) in moved_cuts {
            if let Some(c) = self.sheet.cuts.get_mut(k) {
                for drill in self.seam_drills.iter_mut().filter(|d| d.is_cut(c)) {
                    drill.panel = p;
                }
                c.panel = p;
            }
        }
        for (k, p) in beads {
            if let Some(b) = self.beads.get_mut(k) {
                b.panel = p;
            }
        }
        for (k, p) in recesses {
            if let Some(r) = self.recesses.get_mut(k) {
                r.panel = p;
            }
        }
        for (k, p) in countersinks {
            if let Some(c) = self.countersinks.get_mut(k) {
                c.panel = p;
            }
        }
        for (k, p) in loose {
            if let Some(l) = self.loose.get_mut(k) {
                l.panel = p;
            }
        }
        self.sheet.cuts.extend(cuts.into_iter().map(|region| Cut { panel: i, region }));
        if let Some(panel) = self.sheet.panels.get_mut(i) {
            panel.region = stays;
        }
        self.remember_panel_origins(i, stays_origin);
        let first = self.sheet.panels.len();
        let j = self.sheet.joints.len();
        for (k, m) in moves.into_iter().enumerate() {
            // Named by its place along the fold's line (see `plan_fold`); the feature names it.
            self.sheet.panels.push(Panel { name: format!("fold.{k}"), surface: Surface::Plane, region: m.region });
            self.remember_panel_origins(first + k, m.origins);
            self.places.push(None);
            self.sheet.joints.push(Joint {
                a: Anchor { panel: i, origin: n * s0 + u * m.start, dir: u },
                b: Anchor { panel: m.panel, origin: n * (s0 + ba) + u * m.start, dir: u },
                kind: JointKind::Bend(m.bend),
            });
        }
        let moved_all: Vec<usize> = (first..self.sheet.panels.len()).collect();
        let made: Vec<usize> = (j..self.sheet.joints.len()).collect();
        // A rip's stretch beyond the zone goes with the piece it lies on.
        self.sheet.joints.extend(rips.into_iter().map(|(_, _, moved)| moved));
        // Every panel joined beyond the moving side follows the fold: by bends and seams, as a rip
        // holds nothing (the panel beyond a mitre stays where its own bend holds it).
        let mut reached: std::collections::BTreeSet<usize> = moved_all.iter().copied().collect();
        let mut queue = moved_all.clone();
        while let Some(p) = queue.pop() {
            for (k, joint) in self.sheet.joints.iter().enumerate() {
                if made.contains(&k) || matches!(joint.kind, JointKind::Rip(_)) {
                    continue;
                }
                let other = if joint.a.panel == p {
                    joint.b.panel
                } else if joint.b.panel == p {
                    joint.a.panel
                } else {
                    continue;
                };
                if other != i && reached.insert(other) {
                    queue.push(other);
                }
            }
        }
        for p in reached {
            if let Some(place) = self.places.get_mut(p) {
                *place = None;
            }
        }
        // A return fold can carry the base panel with it (#32955). If the piece
        // has lost its last placement, the stationary part of this panel still
        // has its original chart. Other pieces have their own placements.
        if !f.piece.iter().any(|&p| self.places.get(p).is_some_and(Option::is_some))
            && let Some(place) = self.places.get_mut(i)
        {
            *place = Some(f.place);
        }
        j
    }

    /// The sheet of a copy of its body, named `body`, by `m`: moved, or mirrored into the opposite
    /// hand. A mirror turns each panel's chart over (u → −u), so that its frame stays
    /// right-handed with the material where it was and the copy's flat is its source's mirrored
    /// across the flat's y axis (x → −x). Every outline, anchor, cut and record in the charts and
    /// the flat is mirrored with it, each joint and bend line runs the other way, and each
    /// perforation field counts its grid from the other side. The turn keeps the records in the
    /// charts and the parts (what each face was made for, `parts`, and the rim each bend's panel
    /// was made on, in `recipes`) as the copy's own build has them: each bend's anchors start at
    /// its other end, so its ends, the rims across and past them and its tabs count from there.
    /// The model names the faces from the parts. None for a transform that is no rigid motion or
    /// mirror, and for a mirror of a sheet with a roll.
    pub fn copied(&self, body: &str, m: &crate::Mat) -> Option<SurfaceSheet> {
        let axis = |i: usize| m.get(i).map(|c| Vec3::new(c[0], c[1], c[2]));
        let (x, y, z) = (axis(0)?, axis(1)?, axis(2)?);
        let unit = |v: Vec3| (v.dot(v) - 1.0).abs() < 1e-6;
        let isometry = m.iter().flatten().all(|v| v.is_finite())
            && unit(x)
            && unit(y)
            && unit(z)
            && x.dot(y).abs() < 1e-6
            && x.dot(z).abs() < 1e-6
            && y.dot(z).abs() < 1e-6;
        if !isometry {
            return None;
        }
        let mirror = x.cross(y).dot(z) < 0.0;
        if mirror && self.sheet.panels.iter().any(|p| !matches!(p.surface, Surface::Plane)) {
            return None;
        }
        let place = |r: Rigid3| {
            let (x, y, z) = (crate::apply_vector(m, r.x), crate::apply_vector(m, r.y), crate::apply_vector(m, r.z));
            Rigid3 { x: if mirror { x * -1.0 } else { x }, y, z, shift: crate::apply_point(m, r.shift) }
        };
        let mut out = self.clone();
        out.mirror_join = None;
        out.body = body.to_string();
        out.places = self.places.iter().map(|p| p.map(place)).collect();
        out.flat = place(self.flat);
        // Scaled before the copy moved it: the same scale about where the copy has it.
        out.scaled = match &self.scaled {
            None => None,
            Some(s) => Some(crate::mat_mul(m, &crate::mat_mul(s, &crate::mat_inverse(m)?))),
        };
        if mirror {
            out.turn_charts_over();
        }
        Some(out)
    }

    /// The sheet of a body that a mirror joined to its own copy by `m` (see [`Self::copied`]):
    /// this sheet with the copy's panels, joints and records beside its own, in one sheet whose
    /// flat pattern holds both halves. A mirror across a plane square to the flat (a plane across
    /// the sheet, as the mirror that completes half a part makes the other half) gives a copy whose
    /// flat lies in this sheet's flat, facing its way; the copy's letters and press-in hardware
    /// move into this sheet's flat. Every cut, recess, hole, bore and bead keeps its panel's chart,
    /// so it comes with its panel; the copy's panels get new keys, and the records named by a panel
    /// key follow. None for a copy whose flat lies elsewhere (a mirror across a plane along the
    /// flat, which lays the copy over the sheet or beside it out of the flat), for a sheet that
    /// already keeps a change its flat can't hold, and for a sheet with perforation fields (their
    /// grids would have to run over both halves). The body is not built here: see
    /// [`Self::build`].
    pub fn doubled(&self, m: &crate::Mat) -> Option<(SurfaceSheet, Vec<Option<crate::sheet_surface_convert::SheetFace>>)> {
        if self.altered_by.is_some()
            || self.kept_as_saved.is_some()
            || self.side_moved
            || self.mirror_join.is_some()
            || !self.perforations.is_empty()
            || !self.perforation_joints.is_empty()
        {
            return None;
        }
        let mut copy = self.copied(&self.body, m)?;
        let copy_area = sheet_flat_area(&copy);
        // The copy's flat plane must be this sheet's, facing its way, to the tolerance the flat's
        // places are held to (see `flat_anchors`): a copy further off would not anchor in the
        // doubled sheet's flat, and would be laid out beside it with a gap.
        let onto = copy.flat.then(&self.flat.inverse());
        let reach = self.sheet.panels.iter().map(|p| crate::sheet_surface_cuts::loop_box(&p.region.outer).size().len()).fold(1.0, f64::max);
        if onto.z.dist(Vec3::Z) > crate::sheet_surface_convert::IN_FLAT || onto.shift.z.abs() > crate::sheet_surface_convert::IN_FLAT * reach {
            return None;
        }
        let flat = |p: Vec2| {
            let q = onto.point(Vec3::new(p.x, p.y, 0.0));
            Vec2::new(q.x, q.y)
        };
        let in_flat = |r: &Region2| crate::sheet_surface_convert::rigid_region(r, flat);
        let pn = self.sheet.panels.len();
        let jn = self.sheet.joints.len();
        // New keys for the copy's panels: the sheet's records are keyed by a panel's name, and a
        // name names its panel's fact.
        let mut fresh = std::collections::HashMap::new();
        for panel in &copy.sheet.panels {
            let mut name = format!("{}~mirror", panel.name);
            while self.sheet.panels.iter().any(|p| p.name == name) || fresh.values().any(|v| *v == name) {
                name.push('m');
            }
            fresh.insert(panel.name.clone(), name);
        }
        let key = |name: &str| fresh.get(name).cloned().unwrap_or_else(|| name.to_string());
        // What made each panel, by its key: the copy's bend's rim and the panel a fold was parted
        // from named by their panel's new key too.
        let rename_part = |part: &mut SheetPart, fresh: &std::collections::HashMap<String, String>| {
            let names: Vec<&mut String> = match part {
                SheetPart::Cap { panel, .. }
                | SheetPart::Rim { panel, .. }
                | SheetPart::Bend { panel, .. }
                | SheetPart::BendEnd { panel, .. }
                | SheetPart::Tab { panel, .. } => vec![panel],
                SheetPart::Relief { panels } => panels.iter_mut().collect(),
                _ => Vec::new(),
            };
            for name in names {
                if let Some(new) = fresh.get(name.as_str()) {
                    *name = new.clone();
                }
            }
        };
        // The copy's parts as its own build reports them, with its panels' new keys.
        let mut copy_parts = std::mem::take(&mut copy.parts);
        for face in copy_parts.iter_mut().flatten() {
            rename_part(&mut face.part, &fresh);
        }
        let mut out = self.clone();
        for panel in &mut copy.sheet.panels {
            panel.name = key(&panel.name);
        }
        for joint in &mut copy.sheet.joints {
            joint.a.panel += pn;
            joint.b.panel += pn;
        }
        for corner in &mut copy.sheet.corners {
            corner.joints = [corner.joints[0] + jn, corner.joints[1] + jn];
        }
        for cut in &mut copy.sheet.cuts {
            cut.panel += pn;
        }
        out.sheet.panels.append(&mut copy.sheet.panels);
        out.sheet.joints.append(&mut copy.sheet.joints);
        out.sheet.corners.append(&mut copy.sheet.corners);
        out.sheet.cuts.append(&mut copy.sheet.cuts);
        out.places.append(&mut copy.places);
        // Records kept by a panel's place among the sheet's panels.
        for b in &mut copy.bores {
            b.panel += pn;
        }
        out.bores.append(&mut copy.bores);
        for bead in &mut copy.beads {
            bead.panel += pn;
        }
        out.beads.append(&mut copy.beads);
        for r in &mut copy.recesses {
            r.panel += pn;
        }
        out.recesses.append(&mut copy.recesses);
        for c in &mut copy.countersinks {
            c.panel += pn;
        }
        out.countersinks.append(&mut copy.countersinks);
        for l in &mut copy.loose {
            l.panel += pn;
        }
        out.loose.append(&mut copy.loose);
        // Records kept by a panel's key.
        for h in &mut copy.holes {
            h.panel = key(&h.panel);
        }
        out.holes.append(&mut copy.holes);
        for c in &mut copy.sketch_curves {
            c.0 = key(&c.0);
        }
        out.sketch_curves.append(&mut copy.sketch_curves);
        for (name, boundary) in std::mem::take(&mut copy.converted_boundaries) {
            out.converted_boundaries.insert(key(&name), boundary);
        }
        // Records kept by a joint's or a bend's place among the sheet's joints.
        for (j, relief, size, feature) in copy.corner_reliefs {
            out.corner_reliefs.push((j + jn, relief, size, feature));
        }
        for (j, shape) in copy.bend_reliefs {
            out.bend_reliefs.push((j + jn, shape));
        }
        for pair in copy.junctions {
            out.junctions.push([pair[0] + jn, pair[1] + jn]);
        }
        for (j, end) in copy.kept_ends {
            out.kept_ends.push((j + jn, end));
        }
        for (pair, gap) in copy.junction_tears {
            out.junction_tears.push(([pair[0] + jn, pair[1] + jn], gap));
        }
        use crate::sheet_surface_convert::PanelMade;
        for (name, made) in &mut copy.recipes {
            *name = key(name);
            match made {
                PanelMade::Bend { on, edge, .. } => {
                    if let Some(part) = on {
                        rename_part(part, &fresh);
                    }
                    if let Some(part) = edge {
                        rename_part(part, &fresh);
                    }
                }
                PanelMade::Fold { from, .. } => *from = key(from),
                _ => {}
            }
        }
        out.recipes.append(&mut copy.recipes);
        // The copy's flat records, in this sheet's flat.
        out.labels.extend(copy.labels.iter().map(in_flat));
        for h in &mut copy.hardware {
            h.center = flat(h.center);
        }
        out.hardware.append(&mut copy.hardware);
        // The halves' panels are not jointed to each other, so `refuse_overlaps` does not hold
        // them apart: the flat joins the sheet's pieces with a union, and material the copy lays
        // over the sheet's own would have the shared area counted once, leaving the blank short
        // of what the two halves need. Refused then, as a mirror the flat has no room for.
        out.mirror_join = None;
        if out.copy_overlaps_in_flat(self, copy_area) {
            return None;
        }
        Some((out, copy_parts))
    }

    /// Whether the copy's flat lies over the sheet's own (see [`Self::doubled`]): the flat joins
    /// the sheet's pieces with a union, and the two halves are not jointed to each other, so
    /// material the copy lays over the sheet's own would have the shared area counted once,
    /// leaving the blank short of what the two halves need. The doubled sheet's flat covers the
    /// two flats together when the copy lies clear of the sheet; less than that where the two
    /// overlap. (Panels that meet along an edge share no area, and the sheet's own overlaps are
    /// in both flats.)
    fn copy_overlaps_in_flat(&self, before: &SurfaceSheet, copy_area: Option<f64>) -> bool {
        let (Some(one), Some(copy), Some(both)) = (sheet_flat_area(before), copy_area, sheet_flat_area(self)) else {
            return false;
        };
        both < one + copy - 1e-6 * (one + copy).max(1.0)
    }

    /// Every chart and the flat turned over (u → −u), with the parts as the turned sheet's own
    /// build reports them: see [`Self::copied`].
    fn turn_charts_over(&mut self) {
        use crate::sheet_surface_convert::{PanelMade, RimEdge, SheetPart};
        let f = |p: Vec2| Vec2::new(-p.x, p.y);
        self.held = self.held.map(f);
        let r = |g: &Region2| crate::sheet_surface_convert::rigid_region(g, f);
        let seg =
            |s: &Seg2| crate::sheet_surface_convert::rigid_region(&Region2 { outer: Loop2 { segs: vec![*s] }, holes: Vec::new() }, f).outer.segs;
        let sources = self.panel_origin_seeds();
        let mut work = crate::sheet::FlatWork::new();
        for (i, mut source) in sources.into_iter().enumerate() {
            if let Some(p) = self.sheet.panels.get_mut(i) {
                let mut observe = |loop_index: usize, count: usize, reversed: bool| {
                    let tags = if loop_index == 0 { Some(&mut source.outer) } else { source.holes.get_mut(loop_index - 1) };
                    if let Some(tags) = tags {
                        let cost = count.checked_mul(std::mem::size_of::<Option<Vec<crate::sheet_surface::ConvertedEdge>>>());
                        if tags.len() != count || !work.charge_history(cost) {
                            tags.clear();
                        } else if reversed {
                            tags.reverse();
                        }
                    }
                };
                p.region = crate::sheet_surface_convert::rigid_region_observed(&p.region, f, Some(&mut observe));
            }
            self.remember_panel_origins(i, source);
        }
        for j in &mut self.sheet.joints {
            // Each joint runs the other way, from its far end, so each panel's material stays on
            // its side of it.
            let turn = |a: &mut Anchor, length: f64| {
                a.origin = f(a.origin + a.dir * length);
                a.dir = f(a.dir) * -1.0;
            };
            match &mut j.kind {
                JointKind::Bend(b) => {
                    let l = b.length;
                    turn(&mut j.a, l);
                    turn(&mut j.b, l);
                    b.ends = ZoneEnds { near: (l - b.ends.near.1, l - b.ends.near.0), far: (l - b.ends.far.1, l - b.ends.far.0) };
                    b.tails = (b.tails.1, b.tails.0);
                    b.relief = (b.relief.1, b.relief.0);
                    for ends in &mut b.keeps_overhang {
                        ends.reverse();
                    }
                }
                JointKind::Seam => {
                    turn(&mut j.a, 0.0);
                    turn(&mut j.b, 0.0);
                }
                JointKind::Rip(rip) => {
                    let along = |a: &Anchor, last: Option<&Vec2>| last.map_or(0.0, |q| (*q - a.origin).dot(a.dir));
                    let (la, lb) = (along(&j.a, rip.edges.0.last()), along(&j.b, rip.edges.1.last()));
                    turn(&mut j.a, la);
                    turn(&mut j.b, lb);
                    for e in [&mut rip.edges.0, &mut rip.edges.1] {
                        *e = e.iter().rev().map(|p| f(*p)).collect();
                    }
                    for c in [&mut rip.curves.0, &mut rip.curves.1] {
                        *c = c.iter().rev().flat_map(|s| seg(&s.reversed())).collect();
                    }
                    rip.turns.reverse();
                }
            }
        }
        // Each bend runs from its other end: the one that ended at a junction of a split edge now
        // starts there, and the one that started there ends there.
        for pair in &mut self.junctions {
            pair.swap(0, 1);
        }
        for (_, end) in self.kept_ends.iter_mut().chain(&mut self.leaning) {
            *end = !*end;
        }
        for (pair, _) in &mut self.junction_tears {
            pair.swap(0, 1);
        }
        for c in &mut self.sheet.cuts {
            c.region = r(&c.region);
        }
        for x in &mut self.recesses {
            x.region = r(&x.region);
        }
        for c in &mut self.countersinks {
            c.center = f(c.center);
        }
        for l in &mut self.loose {
            l.region = r(&l.region);
        }
        for b in &mut self.beads {
            (b.a, b.b) = (f(b.a), f(b.b));
        }
        // The flat lies in the sheet's flat frame, which `copied` turns with `place`: it turns
        // over with the frame.
        self.regions = self.regions.iter().map(r).collect();
        self.slits = self.slits.iter().map(|[a, b]| [f(*a), f(*b)]).collect();
        for b in &mut self.bends {
            b.zone = r(&b.zone);
            // It runs the other way, as its joint does, with the same panel on each side of it.
            (b.start, b.end) = (f(b.end), f(b.start));
            b.tabs = b.tabs.iter().map(r).collect();
        }
        for l in &mut self.roll_lines {
            (l.start, l.end) = (f(l.start), f(l.end));
        }
        for p in &mut self.pockets {
            p.region = r(&p.region);
        }
        self.labels = self.labels.iter().map(r).collect();
        for p in &mut self.perforations {
            // Its rows stay; along each, the holes count from the other side.
            p.from_right = !p.from_right;
            if let Some(o) = &mut p.outline {
                *o = o.iter().map(r).collect();
            }
        }
        for d in &mut self.seam_drills {
            d.center = f(d.center);
        }
        for b in &mut self.bores {
            b.base.x = -b.base.x;
            b.axis.x = -b.axis.x;
        }
        // The press-in hardware's holes lie in the flat: turned over with it (#17752).
        for h in &mut self.hardware {
            h.center = f(h.center);
        }
        // Each panel's own sketch lines as its own layout would keep them: each edge where its
        // chart turned it, the material still on its left.
        for (_, _, a, b) in &mut self.sketch_curves {
            (*a, *b) = (f(*b), f(*a));
        }
        // The holes' loops and their sketch curves as drawn, where the chart turned them: each
        // drawn curve keeps its way, so a wall's pieces rank along it as on the source.
        let turned = crate::sheet_surface_convert::rigid_seg(f);
        for h in &mut self.holes {
            for (seg, _, drawn) in &mut h.segs {
                *seg = turned(seg);
                if let Some(d) = drawn {
                    *d = turned(d);
                }
            }
        }
        // What each face was made for, as the copy's own build reports it. Each bend's anchors
        // now start at its other end: the bend's end at their origin (`zone.near[0]` in
        // `FaceNamer::part`), and the rim across its end or past its end there (`rim_edges`), are
        // the ones that were at the other end. A bend's tabs rank along it from that end, so the
        // `k`th of `n` is the `n + 1 − k`th. Nothing else a part holds is read from where a bend's
        // anchors start.
        let turn_part = |part: &mut SheetPart| {
            let at_origin = match part {
                SheetPart::BendEnd { at_origin, .. } => at_origin,
                SheetPart::Rim { edge: RimEdge::End { at_origin } | RimEdge::Past { at_origin }, .. } => at_origin,
                _ => return,
            };
            *at_origin = !*at_origin;
        };
        // How many places along its bend each tab's cap has: its last.
        let mut tabs: std::collections::HashMap<SheetPart, usize> = std::collections::HashMap::new();
        for x in self.parts.iter().flatten() {
            if let (SheetPart::Tab { .. }, Some(k)) = (&x.part, x.place) {
                let n = tabs.entry(x.part.clone()).or_default();
                *n = (*n).max(k);
            }
        }
        for x in self.parts.iter_mut().flatten() {
            if let (Some(k), Some(n)) = (x.place, tabs.get(&x.part)) {
                x.place = Some((n + 1).saturating_sub(k));
            }
            turn_part(&mut x.part);
        }
        // A bend's panel made on a rim across or past another bend's end: that rim as the copy's
        // build reports it.
        for (_, made) in &mut self.recipes {
            if let PanelMade::Bend { on, edge, .. } = made {
                on.iter_mut().chain(edge).for_each(turn_part);
            }
        }
    }

    /// Each flat panel's material as the flat has it (after its bends' trims), in its chart, with
    /// its frame in the body; and a box round every piece of the sheet in the body (each flat
    /// panel's material, each bend's zone, each loose piece), the panel's index for a panel's.
    #[allow(clippy::type_complexity)]
    pub(crate) fn pieces_in_space(&self) -> Option<(Vec<(usize, Rigid3, Region2)>, Vec<(Option<usize>, solidcraft_geom::Aabb3)>)> {
        self.pieces_in_space_of(&self.develop().ok()?)
    }

    /// [`Self::pieces_in_space`] of the sheet laid out as `dev`, the sheet's own [`Self::develop`], for a
    /// caller that reads the development too and need not work it out twice.
    #[allow(clippy::type_complexity)]
    pub(crate) fn pieces_in_space_of(
        &self,
        dev: &Development,
    ) -> Option<(Vec<(usize, Rigid3, Region2)>, Vec<(Option<usize>, solidcraft_geom::Aabb3)>)> {
        let (panels, boxes) = self.piece_boxes_in_space_of(dev)?;
        let own = |piece: Option<crate::sheet_surface::Piece>| match piece {
            Some(crate::sheet_surface::Piece::Panel(i)) => Some(i),
            _ => None,
        };
        Some((panels, boxes.into_iter().map(|(piece, b, _)| (own(piece), b)).collect()))
    }

    /// [`Self::pieces_in_space`], with each box's piece of the flat (`None` for a loose piece) and
    /// its metal (see [`PieceMetal`]).
    #[allow(clippy::type_complexity)]
    pub(crate) fn piece_boxes_in_space(
        &self,
    ) -> Option<(Vec<(usize, Rigid3, Region2)>, Vec<(Option<crate::sheet_surface::Piece>, solidcraft_geom::Aabb3, PieceMetal)>)> {
        self.piece_boxes_in_space_of(&self.develop().ok()?)
    }

    /// [`Self::piece_boxes_in_space`] of the sheet laid out as `dev` (see [`Self::pieces_in_space_of`]).
    #[allow(clippy::type_complexity)]
    fn piece_boxes_in_space_of(
        &self,
        dev: &Development,
    ) -> Option<(Vec<(usize, Rigid3, Region2)>, Vec<(Option<crate::sheet_surface::Piece>, solidcraft_geom::Aabb3, PieceMetal)>)> {
        let frames = crate::sheet_surface_cuts::frames(self, dev).ok()?;
        let fold = if self.unfolded { None } else { Some(crate::sheet_surface_convert::fold_onto(&self.sheet, dev, &self.places).ok()?) };
        let pieces = crate::sheet_surface::pieces(dev, &[], &[], &mut crate::sheet::FlatWork::new()).ok()?.geometry;
        let t = self.thickness;
        let mut panels = Vec::new();
        let mut boxes = Vec::new();
        let slab = |frame: &Rigid3, r: &Region2| {
            // Each face of the slab is the outline placed by the frame, an affine map: its box
            // holds it (see [`crate::sheet_surface_cuts::loop_box_in`]).
            let mut b = solidcraft_geom::Aabb3::EMPTY;
            for z in [0.0, t] {
                b = b.union(&crate::sheet_surface_cuts::loop_box_in(&r.outer, |p| frame.point(Vec3::new(p.x, p.y, z))));
            }
            b
        };
        for (piece, region) in &pieces {
            match *piece {
                crate::sheet_surface::Piece::Panel(i) | crate::sheet_surface::Piece::Tab(_, i) => {
                    let (Some(frame), Some(Some(at))) = (frames.get(i).copied().flatten(), dev.placements.get(i)) else { return None };
                    let own = at.inverse().region(region);
                    let flat = matches!(self.sheet.panels.get(i)?.surface, Surface::Plane);
                    boxes.push((Some(*piece), slab(&frame, &own), if flat { PieceMetal::Slab(frame, own.clone()) } else { PieceMetal::Unknown }));
                    if matches!(piece, crate::sheet_surface::Piece::Panel(_)) && flat {
                        panels.push((i, frame, own));
                    }
                }
                crate::sheet_surface::Piece::Zone(z) => {
                    // Folded, a box round the piece of the bend's cylinders the zone lies on (see
                    // [`bent_box`]); laid out flat, its slab's, the flat's placing an affine map.
                    let zone = dev.zones.get(z)?;
                    let (b, metal) = match fold.as_ref() {
                        Some(fold) => (bent_box(&fold.bends.get(zone.joint).copied().flatten()?, region, t, |p| p), PieceMetal::Bent(region.clone())),
                        None => (slab(&self.flat, region), PieceMetal::Unknown),
                    };
                    boxes.push((Some(*piece), b, metal));
                }
            }
        }
        for l in &self.loose {
            let frame = frames.get(l.panel).copied().flatten()?;
            boxes.push((None, slab(&frame, &l.region), PieceMetal::Slab(frame, l.region.clone())));
        }
        Some((panels, boxes))
    }

    /// Whether point `p` (the body's coordinates) touches the sheet's material, within `tol`: in a
    /// flat panel's material through its thickness, in a bend, or in a loose piece.
    pub(crate) fn touches(&self, p: Vec3, tol: f64) -> bool {
        let near = |r: &Region2, q: Vec2| {
            crate::sheet_surface_cuts::region_holds(r, q)
                || std::iter::once(&r.outer)
                    .chain(&r.holes)
                    .flat_map(|l| &l.segs)
                    .any(|s| s.point_at(s.closest_param(q).clamp(0.0, 1.0)).dist(q) <= tol)
        };
        let t = self.thickness;
        let Some((panels, _)) = self.pieces_in_space() else { return true };
        for (_, frame, own) in &panels {
            let q = frame.inverse().point(p);
            if q.z >= -tol && q.z <= t + tol && near(own, Vec2::new(q.x, q.y)) {
                return true;
            }
        }
        let Ok(dev) = self.develop() else { return true };
        let Ok(frames) = crate::sheet_surface_cuts::frames(self, &dev) else { return true };
        for l in &self.loose {
            let Some(frame) = frames.get(l.panel).copied().flatten() else { continue };
            let q = frame.inverse().point(p);
            if q.z >= -tol && q.z <= t + tol && near(&l.region, Vec2::new(q.x, q.y)) {
                return true;
            }
        }
        if self.unfolded {
            return false;
        }
        let Ok(fold) = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places) else { return true };
        dev.zones.iter().any(|z| {
            fold.bends
                .get(z.joint)
                .copied()
                .flatten()
                .and_then(|bent| bent.unwrapped(p))
                .is_some_and(|(flat, depth, _)| depth >= -tol && depth <= t + tol && near(&z.region, flat))
        })
    }

    /// The bend that made the panel of a current body-face name. This is a build-local pick
    /// conversion, not a persistent corner reference. Missing or ambiguous panels/bends return
    /// `None`, and a support panel with no bend on its `b` anchor is not a flange.
    pub fn bend_joint_for_face(&self, name: &str, body: &crate::ModelBody) -> Option<usize> {
        let mut joints = self.parts.iter().enumerate().filter_map(|(face, part)| {
            crate::name_lookup::face_has_name(body, face, name)
                .then_some(part.as_ref())
                .flatten()
                .and_then(|part| self.bend_joint_for_part(&part.part))
        });
        let joint = joints.next()?;
        joints.all(|other| other == joint).then_some(joint)
    }

    fn bend_joint_for_part(&self, part: &SheetPart) -> Option<usize> {
        let panel = self.panel_for_part(part)?;
        let mut bends = self.sheet.joints.iter().enumerate().filter(|(_, joint)| joint.b.panel == panel && matches!(joint.kind, JointKind::Bend(_)));
        let (joint, _) = bends.next()?;
        bends.next().is_none().then_some(joint)
    }

    /// The one panel a face of the body belongs to.
    fn panel_for_part(&self, part: &SheetPart) -> Option<usize> {
        let panel = match part {
            SheetPart::Cap { panel, .. }
            | SheetPart::Rim { panel, .. }
            | SheetPart::Bend { panel, .. }
            | SheetPart::BendEnd { panel, .. }
            | SheetPart::Tab { panel, .. } => panel,
            _ => return None,
        };
        let mut panels = self.sheet.panels.iter().enumerate().filter(|(_, candidate)| &candidate.name == panel);
        let (panel, _) = panels.next()?;
        panels.next().is_none().then_some(panel)
    }

    /// The bend at a corner on `wall`, a picked panel no one bend ends on: the one bend from `wall`
    /// to the panel the corner's other bend `other` starts from. Convert to Sheet Metal hangs its sheet
    /// from one of the faces, which may be a wall: that wall's bend to the floor starts from the
    /// wall, where a flange's bend ends on it (#25526).
    fn bend_from_wall(&self, wall: usize, other: usize) -> Option<usize> {
        let Some(Joint { a: base, kind: JointKind::Bend(_), .. }) = self.sheet.joints.get(other) else { return None };
        let mut bends = self
            .sheet
            .joints
            .iter()
            .enumerate()
            .filter(|(_, joint)| joint.a.panel == wall && joint.b.panel == base.panel && matches!(joint.kind, JointKind::Bend(_)));
        let (joint, _) = bends.next()?;
        bends.next().is_none().then_some(joint)
    }

    /// The panels at the corner of bend joints `first` and `second`, in that order: the panel each
    /// bends to (`b`), as for flanges. Where no rip parts those two, and one bend ends on the
    /// panel the other starts from, that one counts from the panel it starts from: a wall a
    /// converted sheet hangs from (see [`Self::bend_from_wall`]).
    fn corner_panels(&self, first: usize, second: usize) -> Option<[usize; 2]> {
        let bend = |joint| match self.sheet.joints.get(joint) {
            Some(Joint { a, b, kind: JointKind::Bend(_) }) => Some((a.panel, b.panel)),
            _ => None,
        };
        let ((first_from, first_to), (second_from, second_to)) = (bend(first)?, bend(second)?);
        let ripped = |p: usize, q: usize| {
            self.sheet.joints.iter().any(|joint| {
                matches!(joint.kind, JointKind::Rip(_)) && ((joint.a.panel == p && joint.b.panel == q) || (joint.a.panel == q && joint.b.panel == p))
            })
        };
        if !ripped(first_to, second_to) {
            if first_to == second_from && ripped(first_from, second_to) {
                return Some([first_from, second_to]);
            }
            if second_to == first_from && ripped(first_to, second_from) {
                return Some([first_to, second_from]);
            }
        }
        Some([first_to, second_to])
    }

    /// Current body-face indices belonging to the flange made from a named source rim.
    /// Returns no faces for flat, altered, mismatched or unresolved sheets.
    pub fn bend_face_indices(&self, body: &crate::ModelBody, source: &SheetEdgeName) -> Vec<usize> {
        if self.unfolded || self.altered_by.is_some() || self.parts.len() != body.body.face_count() {
            return Vec::new();
        }
        let Ok(joint) = self.bend_joint_for_edge_name(source, body) else { return Vec::new() };
        self.parts
            .iter()
            .enumerate()
            .filter_map(|(index, part)| (part.as_ref().and_then(|part| self.bend_joint_for_part(&part.part)) == Some(joint)).then_some(index))
            .collect()
    }

    /// The uniquely closed planar flange corners in this sheet, in bend-joint order, identified by
    /// their two named source rims. Unsupported or ambiguous corners are not offered.
    pub fn corner_join_sources(&self, body: &crate::ModelBody) -> Vec<[SheetEdgeName; 2]> {
        if self.unfolded || self.altered_by.is_some() {
            return Vec::new();
        }
        // A flange meets a corner at each of its ends, so the same panels and bends come up again
        // and again: each panel's bend and each bend's source rim are looked up once (#28141).
        // Both lookups read only this sheet and `body`, which nothing here changes, and their
        // errors only skip a corner, so a remembered answer is the one a new lookup would give.
        let mut panel_bends: std::collections::BTreeMap<usize, Option<usize>> = std::collections::BTreeMap::new();
        let mut bend = |panel: usize| {
            *panel_bends.entry(panel).or_insert_with(|| {
                let name = &self.sheet.panels.get(panel)?.name;
                self.bend_joint_for_part(&SheetPart::Cap { panel: name.clone(), surface: true })
            })
        };
        let mut bend_sources: std::collections::BTreeMap<usize, Option<SheetEdgeName>> = std::collections::BTreeMap::new();
        let mut source = |joint: usize| bend_sources.entry(joint).or_insert_with(|| self.bend_source_edge(joint, body).ok()).clone();
        let mut corners = std::collections::BTreeMap::new();
        for joint in &self.sheet.joints {
            let JointKind::Rip(rip) = &joint.kind else { continue };
            if joint.a.panel == joint.b.panel
                || ![joint.a.panel, joint.b.panel]
                    .into_iter()
                    .all(|index| self.sheet.panels.get(index).is_some_and(|panel| panel.surface == Surface::Plane))
                || rip.turns.is_empty()
                || !rip.turns.iter().all(|turn| turn.is_finite() && turn.abs() > 1e-9 && turn.abs() < std::f64::consts::PI - 1e-9)
            {
                continue;
            }
            let (Some(first), Some(second)) = (bend(joint.a.panel), bend(joint.b.panel)) else { continue };
            let key = if first < second { [first, second] } else { [second, first] };
            let (Some(first_source), Some(second_source)) = (source(first), source(second)) else { continue };
            match corners.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Some([first_source, second_source]));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.insert(None);
                }
            }
        }
        corners.into_values().flatten().collect()
    }

    /// Resolves two temporary picks on a folded body's flange faces to its bend-joint pair.
    /// The points are in the body's coordinates. Saved parameters must keep the source edges'
    /// [`SheetEdgeName`] identities, not these picks or the returned indices.
    pub fn corner_joints_at(&self, body: &solidcraft_kernel::Body, picks: [Vec3; 2], tol: f64) -> Result<[usize; 2]> {
        if self.unfolded {
            return err("pick corner joins on the folded sheet");
        }
        if !(tol.is_finite() && tol >= 0.0) || !picks.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return err("the corner picks and tolerance must be finite");
        }
        if body.is_mesh() {
            return err("pick corner joins on an exact sheet body");
        }
        let mut joints = [None, None];
        // The panel of each pick, where it is one, for a wall bent from no other.
        let mut walls = [None, None];
        for ((saved, wall), point) in joints.iter_mut().zip(walls.iter_mut()).zip(picks) {
            let faces = body.faces_within(point, tol).map_err(|error| DocError::Invalid(format!("could not query the selected sheet: {error}")))?;
            let mut panels = Vec::new();
            for (face, _) in faces {
                let Some(part) = self.parts.get(face).and_then(Option::as_ref) else { continue };
                panels.extend(self.panel_for_part(&part.part));
                let Some(joint) = self.bend_joint_for_part(&part.part) else {
                    continue;
                };
                if saved.is_some_and(|before| before != joint) {
                    return err("the picked face has more than one flange bend");
                }
                *saved = Some(joint);
            }
            *wall = panels.first().copied().filter(|first| panels.iter().all(|panel| panel == first));
        }
        let [first_wall, second_wall] = walls;
        let found = match joints {
            [Some(first), Some(second)] => Some((first, second)),
            [None, Some(second)] => first_wall.and_then(|wall| self.bend_from_wall(wall, second)).map(|first| (first, second)),
            [Some(first), None] => second_wall.and_then(|wall| self.bend_from_wall(wall, first)).map(|second| (first, second)),
            [None, None] => None,
        };
        let Some((first, second)) = found else {
            return err("the picked face has no unique flange bend");
        };
        if first == second {
            return err("pick faces of two different flange bends");
        }
        Ok([first, second])
    }

    /// How far, in mm, the line from `a` to `b` runs on a face of one of the sheet's flat panels
    /// that it lies across: what [`Self::add_fold`] folds. 0 where it only touches the panel, `None`
    /// where it lies on none.
    pub fn fold_panel_at(&self, a: Vec3, b: Vec3) -> Option<f64> {
        let t = self.sheet.thickness;
        let dev = self.develop().ok()?;
        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places).ok()?;
        let on_face = |z: f64| z.abs() < 1e-4 || (z - t).abs() < 1e-4;
        let runs = self.sheet.panels.iter().zip(&folded.places).filter_map(|(panel, place)| {
            let (Surface::Plane, Some(place)) = (&panel.surface, place) else { return None };
            let back = place.inverse();
            let (qa, qb) = (back.point(a), back.point(b));
            if !(on_face(qa.z) && on_face(qb.z) && (qa.z - qb.z).abs() < 1e-4) {
                return None;
            }
            let (a2, b2) = (Vec2::new(qa.x, qa.y), Vec2::new(qb.x, qb.y));
            let length = a2.dist(b2);
            let at = crate::sheet_surface_convert::crossings_across(&panel.region, (a2, (b2 - a2).normalized()?));
            let (first, last) = at.first().zip(at.last())?;
            // Within the panel from each crossing to the next of a pair.
            let within = |pair: &[f64]| match pair {
                [from, to] => (to.min(length) - from.max(0.0)).max(0.0),
                _ => 0.0,
            };
            (*last >= -1e-9 && *first <= length + 1e-9).then(|| at.chunks(2).map(within).sum::<f64>())
        });
        runs.max_by(f64::total_cmp)
    }

    /// The place of the flat panel whose material holds `p` (a point on or in the folded sheet),
    /// for [`Self::flat`]: where that panel lies, so an unfold keeps it where it is. `None` where
    /// no flat panel holds it.
    pub fn flat_at(&self, p: Vec3) -> Option<Rigid3> {
        self.flat_panel_at(p).map(|(_, at)| at)
    }

    /// Keep the flat panel at `p` where it is: lay the flat in its plane and hold it there.
    /// `None`, and nothing changes, where no flat panel holds the point.
    pub(crate) fn hold_flat_at(&mut self, p: Vec3) -> Option<()> {
        let (i, flat) = self.flat_panel_at(p)?;
        // A flange or hem has no place of its own, and only a placed panel holds the flat.
        self.places.resize(self.sheet.panels.len(), None);
        self.places.get_mut(i)?.get_or_insert(flat);
        let q = flat.inverse().point(p);
        self.flat = flat;
        self.held = Some(Vec2::new(q.x, q.y));
        Some(())
    }

    /// The flat panel whose material holds `p`, and its place.
    fn flat_panel_at(&self, p: Vec3) -> Option<(usize, Rigid3)> {
        let t = self.sheet.thickness;
        let tol = 1e-4 * (1.0 + p.len());
        let dev = self.develop().ok()?;
        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places).ok()?;
        self.sheet.panels.iter().zip(&folded.places).enumerate().find_map(|(i, (panel, place))| {
            let (Surface::Plane, Some(place)) = (&panel.surface, place) else { return None };
            let q = place.inverse().point(p);
            let on = q.z >= -tol && q.z <= t + tol && crate::sheet_surface_cuts::region_holds(&panel.region, Vec2::new(q.x, q.y));
            on.then(|| (i, self.places.get(i).copied().flatten().unwrap_or(*place)))
        })
    }

    /// The far edge of the flange whose bend is joint `j`: its panel's straight edge farthest from
    /// the bend, run with the panel's material on its left; where a further bend starts.
    pub fn far_edge(&self, j: usize) -> Result<FreeEdge> {
        let joint = self.sheet.joints.get(j).ok_or_else(|| DocError::Invalid("the flange has no bend".into()))?;
        let an = joint.b;
        let panel = self.sheet.panels.get(an.panel).ok_or_else(|| DocError::Invalid("the flange has no panel".into()))?;
        // How far into the flange's material from its bend (its material lies right of its anchor).
        let into = |q: Vec2| (q - an.origin).cross(an.dir);
        panel
            .region
            .outer
            .segs
            .iter()
            .filter_map(|s| match *s {
                Seg2::Line { a, b } => Some((into(a).min(into(b)), a, b)),
                _ => None,
            })
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .map(|(_, a, b)| FreeEdge { panel: an.panel, a, b, far_face: false })
            .ok_or_else(|| DocError::Invalid("the flange has no far edge to bend again".into()))
    }

    /// How much of panel `panel` lies flat inside its straight edge `(a, b)`, up to the nearest
    /// bend running parallel to the edge alongside it (the bend that made a flange, at the far
    /// edge of that flange): the distance from the edge in to that bend's anchor, less the bend's
    /// setback (from its anchor to its tangent line on the panel). A bend whose flat lies on its
    /// other side, past it from the edge (one across a slot, say), takes none of the flat beside
    /// the edge and is left out. `None` where no bend runs so.
    fn flat_past_parallel_bend(&self, panel: usize, (a, b): (Vec2, Vec2)) -> Option<f64> {
        let t = self.sheet.thickness;
        self.sheet
            .joints
            .iter()
            .filter_map(|j| match &j.kind {
                JointKind::Bend(bend) => [(&j.a, true), (&j.b, false)]
                    .into_iter()
                    .find(|(an, _)| an.panel == panel)
                    // The bend's flat lies left of its anchor on panel `a`, right of it on `b`.
                    .and_then(|(an, left)| cad_geom::vec_geom::parallel_inside(a, b, an.origin, an.dir, bend.length, left))
                    .map(|inside| inside - bend.setback(t)),
                _ => None,
            })
            .min_by(f64::total_cmp)
    }

    /// The middle of the far edge (see [`Self::far_edge`]) of the flange on panel `panel`, on the
    /// sheet's surface, where its body has it: a pick for a further bend. `None` for a panel no
    /// bend stands on.
    pub fn far_edge_point(&self, panel: usize) -> Option<Vec3> {
        let j = self.sheet.joints.iter().position(|jt| jt.b.panel == panel && matches!(jt.kind, JointKind::Bend(_)))?;
        let e = self.far_edge(j).ok()?;
        let dev = self.develop().ok()?;
        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places).ok()?;
        let m = (e.a + e.b) * 0.5;
        Some(folded.places.get(panel).copied().flatten()?.point(Vec3::new(m.x, m.y, 0.0)))
    }

    /// A path flange: a chain of edge flanges on the free edge at `pick` following `path`, an open
    /// chain of points (the body's coordinates) drawn on a plane across the edge, from the end
    /// nearer the edge. Each line is one flange, its length the flange's height to the outer face
    /// from the virtual sharp, and each corner one bend: the first line's angle to the sheet makes
    /// the first bend, the turn between two lines the next, which way it turns which way it
    /// bends. Returns each flange's bend joint, in order.
    pub fn add_path_flange(&mut self, pick: Vec3, named: Option<FreeEdge>, path: &[Vec3], radius: f64) -> Result<Vec<usize>> {
        let max = crate::sheet::MAX_PATH_LINES;
        if path.len() < 2 || path.len() > max + 1 {
            return err(format!("a path flange's path must have 1…{max} lines"));
        }
        if !path.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return err("the path flange's path is not finite");
        }
        // An edge found by its name may have moved away from the pick.
        let was = named.is_some().then_some(pick);
        let edge = match named {
            Some(edge) => edge,
            None => self.free_edge_at(pick)?.ok_or_else(|| DocError::Invalid("pick an edge of the sheet's top or bottom face".into()))?,
        };
        // The path says which way each bend turns, from the surface, whichever face was picked.
        let edge = FreeEdge { far_face: false, ..edge };
        let (a, _, d) = straight(&edge)?;
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places)?;
        let place = folded.places.get(edge.panel).copied().flatten().ok_or_else(|| DocError::Invalid("the edge's panel has no place".into()))?;
        // The edge's frame: along it, out of the sheet past it, and up from its top (the surface).
        let at = place.point(Vec3::new(a.x, a.y, 0.0));
        let dir = |v: Vec3| place.vector(v);
        let (along, out, up) = (dir(Vec3::new(d.x, d.y, 0.0)), dir(Vec3::new(d.y, -d.x, 0.0)), dir(Vec3::new(0.0, 0.0, -1.0)));
        // The path starts at the end nearer the edge: where it is now, or where it was picked, for
        // a path left where it was drawn.
        let from = |p: Vec3, o: Vec3| {
            let q = p - o;
            (q - along * q.dot(along)).len()
        };
        let off = |p: Vec3| was.map_or(from(p, at), |was| from(p, at).min(from(p, was)));
        let path: Vec<Vec3> = match (path.first(), path.last()) {
            (Some(&f), Some(&l)) if off(l) < off(f) => path.iter().rev().copied().collect(),
            _ => path.to_vec(),
        };
        // Each line's length and its heading in the plane across the edge (out, up).
        let mut lines: Vec<(f64, f64)> = Vec::with_capacity(path.len() - 1);
        for (k, pair) in path.windows(2).enumerate() {
            let [p, q] = pair else { continue };
            let v = *q - *p;
            let len = v.len();
            if !(len > 1e-6) {
                return err(format!("line {} of the path flange's path has no length", k + 1));
            }
            if v.dot(along).abs() > len * 1e-4 {
                return err("draw the path flange's path on a plane across the edge (square to it)");
            }
            let heading = v.dot(up).det_atan2(v.dot(out));
            // A line straight on from the one before lengthens it.
            match lines.last_mut() {
                Some((l, h)) if (heading - *h).abs() < 1e-9 => *l += len,
                _ => lines.push((len, heading)),
            }
        }
        // Each bend's turn: the first from the sheet, the others from the line before; up from the
        // surface is positive.
        let mut turns = Vec::with_capacity(lines.len());
        let mut before = 0.0;
        for (k, &(len, heading)) in lines.iter().enumerate() {
            let mut turn = heading - before;
            while turn > std::f64::consts::PI {
                turn -= std::f64::consts::TAU;
            }
            while turn <= -std::f64::consts::PI {
                turn += std::f64::consts::TAU;
            }
            if !(turn.abs() > 1e-6 && turn.abs() < std::f64::consts::PI - 1e-6) {
                let what = if k == 0 { "the sheet" } else { "the line before it" };
                return err(format!("line {} of the path flange's path runs straight on from {what} or back over it: each line must turn", k + 1));
            }
            turns.push((len, turn));
            before = heading;
        }
        let mut made: Vec<usize> = Vec::with_capacity(turns.len());
        let mut next = edge;
        for (k, &(height, turn)) in turns.iter().enumerate() {
            let line = |e: DocError| match e {
                DocError::Invalid(m) => DocError::Invalid(format!("line {}: {m}", k + 1)),
                e => e,
            };
            // Each bend turns up from its panel's surface (away from the material), or toward
            // the material where the path turns down.
            let flip = turn < 0.0;
            let j = self.add_flange_on(next, height, turn.abs(), radius, "inside", HeightFrom::Outer, flip).map_err(line)?;
            made.push(j);
            if k + 1 < turns.len() {
                next = self.far_edge(j).map_err(line)?;
            }
        }
        Ok(made)
    }

    pub fn add_hem(&mut self, pick: Vec3, length: f64, gap: f64, flip: bool) -> Result<usize> {
        let whole = self
            .free_edge_at(pick)?
            .ok_or_else(|| DocError::Invalid("pick a free edge of the sheet (one no bend, seam or cut runs along)".into()))?;
        let edge = self.edge_left_by_cuts(whole, pick)?;
        let corners = self.hole_corners(&whole, &edge);
        self.add_hem_on(edge, corners, length, gap, flip)
    }

    /// Which ends of `edge`, what the sheet's cuts left of the free edge `whole` (see
    /// [`SurfaceSheet::edge_left_by_cuts`]), are corners of a hole of its panel, at `a` and at `b`:
    /// where `whole` runs along a hole (see [`edge_hole`]), the ends `edge` keeps of it. An end a cut
    /// made is no corner, nor is any end of an edge of the outline.
    pub fn hole_corners(&self, whole: &FreeEdge, edge: &FreeEdge) -> [bool; 2] {
        let on_hole = self.sheet.panels.get(whole.panel).is_some_and(|x| edge_hole(&x.region, whole.a, whole.b).is_some());
        [on_hole && edge.a.dist(whole.a) <= AT_CORNER, on_hole && edge.b.dist(whole.b) <= AT_CORNER]
    }

    /// What the sheet's cuts leave of the free edge `edge` (see [`Cut`]: cuts that cross a joint,
    /// which the panels' outlines don't show): the stretch of it clear of them nearest `pick` (the
    /// body's coordinates), of two as near the first along it, as the edge of the same panel. The
    /// cuts are drawn in the flat; the edge is read there just inside its material, so a cut that
    /// only touches its line from outside leaves it whole. Refused where they took all of it (#17544).
    pub fn edge_left_by_cuts(&self, edge: FreeEdge, pick: Vec3) -> Result<FreeEdge> {
        if self.sheet.cuts.is_empty() {
            return Ok(edge);
        }
        let (a, b, d) = straight(&edge)?;
        let len = a.dist(b);
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let Some(back) = dev.placements.get(edge.panel).copied().flatten().map(|p| p.inverse()) else { return Ok(edge) };
        let cuts: Vec<Region2> =
            self.sheet.cuts.iter().filter_map(|c| dev.placements.get(c.panel).copied().flatten().map(|p| p.then(&back).region(&c.region))).collect();
        // Just inside the material, which lies on the edge's left from `a` to `b`.
        let inset = d.perp() * (len * 1e-7).max(1e-9);
        let (a_in, b_in) = (a + inset, b + inset);
        let line = [Seg2::Line { a: a_in, b: b_in }];
        let mut breaks = vec![0.0, len];
        for r in &cuts {
            for l in std::iter::once(&r.outer).chain(&r.holes) {
                breaks.extend(solidcraft_feature_sheet_metal::crossings(&line, &l.segs).iter().map(|c| (c.4 - a_in).dot(d)));
            }
        }
        breaks.retain(|s| (0.0..=len).contains(s));
        breaks.sort_by(f64::total_cmp);
        let mut left: Vec<(f64, f64)> = Vec::new();
        for w in breaks.windows(2) {
            let (lo, hi) = (w[0], w[1]);
            if !(hi - lo > len * 1e-9) {
                continue;
            }
            let m = a_in + d * ((lo + hi) / 2.0);
            if cuts.iter().any(|r| crate::sheet_surface_cuts::region_holds(r, m)) {
                continue;
            }
            match left.last_mut() {
                Some(last) if last.1 >= lo => last.1 = hi,
                _ => left.push((lo, hi)),
            }
        }
        if left.first().is_some_and(|&(lo, hi)| lo <= 0.0 && hi >= len) {
            return Ok(edge);
        }
        // The pick, in the edge's panel's chart: as far along the edge as it lies.
        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places)?;
        let at = folded.places.get(edge.panel).copied().flatten().map_or(0.0, |place| {
            let q = place.inverse().point(pick);
            (Vec2::new(q.x, q.y) - a).dot(d)
        });
        let away = |s: &(f64, f64)| (s.0 - at).max(at - s.1).max(0.0);
        let (lo, hi) = left
            .into_iter()
            .min_by(|x, y| away(x).total_cmp(&away(y)))
            .ok_or_else(|| DocError::Invalid("a cut has taken that edge away; pick an edge the sheet still has".into()))?;
        Ok(FreeEdge { a: a + d * lo, b: a + d * hi, ..edge })
    }

    /// Where an edge that the sheet's cuts across joints leave inside a flat panel (see [`Cut`]:
    /// no panel's outline shows them) is the free edge nearest `p` (the body's coordinates, see
    /// [`SurfaceSheet::free_edge_at`]), takes what those cuts take from that panel into its
    /// outline, so that the edge is one of the outline's, and returns the panel. The sheet builds
    /// the same: the cuts still take that material from the flat. So it does where the edge is one
    /// of the outline that the cuts shortened, or one with a rounded corner that runs on into an
    /// edge a cut left: the flange's side follows the outline past the round. None where the nearest
    /// edge is one of the outline that they leave whole, or the cuts would part the panel in pieces
    /// (#25042). An outline edge a cut runs through still runs on in the outline, so a pick on
    /// the cut's edge near its end can lie nearer that edge than the reach; the edge the cut left
    /// is the one there.
    /// Where the cuts can't be read in the flat, nothing is taken: the edge is looked for in the
    /// outline as it is.
    /// A stopgap: it goes when cuts across a tangent line move onto the panels' outlines (#34174,
    /// step 2), so don't build anything new on it.
    pub fn take_cuts_into_panel_at(&mut self, p: Vec3) -> Option<usize> {
        if self.sheet.cuts.is_empty() {
            return None;
        }
        let found = self.free_edge_at(p).ok()?;
        self.take_cuts_into_panel_near(p, found).ok().flatten()
    }

    /// [`SurfaceSheet::take_cuts_into_panel_at`] at `p`, where `found` is the free edge of the
    /// outline as it is nearest `p`.
    fn take_cuts_into_panel_near(&mut self, p: Vec3, found: Option<FreeEdge>) -> Result<Option<usize>> {
        // Whether the edge `e` of panel `i` is the edge found before, as long as it was. One the
        // cuts shortened is taken as they left it, or a flange on it would run on past the sheet.
        let along = |i: usize, e: &FreeEdge| {
            found.is_some_and(|f| {
                let s = Seg2::Line { a: f.a, b: f.b };
                let tol = AT_CORNER.max(1e-9 * f.a.dist(f.b));
                let on = |q: Vec2| s.point_at(s.closest_param(q)).dist(q) <= tol;
                f.panel == i && on(e.a) && on(e.b) && f.a.dist(f.b) - e.a.dist(e.b) <= tol
            })
        };
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let folded = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places)?;
        let t = self.sheet.thickness;
        for (i, (panel, place)) in self.sheet.panels.iter().zip(&folded.places).enumerate() {
            let (Surface::Plane, Some(place)) = (&panel.surface, place) else { continue };
            let q = place.inverse().point(p);
            let Some(back) = dev.placements.get(i).copied().flatten().map(|x| x.inverse()) else { continue };
            if !(q.z >= -t - 1e-6 && q.z <= 2.0 * t + 1e-6) {
                continue;
            }
            // The cuts in the panel's chart: through the flat, where every panel's chart has
            // its place.
            let cuts: Vec<Region2> = self
                .sheet
                .cuts
                .iter()
                .filter_map(|c| dev.placements.get(c.panel).copied().flatten().map(|x| x.then(&back).region(&c.region)))
                .map(ccw_region)
                .collect();
            let origins: Vec<RegionOrigins> = cuts.iter().map(RegionOrigins::unknown).collect();
            let mut work = crate::sheet::FlatWork::new();
            let left = crate::sheet_surface::boolean_past_holes(
                std::slice::from_ref(&panel.region),
                &cuts,
                BoolOp::Cut,
                &[self.panel_origins(i)],
                &origins,
                &mut work,
            )?;
            let kept: Vec<usize> = (0..left.geometry.len()).filter(|&k| left.geometry.get(k).is_some_and(|r| width(r) > SLIVER)).collect();
            let [k] = kept.as_slice() else { continue };
            let whole = panel.region.area();
            let (Some(region), Some(source)) = (left.geometry.get(*k).cloned(), left.origins.get(*k).cloned()) else { continue };
            if !(whole - region.area() > 1e-9 * whole.max(1.0)) {
                continue;
            }
            let mut taken = self.clone();
            taken.set_panel_region(i, region, source)?;
            let beside = |sheet: &SurfaceSheet, e: &FreeEdge| sheet.sheet.panels.get(i).map(|x| past_rounds(&x.region, e));
            if taken.free_edge_at(p).ok().flatten().is_some_and(|e| e.panel == i && (!along(i, &e) || beside(self, &e) != beside(&taken, &e))) {
                *self = taken;
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    /// Whether one of the sheet's cuts across joints (see [`Cut`]) left the free edge `e`: just
    /// past its middle, in the flat `dev`, the cut takes the material.
    fn on_a_cut(&self, dev: &Development, e: &FreeEdge) -> bool {
        let at = |panel: usize| dev.placements.get(panel).copied().flatten();
        let (Some(place), Ok((a, b, d))) = (at(e.panel), straight(e)) else { return false };
        // The panel's material lies on the edge's left.
        let past = place.point(a.lerp(b, 0.5) - d.perp() * CUT_REACH);
        self.sheet.cuts.iter().any(|c| at(c.panel).is_some_and(|x| c.region.contains(x.inverse().point(past))))
    }

    /// Gives back from the sheet's cuts across joints (see [`Cut`]) what the panels and bends
    /// added since `before` cover in the flat, and what `panels`, whose outlines took the cuts in
    /// (see [`SurfaceSheet::take_cuts_into_panel_at`]), gained since then. `panels` is empty where
    /// an earlier flange had the outline take them in: then it goes by the edges the flanges are on,
    /// `edges`, and a sheet with none of them on a cut (see [`SurfaceSheet::on_a_cut`]) stays as it
    /// is. A fold across slanted edges leaves cuts too, beside its bend. A flange on an edge
    /// such a cut left lies flat where the cut took the material: the cut takes what was there
    /// when it was made, not what is added on its edge later, as a tab over it fills it (see
    /// `tab_on`). Refused where what it would give back lies on the flat of a panel or a bend
    /// that `before` has: that material would come back too.
    /// A stopgap: it rewrites `Sheet.cuts` from the built flat, and it goes when cuts across a
    /// tangent line move onto the panels' outlines (#34174, step 2), so don't build anything new
    /// on it.
    pub fn give_back_cuts(&mut self, before: &SurfaceSheet, panels: &[usize], edges: &[FreeEdge]) -> Result<()> {
        if self.sheet.cuts.is_empty() {
            return Ok(());
        }
        let (n0, j0) = (before.sheet.panels.len(), before.sheet.joints.len());
        let old = before.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        if panels.is_empty() && !edges.iter().any(|e| before.on_a_cut(&old, e)) {
            return Ok(());
        }
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        // What is new, in the flat: the new panels and bends, and the strips the panels that
        // took the cuts in gained.
        let placed = |d: &Development, i: usize| d.panels.get(i).cloned().flatten().map(|f| f.region);
        // What `before`'s flat holds of panel `i`'s piece, where this flat lays that piece: the
        // two may lay a piece out from different panels (see `develop`).
        let moved = |i: usize, r: Region2| {
            let (Some(was), Some(now)) = (old.placements.get(i).copied().flatten(), dev.placements.get(i).copied().flatten()) else { return None };
            Some(was.inverse().then(&now).region(&r))
        };
        let mut cover: Vec<Region2> = (n0..self.sheet.panels.len()).filter_map(|i| placed(&dev, i)).collect();
        cover.extend(dev.zones.iter().filter(|z| z.joint >= j0).map(|z| z.region.clone()));
        for &i in panels {
            let (Some(now), Some(was)) = (placed(&dev, i), placed(&old, i).and_then(|r| moved(i, r))) else { continue };
            cover.extend(solidcraft_kernel::planar_regions_boolean(&[now], &[was], BoolOp::Cut, 1e-9)?);
        }
        let cover: Vec<Region2> = cover.into_iter().filter(|r| width(r) > SLIVER).map(ccw_region).collect();
        if cover.is_empty() {
            return Ok(());
        }
        let mut work = crate::sheet::FlatWork::new();
        let cover = crate::sheet_surface::planar_union(crate::sheet_surface::Regions::unknown(cover), &mut work)?.geometry;
        // The flat of what was there before, other than the panels whose outlines took the cuts in.
        let mut there: Vec<Region2> = (0..n0).filter(|i| !panels.contains(i)).filter_map(|i| placed(&old, i).and_then(|r| moved(i, r))).collect();
        there.extend(old.zones.iter().filter_map(|z| moved(before.sheet.joints.get(z.joint)?.a.panel, z.region.clone())));
        let mut cuts = Vec::with_capacity(self.sheet.cuts.len());
        for c in &self.sheet.cuts {
            let Some(at) = dev.placements.get(c.panel).copied().flatten() else {
                cuts.push(c.clone());
                continue;
            };
            let flat = at.region(&c.region);
            let back = solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(&flat), &cover, BoolOp::Intersect, 1e-9)?;
            if !(area(&back) > 1e-6) {
                cuts.push(c.clone());
                continue;
            }
            let onto = at.inverse();
            for r in &there {
                let both = solidcraft_kernel::planar_regions_boolean(&back, std::slice::from_ref(r), BoolOp::Intersect, 1e-9)?;
                if area(&both) > 1e-6 {
                    return err(
                        "not supported yet: the flange lies flat where the cut across the bend took material of another panel or bend; make the flange lower, or set its ends back from the corners",
                    );
                }
            }
            let mine: Vec<Region2> = cover.iter().map(|r| onto.region(r)).collect();
            let left = solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(&c.region), &mine, BoolOp::Cut, 1e-9)?;
            // What is left of the cut, however small, stays cut; only the booleans' slivers of no
            // width, where the cover's edge lies along the cut's, are none.
            cuts.extend(left.into_iter().filter(|r| width(r) > SLIVER).map(|r| Cut { panel: c.panel, region: ccw_region(r) }));
        }
        self.sheet.cuts = cuts;
        Ok(())
    }

    /// How far back from each end of the straight free edge `edge`, at `a` and at `b`, a bend
    /// between two walls of one contour flange that runs across the edge's line at that end
    /// starts: its tangent line on the edge's panel, its setback in from the sharp the panel's
    /// outline runs to (measured along the edge). 0 at an end no such bend crosses.
    ///
    /// Only a contour flange's own bends count: its walls are made together, so a hem on one is
    /// always made after them. An edge flange's bend does not: a flange made after a hem does not
    /// shorten it, so one made before must not either, or the part would depend on the order the
    /// two were made in.
    pub fn bend_setbacks_at_ends(&self, edge: &FreeEdge) -> [f64; 2] {
        let Ok((a, b, _)) = straight(edge) else { return [0.0; 2] };
        let t = self.sheet.thickness;
        let made = |k: usize| self.sheet.panels.get(k).and_then(|p| self.recipes.iter().find(|(key, _)| *key == p.name)).map(|(_, m)| m);
        let one_contour = |x: usize, y: usize| match (made(x), made(y)) {
            (Some(PanelMade::Contour { feature: f, .. }), Some(PanelMade::Contour { feature: g, .. })) => f == g,
            _ => false,
        };
        // A contour flange's walls are rectangles whose free edges run square to its bends, so
        // the setback along such an edge is the bend's own. An end lies on a bend that crosses
        // the edge when it is on the bend's anchor on the edge's panel and the other end is not
        // (an edge along the anchor would have both).
        let on =
            |p: Vec2, an: &solidcraft_feature_sheet_metal::Anchor, length: f64| dist_to_segment(p, an.origin, an.origin + an.dir * length) <= 1e-6;
        let back = |p: Vec2, other: Vec2| {
            self.sheet
                .joints
                .iter()
                .filter_map(|j| match &j.kind {
                    JointKind::Bend(bend) if bend.datum == Datum::Sharp && one_contour(j.a.panel, j.b.panel) => [&j.a, &j.b]
                        .into_iter()
                        .find(|an| an.panel == edge.panel && on(p, an, bend.length) && !on(other, an, bend.length))
                        .map(|_| bend.setback(t)),
                    _ => None,
                })
                .filter(|s| s.is_finite())
                .fold(0.0, f64::max)
        };
        [back(a, b), back(b, a)]
    }

    /// Diagnostic only: a hem and an edge flange sharing a panel, with at least one
    /// made by the current feature. Contour bends retain their separate stopping rule;
    /// folds already give their flat panels tangent boundaries. No geometry is changed.
    /// Without the folded places nothing is said: a warning never fails its feature.
    pub(crate) fn hem_bend_overruns_since(&self, first: usize) -> Vec<(Vec3, f64)> {
        use cad_geom::sheet_crossing::bend_end_overruns;
        let mut found = Vec::new();
        let mut folded = None;
        for (h, hem) in self.sheet.joints.iter().enumerate() {
            let JointKind::Bend(hb) = &hem.kind else { continue };
            if hb.angle != std::f64::consts::PI || self.bend_feature(h).is_none() {
                continue;
            }
            for (k, joint) in self.sheet.joints.iter().enumerate() {
                let JointKind::Bend(bend) = &joint.kind else { continue };
                // A path flange's bends past its first are flange bends too.
                let chain = self.sheet.panels.get(joint.b.panel).is_some_and(|p| {
                    self.recipes.iter().any(|(key, made)| *key == p.name && matches!(made, crate::sheet_surface_convert::PanelMade::Chain { .. }))
                });
                if (h < first && k < first) || bend.angle == std::f64::consts::PI || (self.bend_feature(k).is_none() && !chain) {
                    continue;
                }
                for (anchor, inward) in [(&joint.a, 1.0), (&joint.b, -1.0)] {
                    if anchor.panel != hem.a.panel {
                        continue;
                    }
                    let ends = [hem.a.origin, hem.a.origin + hem.a.dir * hb.length];
                    let over = bend_end_overruns(ends, anchor.origin, anchor.dir, bend.length, inward, bend.setback(self.sheet.thickness), 1e-6);
                    for (point, distance) in ends.into_iter().zip(over) {
                        if distance > 1e-6 {
                            let places = folded.get_or_insert_with(|| self.folded_places().unwrap_or_default());
                            if let Some(place) = places.get(hem.a.panel).copied().flatten() {
                                found.push((place.point(point.extend(0.0)), distance));
                            }
                        }
                    }
                }
            }
        }
        found
    }

    /// [`SurfaceSheet::add_hem`] on an edge already found.
    pub fn add_hem_on(&mut self, edge: FreeEdge, corners: [bool; 2], length: f64, gap: f64, flip: bool) -> Result<usize> {
        let (a, b, d) = straight(&edge)?;
        let t = self.sheet.thickness;
        // A NaN gap or length fails every comparison below, so none would refuse it, and an
        // infinite length leaves an infinite leg: neither makes a hem.
        if !gap.is_finite() {
            return err("the hem gap is not finite");
        }
        if !length.is_finite() {
            return err("the hem length is not finite");
        }
        if gap < 0.0 {
            return err("the hem gap must not be negative");
        }
        // The hem's bend keeps an inside radius of half the gap: a gap of 0 is a knife edge.
        if gap == 0.0 {
            return err(
                "the hem gap must be more than 0: the hem's bend keeps an inside radius of half the gap, and no material bends to a knife edge",
            );
        }
        let radius = gap / 2.0;
        let leg = length - (radius + t);
        if leg < 0.0 {
            return err("the hem is shorter than its bend");
        }
        // Over the face opposite the pick: toward the material from the sheet's surface.
        let toward = edge.far_face == flip;
        // On a hole's edge the hem gives up the bend relief's width at each corner of the hole its
        // edge reaches (`corners`, see `hole_corners`), as a flange there does (see `flanges_on`):
        // its flat lies in the hole clear of the hole's sides. An end a cut made gives up nothing.
        let width = if self.reliefs.width >= crate::sheet_surface_convert::MIN_RELIEF { self.reliefs.width } else { 0.0 };
        let inset = (if corners[0] { width } else { 0.0 }, if corners[1] { width } else { 0.0 });
        let len = a.dist(b) - inset.0 - inset.1;
        if !(len > 1e-9) {
            return err(format!(
                "a hem on a hole's edge gives up the bend relief's width, {width:.3} mm, at each corner of the hole: this edge, {:.3} mm long, leaves it no width",
                a.dist(b)
            ));
        }
        // An end of the edge at a bend across it (a contour flange's walls, which run to the
        // bend's sharp) is where the bend starts, not where the edge's line ends: the hem stops
        // at the bend's tangent line, as a flange's set-back counts from there (#29606).
        let back = self.bend_setbacks_at_ends(&edge);
        let inset = (inset.0 + back[0], inset.1 + back[1]);
        let len = len - back[0] - back[1];
        if !(len > 1e-9) {
            return err(format!(
                "this edge, {:.3} mm long, lies within the bends at its ends: a hem stops where a bend starts and can't follow it",
                a.dist(b)
            ));
        }
        let bend = Bend {
            angle: std::f64::consts::PI,
            radius,
            toward_material: toward,
            datum: Datum::Tangent,
            length: len,
            ends: ZoneEnds { near: (0.0, len), far: (0.0, len) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        let panel = self.add_panel("hem", &edge, a + d * inset.0, d, len, leg, bend);
        // Where it meets another hem at a corner of the panel, the two are each the sheet carried
        // on over its edge, and they close the corner where those meet, as flanges do.
        self.close_corners(self.sheet.joints.len() - 1)?;
        Ok(panel)
    }
}

/// [`SurfaceSheet::close_corners`] on `sheet`, its panels where `places` put them in space, its
/// rips parting the flanges by `gap`. Convert closes a converted sheet's corners with it too,
/// before it settles them, with `open_in` the sheet's joints as the body gave them: only a
/// corner the body left open closes, where neither flange is joined there to any of those. (Read
/// on the joints as they were, not as earlier closings left them, so that which corner closes
/// does not depend on the order the bends are met in.) No corner is made at a bend's end that
/// `butt` says butts the next bend of a split edge (by the bend's joint, and whether the end is at
/// its anchors' length or their origin; see [`crate::SurfaceSheet::junctions`]).
///
/// Two flanges closed against each other across a bend (side flanges across a bend) that stand
/// on its outside, so that they part as they rise, would each have to grow past its end to meet
/// the other over the bend: laid flat, the two growths cover the same material beside the bend
/// zone. Such a corner is left open, each flange ending square at the bend's tangent line (see
/// [`OUTSIDE_BEND_OPEN`]), and returned, where the anchors meet in space.
pub(crate) fn close_corners_on(
    sheet: &mut Sheet,
    origins: &[RegionOrigins],
    places: &[Option<Rigid3>],
    gap: f64,
    j: usize,
    open_in: Option<&[Joint]>,
    butt: &dyn Fn(usize, bool) -> bool,
) -> Result<(Vec<Vec3>, Vec<RegionOrigins>)> {
    let mut history_work = crate::sheet::FlatWork::new();
    let mut origins: Vec<_> = if history_work.charge_history(sheet.panels.len().checked_mul(std::mem::size_of::<RegionOrigins>())) {
        (0..sheet.panels.len()).map(|i| origins.get(i).map(|source| copied_origins(source, &mut history_work)).unwrap_or_default()).collect()
    } else {
        Vec::new()
    };
    let mut left_open = Vec::new();
    let t = sheet.thickness;
    let reach_of = |b: &Bend| (b.radius + t) * (b.angle / 2.0).det_tan();
    // A hem: a half turn anchored at its tangent lines, as a half turn has no sharp.
    let hem = |b: &Bend| b.datum == Datum::Tangent && b.angle >= std::f64::consts::PI - 1e-9;
    for k in 0..sheet.joints.len() {
        // The new bend as the corners closed so far left it.
        let Some(Joint { a: on_p, b: on_f, kind: JointKind::Bend(nb) }) = sheet.joints.get(j).cloned() else { return Ok((left_open, origins)) };
        let p = on_p.panel;
        let Some(Joint { a, b, kind: JointKind::Bend(ob) }) = sheet.joints.get(k).cloned() else { continue };
        // Bends anchored at their sharps meet at the corner their sharps make. Two hems meet
        // where their tangent lines on the panel cross, the panel's own corner: each is the
        // sheet carried on over its edge, and they close where those two meet.
        // A hem and a bend of another kind don't close a corner here: a hem has no sharp, so its
        // reach would be unbounded, and a flange made after a hem skips it too.
        let hems = hem(&nb) && hem(&ob);
        if k >= j || (ob.datum != Datum::Sharp && !hems) || hem(&nb) != hem(&ob) {
            continue;
        }
        // The other bend's anchor on the panel and on its flange, and the side of each its
        // material lies on (1 on the left). Across a rip, or across a bend (side flanges across
        // a bend), the bend that stands on the panel beside.
        let (on_q, on_w, side_q) = if a.panel == p {
            (a, b, 1.0)
        } else if b.panel == p {
            (b, a, -1.0)
        } else if ripped(sheet, p, a.panel) || bridge(sheet, p, a.panel).is_some() {
            (a, b, 1.0)
        } else if bridge(sheet, p, b.panel).is_some() {
            (b, a, -1.0)
        } else {
            continue;
        };
        let across = on_q.panel != p;
        let (w, f) = (on_w.panel, on_f.panel);
        if ripped(sheet, f, w) {
            continue;
        }
        // Across a bend, that bend: it ends at the corner with the other two.
        let bridged = if across && !ripped(sheet, p, on_q.panel) { bridge(sheet, p, on_q.panel) } else { None };
        if !matches!(sheet.panels.get(w).map(|x| &x.surface), Some(Surface::Plane)) {
            continue;
        }
        let (Some(Some(pf)), Some(Some(pw))) = (places.get(f), places.get(w)) else { continue };
        // The corner: where the anchors' lines cross on the panel, or across the rip where they
        // meet in space, in each one's chart.
        let (c1, c2) = if across {
            let (Some(Some(pp)), Some(Some(pq))) = (places.get(p), places.get(on_q.panel)) else { continue };
            let line = |place: &Rigid3, an: &Anchor| (place.point(an.origin.extend(0.0)), place.vector(an.dir.extend(0.0)));
            let Some((m1, m2)) = nearest(line(pp, &on_p), line(pq, &on_q)) else { continue };
            if m1.dist(m2) > t * 4.0 {
                continue;
            }
            let chart = |place: &Rigid3, m: Vec3| {
                let q = place.inverse().point(m);
                Vec2::new(q.x, q.y)
            };
            (chart(pp, m1), chart(pq, m2))
        } else {
            let Some(c) = cross_lines((on_p.origin, on_p.dir), (on_q.origin, on_q.dir)) else { continue };
            (c, c)
        };
        let (s1, s2) = ((c1 - on_p.origin).dot(on_p.dir), (c2 - on_q.origin).dot(on_q.dir));
        let nearer = |s: f64, len: f64| if s < len / 2.0 { 0.0 } else { len };
        let (e1, e2) = (nearer(s1, nb.length), nearer(s2, ob.length));
        // A hem's anchors are its tangent lines, so its corner lies at their ends.
        let reach = if hems { t } else { reach_of(&nb) + reach_of(&ob) + t };
        if (s1 - e1).abs() > reach || (s2 - e2).abs() > reach {
            continue;
        }
        // Where the stretches of a split edge meet, the two bends butt: no corner there.
        if butt(j, e1 != 0.0) || butt(k, e2 != 0.0) {
            continue;
        }
        // A corner the panel fills: each bend runs off into the panel's side of the other. (Across
        // a rip the walls' own corner holds them; the flanges' meeting line is checked below.)
        let (into1, into2) = (if e1 == 0.0 { on_p.dir } else { -on_p.dir }, if e2 == 0.0 { on_q.dir } else { -on_q.dir });
        if !across && !(into2.dot(on_p.dir.perp()) > 1e-9 && into1.dot(on_q.dir.perp() * side_q) > 1e-9) {
            continue;
        }
        // A side at the corner held by a third bend (a flange on a panel's end edge): the flanges
        // close against that bend's flange, across the other bend, instead. Looked for on both
        // panels, so that it does not matter which of the two bends was made first.
        let (at_f, at_w) = (on_f.origin + on_f.dir * s1, on_w.origin + on_w.dir * s2);
        if !across && (held_at(sheet, w, at_w, on_w.dir, [j, k], reach) || held_at(sheet, f, at_f, on_f.dir, [j, k], reach)) {
            continue;
        }
        // A corner the body left open, and only that, closes on a converted sheet: neither flange is
        // joined there to anything but its own bend (where five faces meet round an icosahedron's
        // corner, the body's rips and bends there stay as they are).
        if let Some(joints) = open_in
            && (meets(joints, f, at_f, [j, k], reach) || meets(joints, w, at_w, [j, k], reach))
        {
            continue;
        }
        // The bend across, from its anchor on the panel: where the corner lies along it, and its
        // end there.
        let bridged = match bridged {
            Some(m) => {
                let Some(Joint { a: ma, b: mb, kind: JointKind::Bend(mbend) }) = sheet.joints.get(m) else { continue };
                let (on, beyond) = if ma.panel == p { (ma, mb) } else { (mb, ma) };
                let along = |c: Vec2, an: &Anchor| (c - an.origin).dot(an.dir);
                let at = along(c1, on);
                let end = nearer(at, mbend.length);
                // Each of the two bends runs into that bend's line at that end. One that runs along
                // it stands on the wall's far edge (a return on a low wall, beside a wall on the
                // base): however near the corner that edge passes, the two don't meet there.
                let into =
                    |an: &Anchor, m: &Anchor| cross_lines((an.origin, an.dir), (m.origin, m.dir)).is_some_and(|c| (along(c, m) - end).abs() <= reach);
                if (at - end).abs() > reach || !into(&on_p, on) || !into(&on_q, beyond) {
                    continue;
                }
                Some((m, at, end))
            }
            None => None,
        };
        // The line the two flanges' planes meet along, from the corner into the new flange's
        // material (on the right of its anchor), and into the other's too. Flanges in one plane
        // (returns on two walls) meet on the line halving the corner between their bends.
        let line = match pf.z.cross(pw.z).normalized() {
            Some(line) => line,
            // Two hems' legs over the same face whose metal overlaps in height (their gaps
            // within a thickness of each other) meet there too, though not quite in one plane.
            None if pf.z.dot(pw.z) > 0.0 && (pw.shift - pf.shift).dot(pf.z).abs() < if hems { t } else { t * 0.5 } => {
                let away = |place: &Rigid3, an: &Anchor, end: f64| {
                    let d = if end == 0.0 { an.dir } else { -an.dir };
                    place.vector(d.extend(0.0))
                };
                let Some(half) = (away(pf, &on_f, e1) + away(pw, &on_w, e2)).normalized() else { continue };
                half
            }
            None => continue,
        };
        let flat = |v: Vec3| Vec2::new(v.x, v.y);
        let in_f = |l: Vec3| flat(pf.inverse().vector(l));
        let line = if in_f(line).dot(-on_f.dir.perp()) < 0.0 { -line } else { line };
        let side_w = -side_q;
        let (mf, mw) = (in_f(line), flat(pw.inverse().vector(line)));
        if !(mw.dot(on_w.dir.perp() * side_w) > 1e-9) {
            continue;
        }
        // Flanges whose planes meet on a line that runs almost along a bend (a 90 degree flange
        // beside one 3 degrees off the plane) would each be run out along it, `height / tan(angle)`
        // past the panel: a wedge far longer than either flange. Such a corner stays open.
        if [(mf, &on_f), (mw, &on_w)].into_iter().any(|(m, an)| m.normalized().is_none_or(|m| m.cross(an.dir).abs() < MITRE_MIN_SIN)) {
            continue;
        }
        let parts = |m: Vec2, an: &Anchor, e: f64| m.dot(if e == 0.0 { an.dir } else { -an.dir }) < -1e-6;
        // Across a bend, on its outside: the line leans back past the new flange's end, away from
        // its bend, so the flanges part as they rise. Closed, each would grow past its end into
        // the V over the bend; and each, running to the bend's sharp, already lies past the bend's
        // tangent line, so that laid flat the two overlap beside its zone. So the corner is left
        // open, and each flange ends square at the tangent line, as far back from the sharp as the
        // bend sets its outside back: (R + T)·tan(θ/2). (Convert keeps its own rule: it closes
        // only a corner the body left open.)
        if let (Some((m, _, _)), None) = (bridged, open_in)
            && parts(mf, &on_f, e1)
        {
            let Some(JointKind::Bend(mbend)) = sheet.joints.get(m).map(|x| x.kind.clone()) else { continue };
            let back = reach_of(&mbend);
            let cut = |e: f64, len: f64| if e == 0.0 { back } else { len - back };
            let (s_f, s_w) = (cut(e1, nb.length), cut(e2, ob.length));
            // Left as they are, the two would overlap in the flat: a flange that can't be cut
            // back (shorter than the setback, or with a side at the corner that is no straight
            // edge from its bend) is refused, never left to overlap.
            if !(s_f > 1e-9 && s_f < nb.length - 1e-9 && s_w > 1e-9 && s_w < ob.length - 1e-9) {
                return err(OUTSIDE_BEND_UNCUT);
            }
            let (Some(rf), Some(rw)) = (sheet.panels.get(f).map(|x| x.region.clone()), sheet.panels.get(w).map(|x| x.region.clone())) else {
                continue;
            };
            let (Some(MovedSide { region: rf, origins: of, .. }), Some(MovedSide { region: rw, origins: ow, .. })) = (
                to_line(
                    &rf,
                    origins.get(f).map(|source| copied_origins(source, &mut history_work)).unwrap_or_default(),
                    &on_f,
                    -1.0,
                    e1,
                    s_f,
                    -on_f.dir.perp(),
                    t,
                )?,
                to_line(
                    &rw,
                    origins.get(w).map(|source| copied_origins(source, &mut history_work)).unwrap_or_default(),
                    &on_w,
                    side_w,
                    e2,
                    s_w,
                    on_w.dir.perp() * side_w,
                    t,
                )?,
            ) else {
                return err(OUTSIDE_BEND_UNCUT);
            };
            if let Some(x) = sheet.panels.get_mut(f) {
                x.region = rf;
            }
            if let Some(origin) = origins.get_mut(f) {
                *origin = of;
            }
            if let Some(x) = sheet.panels.get_mut(w) {
                x.region = rw;
            }
            if let Some(origin) = origins.get_mut(w) {
                *origin = ow;
            }
            if let Some(Joint { a, b, kind: JointKind::Bend(bend) }) = sheet.joints.get_mut(j) {
                to_corner(a, b, bend, s_f, e1);
            }
            if let Some(Joint { a, b, kind: JointKind::Bend(bend) }) = sheet.joints.get_mut(k) {
                to_corner(a, b, bend, s_w, e2);
            }
            if let Some(Some(pp)) = places.get(p) {
                left_open.push(pp.point(c1.extend(0.0)));
            }
            continue;
        }
        let (Some(rf), Some(rw)) = (sheet.panels.get(f).map(|x| x.region.clone()), sheet.panels.get(w).map(|x| x.region.clone())) else {
            continue;
        };
        // Converting, a relief the body cut at this corner leaves its panels first (see
        // `fill_bites`): the rule's is cut afresh once the corner is settled.
        let (of, ow) = (
            origins.get(f).map(|source| copied_origins(source, &mut history_work)).unwrap_or_default(),
            origins.get(w).map(|source| copied_origins(source, &mut history_work)).unwrap_or_default(),
        );
        let ((rf, of), (rw, ow)) =
            if open_in.is_some() { (fill_bites(&rf, of, at_f, reach), fill_bites(&rw, ow, at_w, reach)) } else { ((rf, of), (rw, ow)) };
        // Do not use the inside-bend thickness band when a `!across && side_q < 0.0` meeting line
        // leans backward out of either panel: exact-anchor corners (e.g. a leaning converted wall)
        // still close as before, while unstretched inside-bend parent panels stay open.
        let band = if !across && side_q < 0.0 && open_in.is_none() && (parts(mf, &on_f, e1) || parts(mw, &on_w, e2)) { 0.0 } else { t };
        let (Some(moved_f), Some(moved_w)) = (to_line(&rf, of, &on_f, -1.0, e1, s1, mf, band)?, to_line(&rw, ow, &on_w, side_w, e2, s2, mw, band)?)
        else {
            continue;
        };
        let (hf, hw) = (moved_f.rise, moved_w.rise);
        let h = hf.min(hw);
        if !(h > 1e-9) {
            continue;
        }
        let (cf, cw) = (on_f.origin + on_f.dir * s1, on_w.origin + on_w.dir * s2);
        // The rip runs with the new flange's material on its left.
        let up = mf.perp().dot(if e1 == 0.0 { on_f.dir } else { -on_f.dir }) > 0.0;
        let way = if up { line } else { -line };
        let ends = |x: Vec2, m: Vec2| if up { [x, x + m * h] } else { [x + m * h, x] };
        let (ef, ew) = (ends(cf, mf), ends(cw, mw));
        // How far the sheet turns across the edge, from the new flange to the other (as
        // Convert reads a rip's turn).
        let (y, into_w) = (pf.z, (-pw.z).cross(way));
        let turn = into_w.dot(y).det_atan2(into_w.dot(way.cross(y)));
        // The flange that reaches past the other keeps the mitre's gap on up its side: set back
        // past the rip's end as far as the rip's lap cuts it below, its side stays one line.
        let lap = Lap::Miter { gap };
        let (cut_f, cut_w) = lap.cuts(turn, t);
        let inward = |m: Vec2, an: &Anchor, end: f64| {
            let along = if end == 0.0 { an.dir } else { -an.dir };
            (along - m * along.dot(m)).normalized()
        };
        let step_back = |moved: MovedSide, m: Vec2, into: Option<Vec2>, cut: f64| {
            let Some(into) = into.filter(|_| moved.rise > h + 1e-9 && cut > 1e-12) else {
                return (moved.region, moved.origins);
            };
            let mut work = crate::sheet::FlatWork::new();
            if trace_tail(&moved.region, &mut work) {
                match solidcraft_feature_sheet_metal::set_back_past_to_line_with_history(
                    &moved.region,
                    moved.base,
                    m,
                    moved.rise + moved.base_ext,
                    h + moved.base_ext,
                    into,
                    cut,
                    moved.collapsed_past,
                ) {
                    Some(result) if !crossed(&result.region.outer) => {
                        let source = tail_origins(&result.outer, moved.origins, &mut work);
                        (result.region, source)
                    }
                    _ => (moved.region, moved.origins),
                }
            } else {
                match set_back_past_to_line(
                    &moved.region,
                    moved.base,
                    m,
                    moved.rise + moved.base_ext,
                    h + moved.base_ext,
                    into,
                    cut,
                    moved.collapsed_past,
                ) {
                    Some(region) if !crossed(&region.outer) => (region, RegionOrigins { outer: Vec::new(), holes: moved.origins.holes }),
                    _ => (moved.region, moved.origins),
                }
            }
        };
        let (rf, of) = step_back(moved_f, mf, inward(mf, &on_f, e1), cut_f);
        let (rw, ow) = step_back(moved_w, mw, inward(mw, &on_w, e2), cut_w);
        if let Some(x) = sheet.panels.get_mut(f) {
            x.region = rf;
        }
        if let Some(origin) = origins.get_mut(f) {
            *origin = of;
        }
        if let Some(x) = sheet.panels.get_mut(w) {
            x.region = rw;
        }
        if let Some(origin) = origins.get_mut(w) {
            *origin = ow;
        }
        if open_in.is_some()
            && let Some(x) = sheet.panels.get_mut(p)
        {
            let source = origins.get(p).map(|source| copied_origins(source, &mut history_work)).unwrap_or_default();
            let (region, source) = fill_bites(&x.region, source, c1, reach);
            x.region = region;
            if let Some(origin) = origins.get_mut(p) {
                *origin = source;
            }
        }
        // Each bend's edge runs to the corner.
        if let Some(Joint { a, b, kind: JointKind::Bend(bend) }) = sheet.joints.get_mut(j) {
            to_corner(a, b, bend, s1, e1);
        }
        if let Some(Joint { a, b, kind: JointKind::Bend(bend) }) = sheet.joints.get_mut(k) {
            to_corner(a, b, bend, s2, e2);
        }
        if let Some((m, at, end)) = bridged
            && let Some(Joint { a, b, kind: JointKind::Bend(bend) }) = sheet.joints.get_mut(m)
        {
            to_corner(a, b, bend, at, end);
        }
        let [f0, f1] = ef;
        let [w0, w1] = ew;
        let (df, dw) = ((f1 - f0) * (1.0 / h), (w1 - w0) * (1.0 / h));
        sheet.joints.push(Joint {
            a: Anchor { panel: f, origin: f0, dir: df },
            b: Anchor { panel: w, origin: w0, dir: dw },
            kind: JointKind::Rip(Rip {
                edges: (vec![f0, f1], vec![w0, w1]),
                curves: (vec![Seg2::Line { a: f0, b: f1 }], vec![Seg2::Line { a: w0, b: w1 }]),
                turns: vec![turn, turn],
                lap: Lap::Miter { gap },
                source: None,
            }),
        });
    }
    Ok((left_open, origins))
}

/// The least sine of the angle a mitre line may make with a flange's bend, 15 degrees: leaner, and
/// the mitre would run the flange's end out `height / tan(angle)`, more than 3.7 times its height.
const MITRE_MIN_SIN: f64 = 0.258_819_045_102_520_74;

/// Least sine of the angle between a corner's line and a flange's bend at which the flange counts as
/// ending square to it: within 15° (`cos 15°`; see [`SurfaceSheet::covering_wall`]).
const SQUARE_SIN: f64 = 0.965_925_826_289_068_3;

/// The sine of that angle below which the flange ends far off square: more than 41° (`cos 41°`).
/// A 90° wall beside a 45° flange is 45° off. Beside a 60° or 120° flange it is 30° off, and there
/// the two are cut back alike.
const SLANTED_SIN: f64 = 0.754_709_580_222_772;

/// The warning of a hem whose edge runs into a bend at an end: it stops where the bend starts
/// (#29606).
pub const HEM_STOPS_AT_BEND: &str = "stops where the bend beside it starts: a hem can't follow a bend";
/// What a Flange says of a corner [`close_corners_on`] leaves open on the outside of a bend.
pub const OUTSIDE_BEND_OPEN: &str = "are left open: closed, the flanges would overlap in the flat pattern";
/// Two flanges on the outside of a bend that can't be cut back to it, so that they would overlap
/// in the flat.
const OUTSIDE_BEND_UNCUT: &str = "not supported yet: flanges on the outside of a bend that can't end at it (a flange shorter than the bend's setback, or a side at the corner that is not straight); they would overlap in the flat pattern";

/// Whether panels `i` and `k` meet at a rip (two walls mitred at a corner).
fn ripped(sheet: &Sheet, i: usize, k: usize) -> bool {
    i != k
        && sheet
            .joints
            .iter()
            .any(|j| matches!(j.kind, JointKind::Rip(_)) && ((j.a.panel == i && j.b.panel == k) || (j.a.panel == k && j.b.panel == i)))
}

/// The bend anchored at its sharps that joins panels `i` and `k`, if one does.
fn bridge(sheet: &Sheet, i: usize, k: usize) -> Option<usize> {
    if i == k {
        return None;
    }
    sheet.joints.iter().position(|j| {
        matches!(&j.kind, JointKind::Bend(b) if b.datum == Datum::Sharp) && ((j.a.panel == i && j.b.panel == k) || (j.a.panel == k && j.b.panel == i))
    })
}

/// Whether a bend other than `skip`'s stands on panel `w` across the line through `at` along
/// `along` (in the panel's chart), its anchor passing within `reach` of `at`: there the
/// panel's side is that bend's, as where a flange stands on a wall's end edge beside the
/// wall's own bend. A bend running along the line (a hem along the wall's far edge) holds no
/// side there.
fn held_at(sheet: &Sheet, w: usize, at: Vec2, along: Vec2, skip: [usize; 2], reach: f64) -> bool {
    sheet.joints.iter().enumerate().any(|(m, j)| {
        let JointKind::Bend(bend) = &j.kind else { return false };
        !skip.contains(&m)
            && [&j.a, &j.b].into_iter().any(|an| {
                an.panel == w && an.dir.cross(along).abs() > 0.1 && dist_to_segment(at, an.origin, an.origin + an.dir * bend.length) <= reach
            })
    })
}

/// Whether a joint of `joints` other than `skip`'s runs on panel `x` within `reach` of the point
/// `at` of its chart: a bend along its anchor, a rip along its edge on `x`, a seam on its anchor's line.
fn meets(joints: &[Joint], x: usize, at: Vec2, skip: [usize; 2], reach: f64) -> bool {
    let near = |pts: &[Vec2]| pts.windows(2).any(|w| dist_to_segment(at, w[0], w[1]) <= reach);
    joints.iter().enumerate().any(|(m, jt)| {
        !skip.contains(&m)
            && match &jt.kind {
                JointKind::Bend(bend) => {
                    [&jt.a, &jt.b].into_iter().any(|an| an.panel == x && dist_to_segment(at, an.origin, an.origin + an.dir * bend.length) <= reach)
                }
                JointKind::Rip(rip) => (jt.a.panel == x && near(&rip.edges.0)) || (jt.b.panel == x && near(&rip.edges.1)),
                JointKind::Seam => [&jt.a, &jt.b].into_iter().any(|an| an.panel == x && (at - an.origin).cross(an.dir).abs() <= reach),
            }
    })
}

/// Why a fold's side can't be the one that moves, where the other side perhaps can (see
/// [`SurfaceSheet::add_fold`]): the side that stays would fall apart.
const FOLD_FIXED_APART: &str = "the fold cuts its panel into more than one piece on its fixed side: not supported yet";
/// A piece that folds hanging from chords of the fold's line on either side of material that
/// doesn't fold with it (the ring round a tongue's slot, the tongue's root between): one bend
/// along all of them would lie over that material's own zone, and one for each would close a
/// ring of bends.
/// A gap in a fold's bend zone where another panel or bend lies in the flat (a tongue folded
/// before, lying in its slot): the gap's cut would take that material too.
const FOLD_ZONE_OVER_FLAT_PANEL: &str =
    "not supported yet: a fold whose bend zone crosses a cut-out where a part folded before lies in the flat pattern";
const FOLD_ROUND_MATERIAL: &str = "not supported yet: a fold whose folding piece runs round another piece that bends on the same line or stays";

/// The fixed point lies on a piece only its own side's fold frees (a tongue): the fold can't
/// keep it still.
const FOLD_FIXED_ON_FREED: &str = "the fold's fixed point lies on a piece the fold frees: put it on the material that stays";

/// How far past a half turn a fold's angle may come by rounding and still be a half turn.
const HALF_TURN_ROUNDING: f64 = 1e-9;

/// A half turn's outer faces are parallel: the lines of the two never meet.
const FOLD_MOULD_HALF_TURN: &str = "a fold of 180° has no mould line, as its outer faces never meet: use position centerline, start or end";

/// How many chords past the ones a fold's line is drawn across are tried in every combination for
/// the fewest that part the panel (see [`SurfaceSheet::plan_fold`]), each try a walk over the
/// pieces the chords leave; past them, the nearest one, two, and so on, less each of those the
/// panel parts without.
const MOST_CHORDS_TRIED: usize = 16;

/// A fold's zone reaching a joint of its panel that can't go with either side: a bend, or
/// another joint; and a fold across a rip (a wall mitred to the next) that would turn the wall
/// into the next one.
const FOLD_THROUGH_BEND: &str = "not supported yet: a fold through a flange's bend";
const ZONE_ON_JOINT: &str = "the fold's bend zone reaches or crosses another joint of its panel: not supported yet";
const FOLD_INTO_NEIGHBOR: &str =
    "not supported yet: a fold across a mitred corner that turns its wall into the next one, across the rip between them";

/// Whether the straight run `a`–`b` lies along a straight segment of region `r`'s outline: both
/// its ends on the segment's line and its middle within the segment, to a rounding ([`ON_LAP`]), as
/// [`SurfaceSheet::joint_along`] takes an edge on an anchor.
fn runs_along(r: &Region2, a: Vec2, b: Vec2) -> bool {
    let mid = a.lerp(b, 0.5);
    std::iter::once(&r.outer).chain(&r.holes).flat_map(|l| &l.segs).any(|s| match *s {
        Seg2::Line { a: p, b: q } => {
            let d = q - p;
            let len = d.len();
            let off = |x: Vec2| d.cross(x - p).abs() / len;
            let along = (mid - p).dot(d) / len;
            len > 0.0 && off(a) <= ON_LAP && off(b) <= ON_LAP && along >= -ON_LAP && along <= len + ON_LAP
        }
        _ => false,
    })
}

/// How far (mm) a rip's cut may differ along it and still be one cut, as the development takes it.
const RIP_EVEN: f64 = 1e-9;

/// How near (mm) an edge's end lies to a line of a rip's lap band to be on it, and how long a
/// stretch along the rip must be to be one: a rounding, as [`SurfaceSheet::joint_along`] takes an
/// edge on an anchor.
const ON_LAP: f64 = 1e-6;

/// How far (mm) a fold's zone reaches along its line past a curved end of the outline: past the
/// sag of the chords the end was measured on (1e-4 mm), so that the zone holds the curve's bulge.
/// What lies past the curve is cut off again.
const CURVE_REACH: f64 = 1e-3;

/// How far (mm) past an edge a point is taken to ask whether a cut left the edge.
const CUT_REACH: f64 = 1e-6;

/// How wide (mm) a piece the planar booleans leave must be to be one: where two of their edges
/// coincide they leave slivers of no width, about their tolerance (1e-9 mm) across.
pub(crate) const SLIVER: f64 = 1e-8;

/// One stretch of an edge to bend (see [`SurfaceSheet::flanges_on`]), worked out on the sheet as
/// it was before any stretch of the edge moved it: its bend's angle and side, the virtual sharp
/// past the bend's start, its leg past the bend, and how far the edge moves out to the sharp (in
/// where negative); whether its start and its end are junctions with the stretches beside it; its
/// anchor's ends; and the ends, on the edge's line, of the strip the edge's move takes or adds.
struct FlangeRun {
    angle: f64,
    ends: FlangeEnds,
    toward: bool,
    sharp: f64,
    leg: f64,
    by: f64,
    junction: (bool, bool),
    anchor: (Vec2, Vec2),
    strip: (Vec2, Vec2),
    slants: (f64, f64),
}

/// How an edge flange's ends stand against its edge's ends: at the edge's start (met first walking
/// along it with the sheet on the left, seen from the sheet's top face; the edge's `b` in the
/// panel's chart, which is drawn on the other face) and at its end. A set-back stops the flange, its
/// bend with it, that far short of the edge's end; the panel keeps its edge beyond and the bend
/// relief is cut beside the bend's end. An extension carries the flange's flat past the bend's end
/// that far, from the bend's tangent line out; the bend stays as long as the edge.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FlangeEnds {
    pub setback: (f64, f64),
    pub extension: (f64, f64),
}

impl FlangeEnds {
    /// These ends at the edge `edge`, one of a feature's `edges`: at a corner where it meets another
    /// of them, a flange neither stops short nor runs on, for the feature closes that corner as it
    /// would without them.
    pub(crate) fn at(self, edge: &FreeEdge, edges: &[FreeEdge]) -> FlangeEnds {
        let free =
            |p: Vec2| !edges.iter().any(|o| o.panel == edge.panel && !o.is_same_edge(edge) && (o.a.dist(p) <= AT_CORNER || o.b.dist(p) <= AT_CORNER));
        let keep = |on: bool, v: f64| if on { v } else { 0.0 };
        let (start, end) = (free(edge.b), free(edge.a));
        FlangeEnds {
            setback: (keep(start, self.setback.0), keep(end, self.setback.1)),
            extension: (keep(start, self.extension.0), keep(end, self.extension.1)),
        }
    }

    /// These ends, their set-backs measured from `gaps` outside the edge (the start's and the
    /// end's), measured from the edge's own ends. One that stops short of the edge is none; one
    /// that stops at its end ends square there, as it was asked to.
    pub(crate) fn from_outside(self, gaps: (f64, f64)) -> FlangeEnds {
        let inside = |setback: f64, gap: f64| match setback - gap {
            _ if gap <= 0.0 || setback <= 0.0 => setback,
            left if left.abs() <= ON_EDGE => f64::MIN_POSITIVE,
            left => left.max(0.0),
        };
        FlangeEnds { setback: (inside(self.setback.0, gaps.0), inside(self.setback.1, gaps.1)), ..self }
    }

    pub(crate) fn check(&self) -> Result<()> {
        for v in [self.setback.0, self.setback.1, self.extension.0, self.extension.1] {
            if !(v.is_finite() && v >= 0.0) {
                return err("a flange's set-backs and extensions must be zero or more");
            }
        }
        Ok(())
    }
}

/// A flange [`SurfaceSheet::flanges_on`] laid on with square sides, because the sides it carries on
/// from the edges beside it would cross before it reaches its height (#19833): its bend's joint,
/// those sides' slants at its start and at its end (see `edge_slants`), and its square sides as
/// laid on, each from its foot on the bend to the flange's far edge, in the flange's chart. A
/// side another bend meets at its corner is replaced there when the corners are closed, so
/// whether the sides cross is known only then (see [`SurfaceSheet::slant_open_sides`]).
#[derive(Clone, Copy, Debug)]
pub struct SquareSides {
    joint: usize,
    slants: (f64, f64),
    sides: [[Vec2; 2]; 2],
}

/// Which pieces on the side that moves a fold's line frees (see [`SurfaceSheet::plan_fold`]).
#[derive(Clone, Copy, PartialEq)]
enum Frees {
    /// Those that lie past the start of the bend's zone.
    PastLine,
    /// Those that reach back past the line's ends too, beside the strip that bends (#20001).
    ReachingBack,
}

/// A fold worked out before anything of the sheet changes (see [`SurfaceSheet::add_fold`]).
struct FoldPlan {
    /// The way to the side that moves, the way along the fold's line (the side that stays on its
    /// left), and the zone's start line `x · n = s0` and its width.
    n: Vec2,
    u: Vec2,
    s0: f64,
    ba: f64,
    /// What of the panel stays.
    stays: Region2,
    stays_origin: RegionOrigins,
    moves: Vec<FoldPiece>,
    /// What is cut from the flat in the zones, in the panel's chart.
    cuts: Vec<Region2>,
    /// The anchors on the panel that go with a piece that folds: the joint, whether it is its `a`
    /// anchor, and the piece's panel.
    anchors: Vec<(usize, bool, usize)>,
    /// The rips the zone parts: the joint, its stretch that stays (in its place) and its stretch
    /// that folds (a joint of its own).
    rips: Vec<(usize, Joint, Joint)>,
    /// The sheet's cuts, recesses, countersinks, loose pieces and beads that go with a piece that
    /// folds: each one's index, and the piece's panel.
    moved_cuts: Vec<(usize, usize)>,
    recesses: Vec<(usize, usize)>,
    countersinks: Vec<(usize, usize)>,
    loose: Vec<(usize, usize)>,
    beads: Vec<(usize, usize)>,
}

/// A piece of a panel that a fold folds: its panel to be, its material, its bend, where its
/// anchors start along the fold's line, and how far along the line it and its zone reach.
struct FoldPiece {
    panel: usize,
    region: Region2,
    origins: RegionOrigins,
    bend: Bend,
    start: f64,
    span: (f64, f64),
}

/// What a fold works on, whichever side stays (see [`SurfaceSheet::add_fold`]): the panel the
/// line lies on and where it lies in space, where every panel lies, the panel's material, the
/// line in its chart (as drawn) and the way across it to its right seen from the sheet's surface
/// (`d.perp()`, `d` the line's way: the chart's `z` runs into the material), the bend, and each
/// panel's flat area.
struct FoldSetup {
    i: usize,
    piece: Vec<usize>,
    place: Rigid3,
    places: Vec<Option<Rigid3>>,
    region: Region2,
    cuts: Vec<Region2>,
    line: [Vec2; 2],
    across: Vec2,
    bend: Bend,
    flat_area: Vec<f64>,
}

/// What of `region` lies between the lines `x · n = from` and `x · n = to` (`n` a unit vector).
pub(crate) fn band(region: &Region2, n: Vec2, from: f64, to: f64) -> Result<Vec<Region2>> {
    let b = crate::sheet_surface_cuts::loop_box(&region.outer);
    let big = (b.size().len() + b.min.len() + b.max.len() + 1.0) * 4.0;
    let d = n.perp();
    let corners = [n * from - d * big, n * from + d * big, n * to + d * big, n * to - d * big];
    let strip = Region2 { outer: Loop2::polygon(&corners).ccw(), holes: Vec::new() };
    let tol = (b.size().len() * 1e-9).max(1e-9);
    Ok(solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(region), std::slice::from_ref(&strip), BoolOp::Intersect, tol)?)
}

/// The least and the greatest of `x · w` over a region's outline, read off the points of its
/// curves furthest along `w` and against it (see [`crate::sheet_surface_cuts::extremes`]): the
/// outline's own where it is made of lines and arcs, and reaching at least as far where it has
/// any other curve.
pub(crate) fn extent(r: &Region2, w: Vec2) -> (f64, f64) {
    let pts = r.outer.segs.iter().flat_map(|s| crate::sheet_surface_cuts::extremes(s, &[w]));
    pts.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| (lo.min(q.dot(w)), hi.max(q.dot(w))))
}

/// Where a fold's bend zone starts across its line, the line at `l` along `n` (toward the side
/// that moves), for `position`; the zone is `ba` wide, on the panel `region` of a sheet `t` thick.
/// `None` for a position no fold has. At the mould line the zone starts (R + T)·tan(θ/2) back
/// from the line: a half turn has no mould line, and one whose zone would start past the panel's
/// edge on the side that stays is refused for that.
fn zone_start(position: &str, (l, n): (f64, Vec2), ba: f64, bend: &Bend, t: f64, region: &Region2) -> Result<Option<f64>> {
    Ok(Some(match position {
        "centerline" | "center" | "centre" => l - ba / 2.0,
        "start" => l,
        "end" => l - ba,
        "mould" | "mold" => {
            if bend.angle >= std::f64::consts::PI - 1e-6 {
                return err(FOLD_MOULD_HALF_TURN);
            }
            let back = (bend.radius + t) * (bend.angle / 2.0).det_tan();
            if l - back < extent(region, n).0 - (ba.max(t) * 1e-6).max(1e-9) {
                return err(format!(
                    "at its mould line the fold's bend starts {back:.3} mm from the line, past the panel's edge on the side that stays: use position centerline, start or end"
                ));
            }
            l - back
        }
        _ => return Ok(None),
    }))
}

/// Where the straight edges of a region's outline run along the line `x · n = level`, within
/// `tol` of it: each one's stretch along `u`.
pub(crate) fn edges_on(r: &Region2, (n, u): (Vec2, Vec2), level: f64, tol: f64) -> Vec<(f64, f64)> {
    r.outer
        .segs
        .iter()
        .filter_map(|s| match *s {
            Seg2::Line { a, b } if (a.dot(n) - level).abs() <= tol && (b.dot(n) - level).abs() <= tol && a.dist(b) > tol => {
                Some((a.dot(u).min(b.dot(u)), a.dot(u).max(b.dot(u))))
            }
            _ => None,
        })
        .collect()
}

/// Whether region `r` reaches its least and its greatest extent along `u` (`lo` and `hi`) only on
/// curves: past such an end a fold's zone reaches [`CURVE_REACH`] more; past a straight edge it
/// ends on the edge.
fn curved_ends(r: &Region2, u: Vec2, lo: f64, hi: f64, tol: f64) -> (bool, bool) {
    let straight = |at: f64| {
        std::iter::once(&r.outer).chain(&r.holes).flat_map(|l| &l.segs).any(|s| match *s {
            Seg2::Line { a, b } => (a.dot(u) - at).abs() <= tol || (b.dot(u) - at).abs() <= tol,
            _ => false,
        })
    };
    (!straight(lo), !straight(hi))
}

/// Where the straight edges of any loop of a region (its outline and its holes) run along the
/// line `x · n = level` (see [`edges_on`]): a piece of a panel cut along a fold's chord meets the
/// chord on a hole where the material runs round it (the plate round a tongue's slot).
fn edges_on_any(r: &Region2, (n, u): (Vec2, Vec2), level: f64, tol: f64) -> Vec<(f64, f64)> {
    std::iter::once(&r.outer).chain(&r.holes).flat_map(|l| edges_on(&Region2 { outer: l.clone(), holes: Vec::new() }, (n, u), level, tol)).collect()
}

/// Whether any of the stretches `a` overlaps any of `b` by more than `tol`.
fn overlap(a: &[(f64, f64)], b: &[(f64, f64)], tol: f64) -> bool {
    a.iter().any(|x| b.iter().any(|y| x.1.min(y.1) - x.0.max(y.0) > tol))
}

/// How wide a region is on average: twice its area over the length of its loops.
pub(crate) fn width(r: &Region2) -> f64 {
    let around: f64 = std::iter::once(&r.outer).chain(&r.holes).flat_map(|l| &l.segs).map(|s| s.length()).sum();
    if around > 0.0 { 2.0 * r.area() / around } else { 0.0 }
}

/// A rip of a panel that a fold's zone crosses (the zone along `n` from the line `x · n = s0`, a
/// width `ba` across), parted where the zone's lines cross it: its stretch on the side that
/// stays, which keeps the other panel's edge across the zone too, so that the other panel's cut
/// runs on unbroken; its stretch on the side that folds, moved to panel `folds`; what the rip's
/// cut takes from the zone (the panel's edge moved into its material, as the development cuts
/// it), so that the zone's end runs on along the panel's cut edge from the corner the cut leaves
/// on one side of the zone to the one it leaves on the other; and that cut edge, a point of it
/// and the way into the panel's material. `on_a`: the panel is the rip's `a` side. None where the
/// rip isn't one straight edge cut alike all along, has an end in the zone, or runs so nearly
/// along the zone that the panels' cut corners would not lie where its cut edge meets the zone's
/// lines.
#[allow(clippy::too_many_arguments)]
fn part_rip(
    joint: &Joint,
    rip: &Rip,
    on_a: bool,
    folds: usize,
    (n, s0, ba): (Vec2, f64, f64),
    t: f64,
    tol: f64,
) -> Option<(Joint, Joint, Option<Region2>, (Vec2, Vec2))> {
    let (mine, other) = if on_a { (&rip.edges.0, &rip.edges.1) } else { (&rip.edges.1, &rip.edges.0) };
    let ([e0, e1], [o0, o1], [t0, t1]) = (mine.as_slice(), other.as_slice(), rip.turns.as_slice()) else { return None };
    let (e0, e1, o0, o1) = (*e0, *e1, *o0, *o1);
    let straight = |c: &[Seg2]| c.is_empty() || matches!(c, [Seg2::Line { .. }]);
    let cut = |turn: f64| {
        let (a, b) = rip.lap.cuts(turn, t);
        if on_a { a } else { b }
    };
    let c = cut(*t0);
    if !(straight(&rip.curves.0) && straight(&rip.curves.1)) || (cut(*t1) - c).abs() > RIP_EVEN {
        return None;
    }
    let side = |q: Vec2| q.dot(n) - s0;
    let (se0, se1) = (side(e0), side(e1));
    let dir = (e1 - e0).normalized()?;
    // Past the zone at both ends, and across it steeply enough that the development's joins of the
    // panels' cut edges to the zone's lines come out where the lines cross.
    if !(se0.min(se1) < -tol && se0.max(se1) > ba + tol) || dir.dot(n).abs() < 0.5 {
        return None;
    }
    let at = |level: f64| (level - se0) / (se1 - se0);
    let on = |p: Vec2, q: Vec2, x: f64| p + (q - p) * x;
    let (tn, tf) = (at(0.0), at(ba));
    let (pn, pf, qf) = (on(e0, e1, tn), on(e0, e1, tf), on(o0, o1, tf));
    let (stay, fold) = if se0 < se1 { (([e0, pn], [o0, qf]), ([pf, e1], [qf, o1])) } else { (([pn, e1], [qf, o1]), ([e0, pf], [o0, qf])) };
    let part = |(mine, other): ([Vec2; 2], [Vec2; 2]), panel: Option<usize>| {
        let (ea, eb) = if on_a { (mine, other) } else { (other, mine) };
        let line = |e: [Vec2; 2], had: &[Seg2]| if had.is_empty() { Vec::new() } else { vec![Seg2::Line { a: e[0], b: e[1] }] };
        let (mut a, mut b) = (joint.a, joint.b);
        (a.origin, b.origin) = (ea[0], eb[0]);
        if let Some(p) = panel {
            if on_a {
                a.panel = p;
            } else {
                b.panel = p;
            }
        }
        let edges = (ea.to_vec(), eb.to_vec());
        let curves = (line(ea, &rip.curves.0), line(eb, &rip.curves.1));
        Joint { a, b, kind: JointKind::Rip(Rip { edges, curves, turns: rip.turns.clone(), lap: rip.lap, source: rip.source }) }
    };
    // The panel's cut edge: its edge moved into its material, on the left of the rip's way on its
    // `a` panel and on the right on its `b` one.
    let into = if on_a { dir.perp() } else { -dir.perp() };
    let from = e0 + into * c;
    let lap = (c > RIP_EVEN).then(|| {
        let x = |level: f64| from + dir * ((level - side(from)) / dir.dot(n));
        Region2 { outer: Loop2::polygon(&[pn, pf, x(ba), x(0.0)]).ccw(), holes: Vec::new() }
    });
    Some((part(stay, None), part(fold, Some(folds)), lap, (from, into)))
}

/// Where a fold's `joint` puts one of its panels in space with the other at `at` (the `a` panel
/// held where `held_a`, else the `b` panel), and its bend there: as the sheet's fold carries one
/// from the other. Both panels' charts are the flat's.
fn folded_joint(t: f64, k_factor: f64, joint: &Joint, at: Rigid3, held_a: bool) -> Option<(Rigid3, solidcraft_feature_sheet_metal::Bent)> {
    let mut pair = joint.clone();
    (pair.a.panel, pair.b.panel) = (0, 1);
    let sheet = solidcraft_feature_sheet_metal::Sheet {
        thickness: t,
        k_factor,
        panels: vec![Panel::default(), Panel::default()],
        joints: vec![pair],
        ..Default::default()
    };
    let (held, other) = if held_a { (0, 1) } else { (1, 0) };
    let dev = develop(&sheet, &[(held, solidcraft_feature_sheet_metal::Rigid2::IDENTITY)]).ok()?;
    let fold = solidcraft_feature_sheet_metal::fold(&sheet, &dev, &[at]).ok()?;
    Some((fold.places.get(other).copied().flatten()?, fold.bends.first().copied().flatten()?))
}

/// Whether what a fold moves keeps clear of the panel beyond a rip the fold parts (`other`, at
/// `there`, a plane `t` thick): its zone's pieces `zone` (in the flat, which `bent` folds) and its
/// panel's piece `piece` (in its chart, at `moved`) lie wholly on the far side of the other
/// panel's surface from its material; or, where the fold turns toward its own panel's material
/// (`toward`), wholly on that side of its panel's surface (at `here`, where nothing has turned,
/// as a bend toward the material never comes back across it) with the other panel wholly on the
/// other side. Both are planes that part the two. `None` where an edge isn't straight, so that
/// this can't be told exactly.
#[allow(clippy::too_many_arguments)]
fn keeps_clear(
    zone: &[Region2],
    piece: &Region2,
    (bent, moved, here): (&solidcraft_feature_sheet_metal::Bent, Rigid3, Rigid3),
    toward: bool,
    other: &Region2,
    there: Rigid3,
    t: f64,
) -> Option<bool> {
    let lines = |r: &Region2| -> Option<Vec<(Vec2, Vec2)>> {
        r.outer.segs.iter().map(|s| if let Seg2::Line { a, b } = *s { Some((a, b)) } else { None }).collect()
    };
    // How far past the other panel's surface, into its material, a point lies.
    let past = |x: Vec3| there.inverse().point(x).z;
    let mut most = f64::NEG_INFINITY;
    for (a, _) in lines(piece)? {
        for depth in [0.0, t] {
            most = most.max(past(moved.point(Vec3::new(a.x, a.y, depth))));
        }
    }
    for r in zone {
        for seg in lines(r)? {
            for depth in [0.0, t] {
                most = most.max(bent_max(bent, &past, seg, depth));
            }
        }
    }
    if most <= 0.0 {
        return Some(true);
    }
    if !toward {
        return Some(false);
    }
    let above = |x: Vec3| here.inverse().point(x).z;
    Some(lines(other)?.iter().all(|(a, _)| [0.0, t].iter().all(|d| above(there.point(Vec3::new(a.x, a.y, *d))) <= 0.0)))
}

/// A piece of a sheet's metal, folded, past the box round it (see
/// [`SurfaceSheet::piece_boxes_in_space`]).
pub(crate) enum PieceMetal {
    /// It lies flat on a plane (a flat panel's material, a piece of zone riding with one, a loose
    /// piece): the frame it lies in and its material in that frame's chart.
    Slab(Rigid3, Region2),
    /// A bend's zone, folded: its material in the flat, which the bend carries into space.
    Bent(Region2),
    /// Neither: a panel on a curved surface, or a zone of a sheet laid out flat.
    Unknown,
}

/// A box that holds a bend's zone `region` (in the flat), `t` thick, as `bent` folds it, in the
/// frame `to` carries space to. A point
/// of the flat goes to a length along the bend and a turn round it, both affine in the point, so
/// over the zone each lies between its least and greatest on the zone's outline, read off the
/// outline's points furthest along the bend and across it (see
/// [`crate::sheet_surface_cuts::extremes`]). Folded, the zone lies on the ruled piece of the bend's
/// cylinders between those lengths and those turns, from the inside radius to the outside; the
/// box is that piece's own, so it holds the zone, and reaches past it where the zone is not the
/// whole piece (a slanted end, a relief). Along each axis of space a point of the piece is
/// `k + c·along + ρ (a cos φ + b sin φ)`: linear in the length and in the radius ρ (which is
/// linear in the depth), so least and greatest at their ends; and round the turn least and
/// greatest at its ends, or where the arc faces along the axis (φ = atan2(b, a)) or against it
/// (half a turn on), where that lies within the turn.
pub(crate) fn bent_box(bent: &solidcraft_feature_sheet_metal::Bent, region: &Region2, t: f64, to: impl Fn(Vec3) -> Vec3) -> solidcraft_geom::Aabb3 {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let way = bent.flat_way();
    let (mut along, mut turn) = ((f64::INFINITY, f64::NEG_INFINITY), (f64::INFINITY, f64::NEG_INFINITY));
    for p in region.outer.segs.iter().flat_map(|s| crate::sheet_surface_cuts::extremes(s, &[way, way.perp()])) {
        let (l, phi) = bent.wrapped(p);
        along = (along.0.min(l), along.1.max(l));
        turn = (turn.0.min(phi), turn.1.max(phi));
    }
    let mut out = solidcraft_geom::Aabb3::EMPTY;
    if !(along.0 <= along.1 && turn.0 <= turn.1) {
        return out;
    }
    for depth in [0.0, t] {
        // At length 0 and this depth, the point turned φ is `c + x cos φ + y sin φ`.
        let (p0, p_half, p_pi) = (to(bent.at(0.0, 0.0, depth)), to(bent.at(0.0, FRAC_PI_2, depth)), to(bent.at(0.0, PI, depth)));
        let c = (p0 + p_pi) * 0.5;
        let (x, y) = (p0 - c, p_half - c);
        let mut turns = vec![turn.0, turn.1];
        for (a, b) in [(x.x, y.x), (x.y, y.y), (x.z, y.z)] {
            // Furthest along the axis and against it, kept where it lies within the turn.
            for phi in [b.det_atan2(a), (-b).det_atan2(-a)] {
                let past = (phi - turn.0).rem_euclid(TAU);
                if past <= turn.1 - turn.0 {
                    turns.push(turn.0 + past);
                }
            }
        }
        for l in [along.0, along.1] {
            for phi in &turns {
                out.add(to(bent.at(l, *phi, depth)));
            }
        }
    }
    out
}

/// The greatest of the linear function `f` over the straight flat edge `(p, q)` of a bend's zone,
/// `depth` into the material, as `bent` folds it. Folded, `f` is `k + c·along + a·cos φ + b·sin φ`
/// in the length `along` the bend and the turn `φ` round it, both linear along the edge: its
/// greatest is at an end, or where its rate along the edge is nothing, found in closed form.
fn bent_max(bent: &solidcraft_feature_sheet_metal::Bent, f: &dyn Fn(Vec3) -> f64, (p, q): (Vec2, Vec2), depth: f64) -> f64 {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let at = |along: f64, phi: f64| f(bent.at(along, phi, depth));
    let (f0, f_half, f_pi) = (at(0.0, 0.0), at(0.0, FRAC_PI_2), at(0.0, PI));
    let (k, a) = ((f0 + f_pi) / 2.0, (f0 - f_pi) / 2.0);
    let (b, c) = (f_half - k, at(1.0, 0.0) - f0);
    let ((l0, p0), (l1, p1)) = (bent.wrapped(p), bent.wrapped(q));
    let value = |s: f64| {
        let (along, phi) = (l0 + (l1 - l0) * s, p0 + (p1 - p0) * s);
        k + c * along + a * phi.det_cos() + b * phi.det_sin()
    };
    let mut most = value(0.0).max(value(1.0));
    // c·(l1 - l0) + (p1 - p0)·(b cos φ - a sin φ) = 0, where b cos φ - a sin φ = m cos(φ + δ).
    let (dl, dp, m) = (l1 - l0, p1 - p0, a.det_hypot(b));
    if dp.abs() > 0.0 && m > 0.0 {
        let r = -c * dl / (dp * m);
        if r.abs() <= 1.0 {
            let delta = a.det_atan2(b);
            for root in [r.det_acos(), -r.det_acos()] {
                for turns in -2..=2 {
                    let s = (root - delta + f64::from(turns) * TAU - p0) / dp;
                    if s > 0.0 && s < 1.0 {
                        most = most.max(value(s));
                    }
                }
            }
        }
    }
    most
}

/// The point where two lines, each a point and a direction, cross.
/// What of `region` lies along `n` from the line `x . n = from` (n a unit vector).
pub(crate) fn half(region: &Region2, n: Vec2, from: f64) -> Result<Vec<Region2>> {
    let b = crate::sheet_surface_cuts::loop_box(&region.outer);
    let big = (b.size().len() + b.min.len() + b.max.len() + 1.0) * 4.0;
    let (o, d) = (n * from, n.perp());
    let box_ = [o - d * big, o + d * big, o + d * big + n * big, o - d * big + n * big];
    let half = Region2 { outer: Loop2::polygon(&box_).ccw(), holes: Vec::new() };
    let tol = (b.size().len() * 1e-9).max(1e-9);
    Ok(solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(region), std::slice::from_ref(&half), BoolOp::Intersect, tol)?)
}

pub(crate) fn area(r: &[Region2]) -> f64 {
    r.iter().map(Region2::area).sum()
}

/// `r` with its outer loop counter-clockwise and its holes clockwise.
fn ccw_region(r: Region2) -> Region2 {
    Region2 { outer: r.outer.ccw(), holes: r.holes.iter().map(|h| h.ccw().reversed()).collect() }
}

/// The point `p` (the body's coordinates) in the chart of a flat panel lying at `place`, `t`
/// thick: where it is there, how far off the panel's faces, and whether it is nearer the far
/// one. None where it is too far off them to pick the panel.
fn pick_in_chart(place: &Rigid3, p: Vec3, t: f64) -> Option<(Vec2, f64, bool)> {
    let q = place.inverse().point(p);
    (q.z >= -t - 1e-6 && q.z <= 2.0 * t + 1e-6).then(|| (Vec2::new(q.x, q.y), (q.z.clamp(0.0, t) - q.z).abs(), q.z > t / 2.0))
}

/// How far a point lies from the segment `a`–`b`.
fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let len2 = d.dot(d);
    let s = if len2 > 0.0 { ((p - a).dot(d) / len2).clamp(0.0, 1.0) } else { 0.0 };
    p.dist(a + d * s)
}

/// The band a straight rip's lap takes off one of its panels, in the panel's chart: the rip's edge
/// on the panel from `start` along `way` for `length`, and the panel cut back `cut` from it toward
/// `into`, its material (as the development cuts it, see [`Lap::cuts`]). The panel's outline runs
/// to the rip's edge; its material starts at the band's inner line, `cut` in.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LapBand {
    pub(crate) start: Vec2,
    pub(crate) way: Vec2,
    pub(crate) length: f64,
    pub(crate) into: Vec2,
    pub(crate) cut: f64,
}

impl LapBand {
    /// Where `p` lies: how far along the rip from its start, and how far in from its edge.
    fn at(&self, p: Vec2) -> (f64, f64) {
        let v = p - self.start;
        (v.dot(self.way), v.dot(self.into))
    }

    /// The point of the band's inner line `s` along the rip from its start.
    pub(crate) fn inner(&self, s: f64) -> Vec2 {
        self.start + self.way * s + self.into * self.cut
    }

    /// The band's part from `lo` to `hi` along the rip from its start.
    pub(crate) fn stretch(&self, lo: f64, hi: f64) -> Region2 {
        cad_geom::loop_lines::band_beside(self.start, self.way, (lo, hi), self.into * self.cut)
    }

    /// Whether both ends of the edge `a`–`b` lie in the band, within a rounding.
    fn holds(&self, a: Vec2, b: Vec2) -> bool {
        [a, b].into_iter().all(|p| {
            let (s, n) = self.at(p);
            s >= -ON_LAP && s <= self.length + ON_LAP && n >= -ON_LAP && n <= self.cut + ON_LAP
        })
    }
}

/// The band the lap of `rip` takes off its `a` panel (`on_a`) or its `b` panel (see [`LapBand`]):
/// the `a` panel's material lies on the left of the rip's way, the `b` panel's on the right. None
/// where the rip isn't one straight edge cut alike all along (as [`part_rip`] reads it).
pub(crate) fn lap_band(rip: &Rip, on_a: bool, t: f64) -> Option<LapBand> {
    let edge = if on_a { &rip.edges.0 } else { &rip.edges.1 };
    let ([start, end], [t0, t1]) = (edge.as_slice(), rip.turns.as_slice()) else { return None };
    let straight = |c: &[Seg2]| c.is_empty() || matches!(c, [Seg2::Line { .. }]);
    let cut = |turn: f64| {
        let (a, b) = rip.lap.cuts(turn, t);
        if on_a { a } else { b }
    };
    let c = cut(*t0);
    if !(straight(&rip.curves.0) && straight(&rip.curves.1)) || (cut(*t1) - c).abs() > RIP_EVEN {
        return None;
    }
    let way = (*end - *start).normalized()?;
    Some(LapBand { start: *start, way, length: start.dist(*end), into: if on_a { way.perp() } else { -way.perp() }, cut: c })
}

/// Where along the rip of `band` the outline `region` of the band's panel holds material up to
/// the band's inner line: the stretches, from the rip's start, in order and apart, where the line
/// runs inside the outline, or along an edge of it with the outline beyond the line (toward the
/// material). An edge along the line within a rounding is on it, whichever side the rounding put
/// it: so where a cut took the material and left only the band, the band's edge lies along the
/// line with the outline short of it, and nothing there is held. Read off the outline's own edges
/// where they meet the line, and between those, where the line lies on no edge, by whether the
/// outline holds it.
pub(crate) fn reaches(region: &Region2, band: &LapBand) -> Vec<(f64, f64)> {
    let on = |p: Vec2| (band.at(p).1 - band.cut).abs() <= ON_LAP;
    // Far enough past the outline, by a box that holds each of its edges exactly.
    let (lo, hi) = region
        .outer
        .segs
        .iter()
        .map(crate::sheet_surface_cuts::seg_box)
        .fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(l, h), (a, b)| {
            (Vec2::new(l.x.min(a.x), l.y.min(a.y)), Vec2::new(h.x.max(b.x), h.y.max(b.y)))
        });
    let far = (hi - lo).len() + (lo - band.start).len() + (hi - band.start).len() + band.length + 1.0;
    let line = [Seg2::Line { a: band.inner(-far), b: band.inner(band.length + far) }];
    // Where the outline meets the line, and its edges along the line: their stretch, and whether
    // the outline lies beyond the line there.
    let mut breaks = vec![0.0, band.length];
    let mut along: Vec<(f64, f64, bool)> = Vec::new();
    for (k, l) in std::iter::once(&region.outer).chain(&region.holes).enumerate() {
        // The outline lies on the left of a loop that runs round it counter-clockwise (its outer
        // loop) or round a hole clockwise.
        let left = (k == 0) == (l.signed_area() > 0.0);
        for s in &l.segs {
            if let Seg2::Line { a, b } = *s
                && on(a)
                && on(b)
            {
                let (sa, sb) = (band.at(a).0, band.at(b).0);
                let inside = if left { (b - a).perp() } else { (a - b).perp() };
                along.push((sa.min(sb), sa.max(sb), inside.dot(band.into) > 0.0));
                breaks.extend([sa, sb]);
            } else {
                breaks.extend(solidcraft_feature_sheet_metal::crossings(&line, std::slice::from_ref(s)).iter().map(|c| band.at(c.4).0));
            }
        }
    }
    breaks.retain(|s| (0.0..=band.length).contains(s));
    breaks.sort_by(f64::total_cmp);
    let mut out: Vec<(f64, f64)> = Vec::new();
    for w in breaks.windows(2) {
        let (lo, hi) = (w[0], w[1]);
        if !(hi - lo > ON_LAP) {
            continue;
        }
        let m = (lo + hi) / 2.0;
        let on_edges: Vec<bool> = along.iter().filter(|e| e.0 <= m && m <= e.1).map(|e| e.2).collect();
        // Off every edge, held where the outline holds the point, exactly (no chords).
        let inside =
            |p: Vec2| crate::sheet_surface_cuts::holds(&region.outer, p) && !region.holes.iter().any(|h| crate::sheet_surface_cuts::holds(h, p));
        let held = if on_edges.is_empty() { inside(band.inner(m)) } else { on_edges.contains(&true) };
        if !held {
            continue;
        }
        if out.last().is_some_and(|last| last.1 >= lo - ON_LAP) {
            if let Some(last) = out.last_mut() {
                last.1 = hi;
            }
        } else {
            out.push((lo, hi));
        }
    }
    out
}

/// Why nothing bends on the sheet's edge at `p` (the body's coordinates) where the sheet closes a
/// corner: the edge is there to see, but the wall beside it takes the room (#24682).
pub(crate) fn no_room_in_corner(p: Vec3) -> DocError {
    let why = "closes a corner with the wall beside it, so there is no room to bend it: set that wall back from the corner first, or pick another edge of this wall, such as its top";
    DocError::Invalid(format!("the edge at ({:.3}, {:.3}, {:.3}) {why}", p.x, p.y, p.z))
}

/// Whether the point `at` lies beside the bend zone that runs from `lo` to `hi` along the anchor
/// `on`, read on the straight edge `edge` along that anchor: its foot on the edge lies between
/// the zone's ends there, within a rounding. A zone with no length says nothing: the whole edge
/// is beside it.
fn beside_zone(edge: &Seg2, at: Vec2, (on, (lo, hi)): (&Anchor, (f64, f64))) -> bool {
    if !(hi > lo) {
        return true;
    }
    let len = edge.point_at(0.0).dist(edge.point_at(1.0));
    let along = |p: Vec2| edge.closest_param(p) * len;
    let (s0, s1, s) = (along(on.origin + on.dir * lo), along(on.origin + on.dir * hi), along(at));
    s >= s0.min(s1) - ON_LAP && s <= s0.max(s1) + ON_LAP
}

/// The stretches `a` less the stretches `b` (each in order and apart): what is left of them,
/// each longer than a rounding.
fn less(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for &(lo, hi) in a {
        let mut from = lo;
        for &(x, y) in b {
            if y <= from || x >= hi {
                continue;
            }
            if x > from {
                out.push((from, x));
            }
            from = from.max(y);
        }
        if hi > from {
            out.push((from, hi));
        }
    }
    out.retain(|(x, y)| y - x > ON_LAP);
    out
}

/// How far a region reaches from the line through `o`, along its normal `n`: read off the points
/// of its outline's curves furthest along `n` (see [`crate::sheet_surface_cuts::extremes`]).
fn reach_from(region: &Region2, (o, n): (Vec2, Vec2)) -> f64 {
    let pts = region.outer.segs.iter().flat_map(|s| crate::sheet_surface_cuts::extremes(s, &[n]));
    pts.map(|p| (p - o).dot(n)).fold(0.0, f64::max)
}

/// `region` with the bites a relief took out of its corners near `at` put back (Convert, #6748):
/// an arc of its outline between two straight edges, about a centre outside its material and
/// within `reach` of `at` past its radius, is a disc's bite out of the corner the two edges' lines
/// make, and the edges run on to that corner instead. So a converted panel loses the body's
/// relief there, and the rule's is cut afresh where the corner is settled: the flat holds one
/// exact circle at the corner, never the body's beside the rule's, nearly on it (their crossings
/// leave slivers, and pieces of curve the flat's walls cannot be swept from).
fn fill_bites(region: &Region2, origins: RegionOrigins, at: Vec2, reach: f64) -> (Region2, RegionOrigins) {
    let mut origins = origins;
    if origins.outer.len() != region.outer.segs.len() {
        origins.outer.clear();
    }
    if !region.outer.is_ccw() {
        origins.outer.reverse();
    }
    let mut segs = region.outer.ccw().segs;
    loop {
        let n = segs.len();
        let found = (0..n).find_map(|i| {
            let Seg2::Arc { center, radius, .. } = *segs.get(i)? else { return None };
            let (Seg2::Line { a: a1, b: b1 }, Seg2::Line { a: a2, b: b2 }) = (*segs.get((i + n - 1) % n)?, *segs.get((i + 1) % n)?) else {
                return None;
            };
            if n < 4 || crate::sheet_surface_cuts::region_holds(region, center) || center.dist(at) > radius + reach {
                return None;
            }
            let (d1, d2) = ((b1 - a1).normalized()?, (b2 - a2).normalized()?);
            let x = cross_lines((a1, d1), (a2, d2))?;
            // The corner lies on past the edge before the arc, and before the edge after it.
            ((x - b1).dot(d1) >= 0.0 && (a2 - x).dot(d2) >= 0.0).then_some((i, a1, x, b2))
        });
        let Some((i, a1, x, b2)) = found else { break };
        let (before, after) = ((i + n - 1) % n, (i + 1) % n);
        if let Some(s) = segs.get_mut(before) {
            *s = Seg2::Line { a: a1, b: x };
        }
        if let Some(s) = segs.get_mut(after) {
            *s = Seg2::Line { a: x, b: b2 };
        }
        segs.remove(i);
        if i < origins.outer.len() {
            origins.outer.remove(i);
        }
    }
    (Region2 { outer: Loop2 { segs }, holes: region.holes.clone() }, origins)
}

/// `region` with the corner `from`, where its side leaves the anchor line `(o, d)` (a point and
/// its direction), replaced by the points `path`, listed from the anchor's end to the side's; the
/// two straight edges there run to the path's ends. None where `from` is no corner between two
/// straight edges, or where the new outline would cross itself.
fn foot_moved(
    region: &Region2,
    origins: RegionOrigins,
    from: Vec2,
    path: &[Vec2],
    (o, d): (Vec2, Vec2),
    tol: f64,
) -> Option<(Region2, RegionOrigins)> {
    let mut origins = origins;
    let mut segs = region.outer.segs.clone();
    let n = segs.len();
    let k = (0..n).find(|k| segs.get(*k).is_some_and(|s| s.end().dist(from) <= tol))?;
    let next = (k + 1) % n;
    let (Seg2::Line { a: p, .. }, Seg2::Line { b: q, .. }) = (*segs.get(k)?, *segs.get(next)?) else { return None };
    // The loop comes to the corner along the anchor, or along the side.
    let mut chain = vec![(p, None)];
    let mut work = crate::sheet::FlatWork::new();
    let observe = charge_sources(&mut work, [origins.outer.get(k), origins.outer.get(next)].into_iter().flatten(), 3, false);
    let mut before = if observe { origins.outer.get(k).and_then(split_sources) } else { None };
    if solidcraft_kernel::planar::on_line(p.into(), o.into(), d.into(), tol) {
        chain.extend(path.iter().enumerate().map(|(i, p)| (*p, if i == 0 { before.take() } else { None })));
    } else {
        chain.extend(path.iter().rev().enumerate().map(|(i, p)| (*p, if i == 0 { before.take() } else { None })));
    }
    chain.push((q, if observe { origins.outer.get(next).and_then(split_sources) } else { None }));
    chain.dedup_by(|x, y| x.0.dist(y.0) <= tol);
    let mut lines: Vec<_> = chain.windows(2).map(|w| (Seg2::Line { a: w[0].0, b: w[1].0 }, w[1].1.clone())).collect();
    let (last, last_origin) = lines.pop()?;
    *segs.get_mut(next)? = last;
    let (lines, tags): (Vec<_>, Vec<_>) = lines.into_iter().unzip();
    segs.splice(k..=k, lines);
    if origins.outer.len() == n {
        if let Some(source) = origins.outer.get_mut(next) {
            *source = last_origin;
        }
        origins.outer.splice(k..=k, tags);
    } else {
        origins.outer.clear();
    }
    let outer = Loop2 { segs };
    (!crossed(&outer)).then(|| (Region2 { outer, holes: region.holes.clone() }, origins))
}

fn cross_lines((p, u): (Vec2, Vec2), (q, w): (Vec2, Vec2)) -> Option<Vec2> {
    let cross = u.cross(w);
    (cross.abs() > 1e-12).then(|| p + u * ((q - p).cross(w) / cross))
}

/// Moves a bend's edge end `end` (0 or its length) to `at`, along its anchors.
pub(crate) fn to_corner(a: &mut Anchor, b: &mut Anchor, bend: &mut Bend, at: f64, end: f64) {
    if end == 0.0 {
        a.origin += a.dir * at;
        b.origin += b.dir * at;
        bend.length -= at;
    } else {
        bend.length = at;
    }
    bend.ends = ZoneEnds { near: (0.0, bend.length), far: (0.0, bend.length) };
}

/// The points where two lines in space, each a point and a direction, come nearest each other;
/// none for parallel lines.
fn nearest((o1, d1): (Vec3, Vec3), (o2, d2): (Vec3, Vec3)) -> Option<(Vec3, Vec3)> {
    let (a, b, c) = (d1.dot(d1), d1.dot(d2), d2.dot(d2));
    let w = o1 - o2;
    let (d, e) = (d1.dot(w), d2.dot(w));
    let den = a * c - b * b;
    if !(den.abs() > 1e-12 * a * c) {
        return None;
    }
    let (s, u) = ((b * e - c * d) / den, (a * e - b * d) / den);
    Some((o1 + d1 * s, o2 + d2 * u))
}

/// A side moved onto a corner line, along with where the new side meets the panel boundary and
/// whether the adjacent edge past it collapsed to zero length.
struct MovedSide {
    region: Region2,
    origins: RegionOrigins,
    rise: f64,
    base: Vec2,
    base_ext: f64,
    collapsed_past: Option<[Vec2; 2]>,
}

/// A panel's region with its side at a corner moved onto the line where it meets another flange:
/// the line through `at` along the panel's anchor `an` (lengths from the anchor's origin),
/// running `m` into the material, which lies on the `side` of the anchor (1 on the left). The
/// side is the straight edge of the outline from the anchor's end `end` (0 or the bend's length);
/// as a drawing's trim and extend would, it becomes the line, the anchor's edge runs on or stops
/// where the line meets it, and the edge past the side runs on along its own line or circle, or
/// stops, where the line meets that. The new region and how far the side runs along the line;
/// `None` where the side is not a straight edge from the anchor, the edge past it neither a line
/// nor an arc, or the line meets either of them nowhere ahead.
fn to_line(region: &Region2, origins: RegionOrigins, an: &Anchor, side: f64, end: f64, at: f64, m: Vec2, band: f64) -> Result<Option<MovedSide>> {
    let (o, d, n) = (an.origin, an.dir, an.dir.perp() * side);
    let offset = |p: Vec2| (p - o).dot(n);
    let segs = &region.outer.segs;
    let count = segs.len();
    let size = crate::sheet_surface_cuts::loop_box(&region.outer).size().len().max(1.0);
    let tol = size * 1e-9;
    let on_anchor = |s: &Seg2| matches!(*s, Seg2::Line { a, b } if offset(a).abs() <= tol && offset(b).abs() <= tol);
    let in_band = |s: &Seg2| {
        band > 0.0 && matches!(*s, Seg2::Line { a, b } if (offset(a) - offset(b)).abs() <= tol && offset(a) <= tol && offset(a) >= -(band + tol))
    };
    let corner = o + d * end;
    // The vertex at the anchor's end, between the anchor's edge and the side: `before` and
    // `after` the vertex in the loop's order. A panel whose side carries on a slanted edge beside
    // it in the flat has it where its edge along the anchor ends nearest there.
    let pick = |is_anchor: &dyn Fn(&Seg2) -> bool| -> Option<(usize, usize, usize, bool)> {
        let at_end = (0..count).find(|k| {
            let (before, after) = (*k, (*k + 1) % count);
            segs.get(*k).is_some_and(|s| s.end().dist(corner) <= tol)
                && segs.get(before).is_some_and(is_anchor) != segs.get(after).is_some_and(is_anchor)
        });
        let nearest = || {
            let ends = segs.iter().enumerate().filter(|(_, s)| is_anchor(s)).flat_map(|(k, s)| [((k + count - 1) % count, s.start()), (k, s.end())]);
            ends.min_by(|x, y| x.1.dist(corner).total_cmp(&y.1.dist(corner))).map(|(k, _)| k)
        };
        let k = at_end.or_else(nearest)?;
        let (before, after) = (k, (k + 1) % count);
        let (sb, sa) = (segs.get(before)?, segs.get(after)?);
        match (is_anchor(sb), is_anchor(sa)) {
            (true, false) => Some((before, after, (after + 1) % count, true)),
            (false, true) => Some((after, before, (before + count - 1) % count, false)),
            _ => None,
        }
    };
    let (anchor_at, side_at, past_at, side_first, exact) = if let Some((anchor_at, side_at, past_at, side_first)) = pick(&on_anchor) {
        (anchor_at, side_at, past_at, side_first, true)
    } else if band > 0.0
        && let Some((anchor_at, side_at, past_at, side_first)) = pick(&in_band)
    {
        (anchor_at, side_at, past_at, side_first, false)
    } else {
        return Ok(None);
    };
    let (Some(Seg2::Line { a: anchor_a, .. }), Some(Seg2::Line { .. }), Some(past)) =
        (segs.get(anchor_at), segs.get(side_at), segs.get(past_at).copied())
    else {
        return Ok(None);
    };
    let from = o + d * at;
    let m = m.normalized().ok_or_else(|| DocError::Invalid("the corner's line has no way".into()))?;
    let my = offset(from + m);
    if !(my > if exact { 0.0 } else { 1e-12 }) {
        return Ok(None);
    }
    let (base, base_ext) = if exact {
        (from, 0.0)
    } else {
        let base_ext = -offset(*anchor_a) / my;
        (from - m * base_ext, base_ext)
    };
    // Where the line meets the edge past the side: on its line, or its circle, nearest the
    // side's old end there.
    let old = if side_first { past.start() } else { past.end() };
    let top = match past {
        Seg2::Line { a, b } => {
            let w = b - a;
            let cross = m.cross(w);
            if cross.abs() <= 1e-12 {
                return Ok(None);
            }
            from + m * ((a - from).cross(w) / cross)
        }
        Seg2::Arc { center, radius, .. } => {
            let f = from - center;
            let (b, c) = (m.dot(f), f.dot(f) - radius * radius);
            let disc = b * b - c;
            if disc < 0.0 {
                return Ok(None);
            }
            let r = disc.sqrt();
            let (p, q) = (from + m * (-b - r), from + m * (-b + r));
            if p.dist(old) <= q.dist(old) { p } else { q }
        }
        _ => return Ok(None),
    };
    let (base, top, rise, collapsed_past) = match past {
        Seg2::Line { a, b } if count >= 4 && top.dist(if side_first { b } else { a }) <= tol => {
            let far = if side_first { b } else { a };
            let rise = offset(far) / my;
            (far - m * (rise + base_ext), far, rise, Some([a, b]))
        }
        _ => (base, top, (top - from).dot(m), None),
    };
    if !(rise > tol) {
        return Ok(None);
    }
    // The edge past the side, from (or to) its new end at `top`.
    let moved = |s: Seg2, at_start: bool, p: Vec2| -> Seg2 {
        match s {
            Seg2::Line { a, b } => {
                if at_start {
                    Seg2::Line { a: p, b }
                } else {
                    Seg2::Line { a, b: p }
                }
            }
            Seg2::Arc { center, radius, start, sweep } => {
                let near = |angle: f64, to: f64| angle + ((to - angle) / std::f64::consts::TAU).round() * std::f64::consts::TAU;
                let ang = (p - center).y.det_atan2((p - center).x);
                if at_start {
                    let a = near(ang, start);
                    Seg2::Arc { center, radius, start: a, sweep: sweep + (start - a) }
                } else {
                    let a = near(ang, start + sweep);
                    Seg2::Arc { center, radius, start, sweep: a - start }
                }
            }
            other => other,
        }
    };
    let mut out = segs.clone();
    if let Some(slot) = out.get_mut(anchor_at) {
        *slot = match *slot {
            Seg2::Line { a, .. } if side_first => Seg2::Line { a, b: base },
            Seg2::Line { b, .. } => Seg2::Line { a: base, b },
            other => other,
        };
    }
    if let Some(slot) = out.get_mut(side_at) {
        *slot = if side_first { Seg2::Line { a: base, b: top } } else { Seg2::Line { a: top, b: base } };
    }
    if let Some(slot) = out.get_mut(past_at)
        && collapsed_past.is_none()
    {
        *slot = moved(past, side_first, top);
    }
    // Nothing may run backwards or cross: the anchor's edge and the edge past the side keep their
    // way, and the outline stays one simple loop.
    let kept = |s: Option<&Seg2>, was: Option<&Seg2>| match (s, was) {
        (Some(Seg2::Line { a, b }), Some(Seg2::Line { a: p, b: q })) => (*b - *a).dot(*q - *p) > tol * tol,
        (Some(Seg2::Arc { sweep, .. }), Some(Seg2::Arc { sweep: was, .. })) => sweep * was > 0.0,
        _ => true,
    };
    if !kept(out.get(anchor_at), segs.get(anchor_at)) || (collapsed_past.is_none() && !kept(out.get(past_at), segs.get(past_at))) {
        return Ok(None);
    }
    let mut origins = origins;
    let mut work = crate::sheet::FlatWork::new();
    for i in [anchor_at, side_at, past_at] {
        if collapsed_past.is_some() && i == past_at {
            continue;
        }
        if out.get(i) != segs.get(i)
            && let Some(source) = origins.outer.get_mut(i)
        {
            // The side itself is replaced by the requested line, not a retained piece of its old boundary.
            *source = if i != side_at && charge_sources(&mut work, std::iter::once(&*source), 1, false) { split_sources(source) } else { None };
        }
    }
    if collapsed_past.is_some() {
        out.remove(past_at);
        if past_at < origins.outer.len() {
            origins.outer.remove(past_at);
        }
    }
    let outer = Loop2 { segs: out };
    if crossed(&outer) {
        return Ok(None);
    }
    Ok(Some(MovedSide { region: Region2 { outer, holes: region.holes.clone() }, origins, rise, base, base_ext, collapsed_past }))
}

/// Whether a loop crosses itself: two of its edges, not neighbours, meeting (on their polylines).
fn crossed(l: &Loop2) -> bool {
    let pieces: Vec<Vec<Vec2>> = l.segs.iter().map(|s| s.polyline(1e-4)).collect();
    let n = pieces.len();
    let hit = |p: &[Vec2], q: &[Vec2]| {
        p.windows(2).any(|a| {
            q.windows(2).any(|b| {
                let (Some(&a0), Some(&a1), Some(&b0), Some(&b1)) = (a.first(), a.get(1), b.first(), b.get(1)) else { return false };
                let side = |o: Vec2, x: Vec2, y: Vec2| (x - o).cross(y - o);
                side(a0, a1, b0) * side(a0, a1, b1) < 0.0 && side(b0, b1, a0) * side(b0, b1, a1) < 0.0
            })
        })
    };
    pieces.iter().enumerate().any(|(i, p)| pieces.iter().enumerate().skip(i + 2).filter(|(j, _)| !(i == 0 && *j == n - 1)).any(|(_, q)| hit(p, q)))
}

/// Counts of the lookups [`SurfaceSheet::corner_join_sources`] makes, kept per thread for the tests
/// that prove it makes each one once.
#[cfg(test)]
pub(crate) mod corner_probe {
    use std::cell::Cell;

    thread_local! {
        /// Calls of `SurfaceSheet::bend_source_edge`.
        pub(crate) static SOURCE_EDGES: Cell<usize> = const { Cell::new(0) };
        /// Body edges whose bend `bend_for_edge` looked up.
        pub(crate) static EDGE_BENDS: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn bump(counter: &'static std::thread::LocalKey<Cell<usize>>) {
        counter.set(counter.get() + 1);
    }

    /// (source-edge calls, edge bend lookups) counted on this thread since the last call; resets them.
    pub(crate) fn take() -> (usize, usize) {
        (SOURCE_EDGES.take(), EDGE_BENDS.take())
    }
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use std::f64::consts::PI;

    use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
    use solidcraft_feature_sheet_metal::{
        Anchor, Bend, CornerRelief, Datum, Joint, JointKind, Panel, Relief, Rigid2, Rigid3, Sheet, Tail, ZoneEnds, develop, fold,
    };
    use solidcraft_sketch::Sketch;

    use super::*;
    use crate::{Document, FeatureKind, FlangeEdge, Model, ModelBody, PlaneRef, ProfileSel, SketchId};

    fn source_params() -> CornerJoinParams {
        serde_json::from_value(serde_json::json!({
            "covering": "F7:cap.surface|F7:bend.inner",
            "covered": "F8:cap.surface|F8:bend.inner",
        }))
        .unwrap()
    }

    fn copied_sources(
        corner: CornerJoinParams,
        features: &std::collections::BTreeMap<u64, u64>,
        bodies: &std::collections::BTreeMap<String, String>,
    ) -> CornerJoinParams {
        let mut feature = crate::FeatureKind::SheetCornerJoin { body: None, corner };
        feature.remap_refs(features, &std::collections::BTreeMap::new());
        feature.remap_bodies(bodies);
        let crate::FeatureKind::SheetCornerJoin { corner, .. } = feature else { panic!("the feature stays a corner join") };
        corner
    }

    #[test]
    fn corner_join_expression_walk_preserves_sources_and_length_roles() {
        use crate::walk::{ExprRole, Kind, Walk};

        let mut saved = serde_json::to_value(source_params()).unwrap();
        saved["kind"] = serde_json::json!("partial_overlap");
        saved["overlap"] = serde_json::json!("overlap_length");
        saved["gap"] = serde_json::json!("corner_gap");
        let mut params: CornerJoinParams = serde_json::from_value(saved).unwrap();
        let sources = (params.covering.clone(), params.covered.clone());
        let mut labels = Vec::new();
        params.walk_exprs(&mut |(label, expr, kind, role)| {
            labels.push((label, expr.to_string()));
            assert!(matches!(kind, Kind::Length));
            assert!(matches!(role, ExprRole::Input));
        });
        assert_eq!(labels, [("Overlap", "overlap_length".to_owned()), ("Corner Gap", "corner_gap".to_owned())]);
        params.walk_exprs_mut(&mut |(_, expr, _, _)| {
            *expr = serde_json::from_value(serde_json::json!(format!("copy_{}", expr))).unwrap();
        });
        assert_eq!(serde_json::to_value(&params).unwrap()["overlap"], "copy_overlap_length");
        assert_eq!(serde_json::to_value(&params).unwrap()["gap"], "copy_corner_gap");
        assert_eq!((params.covering, params.covered), sources);
    }

    #[test]
    fn corner_join_feature_walk_remaps_sources_once_and_keeps_external_names() {
        use std::collections::BTreeMap;

        let mut saved = serde_json::to_value(source_params()).unwrap();
        saved["type"] = serde_json::json!("sheet_corner_join");
        saved["body"] = serde_json::json!("B");
        saved["kind"] = serde_json::json!("partial_overlap");
        saved["overlap"] = serde_json::json!("overlap_length");
        saved["gap"] = serde_json::json!("corner_gap");
        let mut feature: crate::FeatureKind = serde_json::from_value(saved).unwrap();
        assert!(feature.is_sheet());
        assert!(feature.names_feature(7, ""));
        assert!(feature.names_feature(8, ""));
        assert!(!feature.names_feature(9, ""));
        assert_eq!(feature.inputs().iter().map(|(label, _, _)| *label).collect::<Vec<_>>(), ["Overlap", "Corner Gap"]);
        feature.remap_refs(&BTreeMap::from([(7, 8), (8, 9)]), &BTreeMap::new());
        feature.remap_bodies(&BTreeMap::from([("B".to_owned(), "B2".to_owned())]));
        let saved = serde_json::to_value(&feature).unwrap();
        assert_eq!(saved["covering"], "F8:cap.surface|F8:bend.inner");
        assert_eq!(saved["covered"], "F9:cap.surface|F9:bend.inner");
        assert_eq!(saved["body"], "B2");
        assert_eq!(saved["overlap"], "overlap_length");
        assert_eq!(saved["gap"], "corner_gap");
        let reopened: crate::FeatureKind = serde_json::from_value(saved).unwrap();
        assert_eq!(reopened, feature);
        assert_eq!(feature.kind_key(), "sheet_corner_join");
        assert_eq!(crate::FeatureKind::type_name_to_kind_key(feature.type_name()), Some("sheet_corner_join"));
    }

    #[test]
    fn flange_corner_join_feature_walk_remaps_sources_once_and_visits_only_active_expressions() {
        use crate::walk::Walk;
        use std::collections::BTreeMap;

        for kind in ["butt", "partial_overlap", "full_overlap"] {
            let mut corner = serde_json::to_value(source_params()).unwrap();
            corner["covering"] = serde_json::json!("F12:tab(F7:cap.surface)|F12:bend.inner");
            corner["covered"] = serde_json::json!("F8:cap.surface|F8:bend.inner");
            corner["kind"] = serde_json::json!(kind);
            corner["overlap"] = serde_json::json!("corner_overlap");
            corner["gap"] = serde_json::json!("corner_gap");
            let mut feature: crate::FeatureKind = serde_json::from_value(serde_json::json!({
                "type": "sheet_flange", "edges": [], "height": "flange_height", "angle": "flange_angle", "corners": [corner]
            }))
            .unwrap();
            assert!(feature.is_sheet());
            for maker in [7, 8, 12] {
                assert!(feature.names_feature(maker, ""));
            }
            assert!(!feature.names_feature(9, ""));
            let partial = kind == "partial_overlap";
            assert_eq!(feature.inputs().iter().any(|(label, _, _)| *label == "Overlap"), partial);
            assert!(feature.inputs().iter().any(|(label, _, _)| *label == "Corner Gap"));
            feature.remap_refs(&BTreeMap::from([(7, 8), (8, 9), (12, 22)]), &BTreeMap::new());
            feature.walk_exprs_mut(&mut |(_, expr, _, _)| {
                *expr = serde_json::from_value(serde_json::json!(format!("copy_{expr}"))).unwrap();
            });
            let saved = serde_json::to_value(&feature).unwrap();
            assert_eq!(saved["corners"][0]["covering"], "F22:tab(F8:cap.surface)|F22:bend.inner");
            assert_eq!(saved["corners"][0]["covered"], "F9:cap.surface|F9:bend.inner");
            assert_eq!(saved["corners"][0]["overlap"], if partial { "copy_corner_overlap" } else { "corner_overlap" });
            assert_eq!(saved["corners"][0]["gap"], "copy_corner_gap");
            assert_eq!(saved["height"], "copy_flange_height");
            assert_eq!(saved["angle"], "copy_flange_angle");
            let reopened: crate::FeatureKind = serde_json::from_value(saved).unwrap();
            assert_eq!(reopened, feature);
        }
    }

    #[test]
    fn corner_join_null_type_keeps_butt_and_invalid_types_are_refused() {
        let mut saved = serde_json::to_value(source_params()).unwrap();
        for (value, expected) in [
            (serde_json::Value::Null, CornerJoinKind::Butt),
            (serde_json::json!("butt"), CornerJoinKind::Butt),
            (serde_json::json!("partial_overlap"), CornerJoinKind::PartialOverlap),
            (serde_json::json!("full_overlap"), CornerJoinKind::FullOverlap),
        ] {
            saved["kind"] = value;
            assert_eq!(serde_json::from_value::<CornerJoinParams>(saved.clone()).unwrap().kind, expected);
        }
        for value in [serde_json::json!("unknown"), serde_json::json!(1), serde_json::json!({})] {
            saved["kind"] = value;
            assert!(serde_json::from_value::<CornerJoinParams>(saved.clone()).is_err());
        }
    }

    #[test]
    fn corner_join_saved_parameters_keep_source_edges_not_joint_indices() {
        let params = source_params();
        assert_eq!(params.kind, CornerJoinKind::Butt);
        let saved = serde_json::to_value(&params).unwrap();
        assert_eq!(saved["covering"], params.covering.to_string());
        assert_eq!(saved["covered"], params.covered.to_string());
        assert!(saved.get("joints").is_none());
        assert!(saved.get("gap").is_none());
        assert_eq!(serde_json::from_value::<CornerJoinParams>(saved.clone()).unwrap(), params);
        for name in ["|", "", "F7:side|", "|F7:top", "base:rim.:top", "base:rim.l1:side", "F18446744073709551616:cap.surface|F7:bend.inner"] {
            let mut bad = saved.clone();
            bad["covering"] = serde_json::json!(name);
            assert!(serde_json::from_value::<CornerJoinParams>(bad).is_err());
        }
    }

    #[test]
    fn corner_join_sources_resolve_to_each_builds_joint_pair() {
        let params = source_params();
        for expected in [[2, 9], [8, 12]] {
            let joints = params
                .joint_pair(|edge| {
                    if edge == &params.covering {
                        Ok(expected[0])
                    } else if edge == &params.covered {
                        Ok(expected[1])
                    } else {
                        err("source edge not found")
                    }
                })
                .unwrap();
            assert_eq!(joints, expected);
        }
    }

    #[test]
    fn corner_join_source_resolution_refuses_missing_and_duplicate_bends() {
        let params = source_params();
        assert!(params.joint_pair(|_| err("source edge not found")).is_err());
        assert!(params.joint_pair(|_| Ok(2)).is_err());
    }

    #[test]
    fn corner_join_saved_sources_and_lengths_apply_atomically() {
        let mut params = source_params();
        params.kind = CornerJoinKind::PartialOverlap;
        params.overlap = Some(serde_json::from_value(serde_json::json!("1 mm")).unwrap());
        params.gap = Some(serde_json::from_value(serde_json::json!("0.8 mm")).unwrap());
        let resolve = |edge: &SheetEdgeName| if edge == &params.covering { Ok(0) } else { Ok(1) };
        let mut sheet = corner_sheet();
        params.apply(&mut sheet, resolve, |expr| if Some(expr) == params.gap.as_ref() { Ok(0.8) } else { Ok(1.0) }).unwrap();
        let JointKind::Rip(rip) = &sheet.sheet.joints[2].kind else { panic!("the corner stays a rip") };
        assert_eq!(rip.lap, Lap::Overlap { covering_a: true, amount: Some(1.0), gap: 0.8 });
        let before = sheet.clone();
        assert!(params.apply(&mut sheet, resolve, |_| Err(DocError::Expr("length could not be evaluated".into()))).is_err());
        assert_eq!(sheet, before);
        assert!(params.apply(&mut sheet, |_| Err(DocError::reselect("source edge")), |_| Ok(1.0)).is_err());
        assert_eq!(sheet, before);
    }

    #[test]
    fn corner_join_unused_overlap_is_not_evaluated() {
        use crate::walk::Walk;

        for kind in [CornerJoinKind::Butt, CornerJoinKind::FullOverlap] {
            let mut params = source_params();
            params.kind = kind;
            params.overlap = Some(serde_json::from_value(serde_json::json!("unused_length")).unwrap());
            params.walk_exprs(&mut |_| panic!("unused overlap is not an input"));
            params.walk_exprs_mut(&mut |_| panic!("unused overlap is not a mutable input"));
            let feature = crate::FeatureKind::SheetCornerJoin { body: None, corner: params.clone() };
            assert!(feature.inputs().is_empty());
            assert!(feature.expressions().is_empty());
            let mut sheet = corner_sheet();
            params
                .apply(
                    &mut sheet,
                    |edge| if edge == &params.covering { Ok(0) } else { Ok(1) },
                    |_| Err(DocError::Expr("unused overlap must not be evaluated".into())),
                )
                .unwrap();
        }
    }

    #[test]
    fn corner_join_source_copy_remaps_only_mapped_feature_ids() {
        let params = source_params();
        let external = params.covered.clone();
        let params = copied_sources(params, &std::collections::BTreeMap::from([(7, 17)]), &std::collections::BTreeMap::new());
        assert_eq!(params.covered, external);
        assert_eq!(params.covering.to_string(), "F17:cap.surface|F17:bend.inner");
    }

    #[test]
    fn corner_join_source_copy_remaps_nested_central_origins() {
        let mut params = source_params();
        params.covering = SheetEdgeName::parse("F12:tab(F7:cap.surface|F7:rim.curveF7)|F12:bend.inner").unwrap();
        let mapping = std::collections::BTreeMap::from([(7, 8), (8, 9), (12, 22)]);
        let params = copied_sources(params, &mapping, &std::collections::BTreeMap::new());
        assert_eq!(params.covering.to_string(), "F22:tab(F8:cap.surface|F8:rim.curveF7)|F22:bend.inner");
        assert_eq!(params.covered.to_string(), "F9:cap.surface|F9:bend.inner");
    }

    #[test]
    fn corner_join_source_copy_preserves_external_central_names() {
        let mut params = source_params();
        params.covering = SheetEdgeName::parse("F99:cap.material|F99:bend.outer").unwrap();
        let params = copied_sources(
            params,
            &std::collections::BTreeMap::from([(7, 17)]),
            &std::collections::BTreeMap::from([("Body1".into(), "Body2".into())]),
        );
        assert_eq!(params.covering.to_string(), "F99:cap.material|F99:bend.outer");
    }

    fn corner_sheet() -> SurfaceSheet {
        let region = |width, low, high| {
            let points = [Vec2::new(0.0, low), Vec2::new(width, low), Vec2::new(width, high), Vec2::new(0.0, high)];
            Region2 { outer: Loop2::polygon(&points).ccw(), holes: Vec::new() }
        };
        let bend = |length| {
            JointKind::Bend(Bend {
                angle: std::f64::consts::FRAC_PI_2,
                radius: 2.0,
                toward_material: true,
                datum: Datum::Sharp,
                length,
                ends: ZoneEnds { near: (0.0, length), far: (0.0, length) },
                tails: (Tail::Keep, Tail::Keep),
                relief: (Relief::None, Relief::None),
                k_factor: None,
                keeps_overhang: [[false; 2]; 2],
            })
        };
        let first_edge = Seg2::Line { a: Vec2::new(120.0, -40.0), b: Vec2::new(120.0, 0.0) };
        let second_edge = Seg2::Line { a: Vec2::new(0.0, -40.0), b: Vec2::ZERO };
        let sheet = Sheet {
            thickness: 2.0,
            k_factor: 0.5,
            panels: vec![
                Panel { name: "support".into(), region: region(120.0, 0.0, 90.0), ..Panel::default() },
                Panel { name: "first".into(), region: region(120.0, -40.0, 0.0), ..Panel::default() },
                Panel { name: "second".into(), region: region(90.0, -40.0, 0.0), ..Panel::default() },
            ],
            joints: vec![
                Joint {
                    a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
                    b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::X },
                    kind: bend(120.0),
                },
                Joint {
                    a: Anchor { panel: 0, origin: Vec2::new(120.0, 0.0), dir: Vec2::Y },
                    b: Anchor { panel: 2, origin: Vec2::ZERO, dir: Vec2::X },
                    kind: bend(90.0),
                },
                Joint {
                    a: Anchor { panel: 1, origin: first_edge.start(), dir: Vec2::Y },
                    b: Anchor { panel: 2, origin: second_edge.start(), dir: Vec2::Y },
                    kind: JointKind::Rip(Rip {
                        edges: (vec![first_edge.start(), first_edge.end()], vec![second_edge.start(), second_edge.end()]),
                        curves: (vec![first_edge], vec![second_edge]),
                        turns: vec![std::f64::consts::FRAC_PI_2; 2],
                        lap: Lap::Miter { gap: 0.5 },
                        source: None,
                    }),
                },
            ],
            ..Sheet::default()
        };
        serde_json::from_value(serde_json::json!({
            "body": "corner",
            "rule": "rule",
            "sheet": sheet,
            "places": [Rigid3::IDENTITY, null, null],
            "flat": Rigid3::IDENTITY,
            "thickness": 2.0,
            "k_factor": 0.5,
            "regions": [],
            "bends": [],
            "stretch": 0.0,
            "rolls": 0,
            "reliefs": { "gap": 0.5, "corner": CornerRelief::Notch, "corner_size": 0.0, "width": 0.0, "depth": 0.0 },
        }))
        .unwrap()
    }

    fn corner_body(
        sheet: &mut SurfaceSheet,
        before: Option<(&crate::ModelBody, &[Option<crate::sheet_surface_convert::SheetFace>])>,
    ) -> crate::ModelBody {
        use std::sync::Arc;

        let solid = sheet.build().unwrap();
        let previous = before.and_then(|(body, parts)| crate::lineage::SheetBefore::of(body, parts));
        let lineage = crate::lineage::sheet_lineage(previous, sheet, &solid).unwrap();
        let mut state = crate::ModelState::default();
        if let Some((body, _)) = before {
            state.bodies.push(body.clone());
        }
        let feature = serde_json::from_value(serde_json::json!({
            "id": 1, "name": "Corner fixture", "type": "body_transfer", "bodies": [],
            "from": 0, "to": 1, "transform": crate::IDENTITY,
        }))
        .unwrap();
        let mut body = crate::ModelBody::new(sheet.body.clone(), solid, 1).with_lineage(Some(lineage.clone()));
        body.names = crate::naming::NameCell::traced(
            Some(Arc::new(crate::naming::NamingOrigin { feature, before: Arc::new(state), depth: 1, mats: Vec::new() })),
            Some(Arc::new(lineage)),
        );
        body
    }

    fn named_corner(makers: [u64; 2]) -> (SurfaceSheet, crate::ModelBody) {
        use crate::sheet_surface_convert::{PanelMade, RimEdge};

        let mut sheet = corner_sheet();
        sheet.places = vec![Some(Rigid3::IDENTITY), None, None];
        let mut base = sheet.clone();
        base.sheet.panels.truncate(1);
        base.sheet.joints.clear();
        base.places.truncate(1);
        base.recipes = vec![("support".into(), PanelMade::Sketch { feature: 1 })];
        base.sketch_curves = base.sheet.panels[0]
            .region
            .outer
            .segs
            .iter()
            .enumerate()
            .map(|(index, segment)| ("support".into(), format!("l{}", index + 1), segment.start(), segment.end()))
            .collect();
        let base_body = corner_body(&mut base, None);
        sheet.sketch_curves = base.sketch_curves.clone();
        sheet.recipes = vec![
            ("support".into(), PanelMade::Sketch { feature: 1 }),
            (
                "first".into(),
                PanelMade::Bend {
                    feature: makers[0],
                    on: Some(SheetPart::Rim { panel: "support".into(), edge: RimEdge::Sketch { curve: "l1".into() } }),
                    edge: None,
                },
            ),
            (
                "second".into(),
                PanelMade::Bend {
                    feature: makers[1],
                    on: Some(SheetPart::Rim { panel: "support".into(), edge: RimEdge::Sketch { curve: "l2".into() } }),
                    edge: None,
                },
            ),
        ];
        let body = corner_body(&mut sheet, Some((&base_body, &base.parts)));
        (sheet, body)
    }

    #[test]
    fn corner_join_named_sources_resolve_after_rebuild_without_pick_order() {
        let (sheet, body) = named_corner([7, 8]);
        let sources = [sheet.bend_source_edge(0, &body).unwrap(), sheet.bend_source_edge(1, &body).unwrap()];
        for source in &sources {
            assert!(crate::naming::edge_names(&body).contains(&source.to_string()));
            assert!(!source.to_string().contains("support"));
        }
        let mut params = source_params();
        params.covering = sources[0].clone();
        params.covered = sources[1].clone();
        assert_eq!(params.joint_pair(|source| sheet.bend_joint_for_edge_name(source, &body)).unwrap(), [0, 1]);
        let mut rebuilt = sheet.clone();
        rebuilt.sheet.joints.swap(0, 1);
        let rebuilt_body = corner_body(&mut rebuilt, Some((&body, &sheet.parts)));
        assert_eq!(params.joint_pair(|source| rebuilt.bend_joint_for_edge_name(source, &rebuilt_body)).unwrap(), [1, 0]);
        rebuilt.unfolded = true;
        assert!(params.joint_pair(|source| rebuilt.bend_joint_for_edge_name(source, &rebuilt_body)).is_err());
    }

    #[test]
    fn corner_join_named_sources_refuse_missing_and_ambiguous_bends_atomically() {
        let (mut sheet, body) = named_corner([7, 8]);
        let mut params = source_params();
        params.covering = sheet.bend_source_edge(0, &body).unwrap();
        params.covered = sheet.bend_source_edge(1, &body).unwrap();
        let missing = SheetEdgeName::parse("F999:cap.surface|F999:bend.inner").unwrap();
        assert!(matches!(sheet.bend_joint_for_edge_name(&missing, &body), Err(DocError::Reselect { .. })));
        assert!(sheet.bend_source_edge(2, &body).is_err());
        sheet.sheet.joints.push(sheet.sheet.joints[0].clone());
        let before = sheet.clone();
        assert!(params.apply(&mut sheet, |source| before.bend_joint_for_edge_name(source, &body), |_| Ok(1.0)).is_err());
        assert_eq!(sheet, before);
    }

    #[test]
    fn corner_join_named_sources_apply_to_the_actual_surface_joint() {
        for covered_maker in [7, 8] {
            for covering_joint in [0, 1] {
                let (mut sheet, body) = named_corner([7, covered_maker]);
                let sources = [sheet.bend_source_edge(0, &body).unwrap(), sheet.bend_source_edge(1, &body).unwrap()];
                let mut params = source_params();
                params.covering = sources[covering_joint].clone();
                params.covered = sources[1 - covering_joint].clone();
                params.kind = CornerJoinKind::FullOverlap;
                let before = sheet.clone();
                assert_eq!(params.joint_pair(|source| before.bend_joint_for_edge_name(source, &body)).unwrap(), [covering_joint, 1 - covering_joint]);
                params.apply(&mut sheet, |source| before.bend_joint_for_edge_name(source, &body), |_| Ok(0.0)).unwrap();
                let JointKind::Rip(rip) = &sheet.sheet.joints[2].kind else { panic!("the corner stays a rip") };
                assert_eq!(rip.lap, Lap::Overlap { covering_a: covering_joint == 0, amount: None, gap: 0.5 });
            }
        }
    }

    #[test]
    fn corner_join_records_all_modes_and_covering_sides_on_the_surface_joint() {
        for kind in [CornerJoinKind::Butt, CornerJoinKind::PartialOverlap, CornerJoinKind::FullOverlap] {
            for covering_joint in [0, 1] {
                let mut sheet = corner_sheet();
                sheet.set_corner_join([0, 1], covering_joint, kind, Some(1.0), None).unwrap();
                let expected = match kind {
                    CornerJoinKind::Butt => Lap::Miter { gap: 0.5 },
                    CornerJoinKind::PartialOverlap => Lap::Overlap { covering_a: covering_joint == 0, amount: Some(1.0), gap: 0.5 },
                    CornerJoinKind::FullOverlap => Lap::Overlap { covering_a: covering_joint == 0, amount: None, gap: 0.5 },
                };
                let JointKind::Rip(rip) = &sheet.sheet.joints[2].kind else { panic!("the corner stays a rip") };
                assert_eq!(rip.lap, expected);
                let saved = serde_json::to_vec(&sheet).unwrap();
                let reopened: SurfaceSheet = serde_json::from_slice(&saved).unwrap();
                assert_eq!(reopened, sheet);
            }
        }
        let mut sheet = corner_sheet();
        sheet.set_corner_join([0, 1], 0, CornerJoinKind::Butt, None, Some(0.8)).unwrap();
        let JointKind::Rip(rip) = &sheet.sheet.joints[2].kind else { panic!("the corner stays a rip") };
        assert_eq!(rip.lap, Lap::Miter { gap: 0.8 });
    }

    #[test]
    fn corner_join_invalid_overlap_names_the_thickness_limit_without_changing_the_sheet() {
        let thickness = corner_sheet().sheet.thickness;
        for amount in [0.0, -1.0, thickness + 0.5, f64::NAN, f64::INFINITY] {
            let mut sheet = corner_sheet();
            let before = sheet.clone();
            let error = sheet.set_corner_join([0, 1], 0, CornerJoinKind::PartialOverlap, Some(amount), None).unwrap_err();
            let message = error.to_string();
            assert!(message.contains(&format!("at most {} mm (sheet thickness)", sheet.sheet.thickness)), "{message}");
            assert!(message.contains("entered"), "{message}");
            assert!(!message.contains("joint"), "{message}");
            assert_eq!(sheet, before);
        }
        let mut sheet = corner_sheet();
        let thickness = sheet.sheet.thickness;
        sheet.set_corner_join([0, 1], 0, CornerJoinKind::PartialOverlap, Some(thickness), None).unwrap();
    }

    #[test]
    fn corner_join_invalid_choices_leave_the_surface_sheet_unchanged() {
        for (joints, covering, kind, overlap, gap) in [
            ([usize::MAX, 1], 0, CornerJoinKind::Butt, None, None),
            ([0, 0], 0, CornerJoinKind::Butt, None, None),
            ([0, 1], usize::MAX, CornerJoinKind::Butt, None, None),
            ([0, 1], 0, CornerJoinKind::Butt, None, Some(0.0)),
            ([0, 1], 0, CornerJoinKind::Butt, None, Some(-0.5)),
            ([0, 1], 0, CornerJoinKind::Butt, None, Some(f64::NAN)),
            ([0, 1], 0, CornerJoinKind::PartialOverlap, None, None),
            ([0, 1], 0, CornerJoinKind::PartialOverlap, Some(0.0), None),
            ([0, 1], 0, CornerJoinKind::PartialOverlap, Some(3.0), None),
            ([0, 1], 0, CornerJoinKind::PartialOverlap, Some(f64::INFINITY), None),
        ] {
            let mut sheet = corner_sheet();
            let before = sheet.clone();
            assert!(sheet.set_corner_join(joints, covering, kind, overlap, gap).is_err());
            assert_eq!(sheet, before);
        }
    }

    #[test]
    fn corner_join_refuses_missing_planar_corner_geometry_atomically() {
        for case in 0..5 {
            let mut sheet = corner_sheet();
            match case {
                0 => sheet.sheet.joints[0].kind = JointKind::Seam,
                1 => sheet.sheet.panels[1].surface = Surface::Cylinder { radius: 10.0, material_inward: false },
                2 => {
                    let JointKind::Rip(rip) = &mut sheet.sheet.joints[2].kind else { panic!("the fixture has a rip") };
                    rip.turns = vec![0.0; 2];
                }
                3 => {
                    sheet.sheet.joints.pop();
                }
                _ => {
                    sheet.sheet.joints.push(sheet.sheet.joints[2].clone());
                }
            }
            let before = sheet.clone();
            assert!(sheet.set_corner_join([0, 1], 0, CornerJoinKind::FullOverlap, None, None).is_err());
            assert_eq!(sheet, before);
        }
    }

    #[test]
    fn corner_join_joint_pair_ignores_panel_names_and_pair_order() {
        let mut first = corner_sheet();
        let mut second = first.clone();
        second.sheet.panels[1].name = "renamed second".into();
        second.sheet.panels[2].name = "renamed first".into();
        first.set_corner_join([0, 1], 0, CornerJoinKind::PartialOverlap, Some(1.0), None).unwrap();
        second.set_corner_join([1, 0], 0, CornerJoinKind::PartialOverlap, Some(1.0), None).unwrap();
        assert_eq!(first.sheet.joints, second.sheet.joints);
        let extra = Joint {
            a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
            b: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
            kind: JointKind::Rip(Rip {
                edges: (vec![Vec2::ZERO, Vec2::X], vec![Vec2::ZERO, Vec2::X]),
                curves: (Vec::new(), Vec::new()),
                turns: vec![0.0; 2],
                lap: Lap::Cut(0.0, 0.0),
                source: None,
            }),
        };
        second.sheet.joints.push(extra);
        second.set_corner_join([0, 1], 1, CornerJoinKind::FullOverlap, None, None).unwrap();
        let JointKind::Rip(rip) = &second.sheet.joints[2].kind else { panic!("the corner stays a rip") };
        assert_eq!(rip.lap, Lap::Overlap { covering_a: false, amount: None, gap: 0.5 });
    }

    #[test]
    fn corner_join_body_faces_resolve_to_unique_flange_bends() {
        let (mut sheet, body) = named_corner([7, 8]);
        let names = crate::naming::face_names(&body);
        for (face, part) in sheet.parts.iter().enumerate() {
            let Some(part) = part else { continue };
            let expected = sheet.bend_joint_for_part(&part.part);
            assert_eq!(sheet.bend_joint_for_face(&names[face], &body), expected);
        }
        assert_eq!(sheet.bend_joint_for_face("missing:top", &body), None);
        let first = sheet.parts.iter().position(|part| part.as_ref().and_then(|part| sheet.bend_joint_for_part(&part.part)) == Some(0)).unwrap();
        sheet.sheet.panels.push(sheet.sheet.panels[1].clone());
        assert_eq!(sheet.bend_joint_for_face(&names[first], &body), None);
        sheet.sheet.panels.pop();
        sheet.sheet.joints.push(sheet.sheet.joints[0].clone());
        assert_eq!(sheet.bend_joint_for_face(&names[first], &body), None);
    }

    fn unequal_corner(first_height: f64, second_height: f64, turn: f64) -> (SurfaceSheet, [usize; 2]) {
        let mut sheet = corner_sheet();
        sheet.sheet.panels.truncate(1);
        sheet.sheet.joints.clear();
        sheet.places = vec![Some(Rigid3::IDENTITY)];
        let first = FreeEdge { panel: 0, a: Vec2::ZERO, b: Vec2::new(120.0, 0.0), far_face: false };
        let second = FreeEdge { panel: 0, a: first.b, b: Vec2::new(120.0, 90.0), far_face: false };
        let covering = sheet.add_flange_on(first, first_height, turn, 2.0, "inside", HeightFrom::Outer, true).unwrap();
        let covered = sheet.add_flange_on(second, second_height, turn, 2.0, "inside", HeightFrom::Outer, true).unwrap();
        (sheet, [covering, covered])
    }

    #[test]
    fn corner_join_keeps_the_gap_between_folded_slanted_flanges() {
        use solidcraft_kernel::{DistanceShape, MeshTolerance, body_distance};

        let gap = 0.5;
        let chord = 1e-3;
        for (kind, overlap) in [(CornerJoinKind::FullOverlap, None), (CornerJoinKind::PartialOverlap, Some(1.0))] {
            let (mut sheet, [covering, covered]) = unequal_corner(20.0, 20.0, std::f64::consts::FRAC_PI_4);
            sheet.set_corner_join([covering, covered], covering, kind, overlap, Some(gap)).unwrap();
            let solids = sheet.corner_panel_solids(&sheet.develop().unwrap()).unwrap();
            let first = &solids[sheet.sheet.joints[covering].b.panel][0];
            let second = &solids[sheet.sheet.joints[covered].b.panel][0];
            let first_mesh = first.mesh(&MeshTolerance::chord(chord)).unwrap();
            let second_mesh = second.mesh(&MeshTolerance::chord(chord)).unwrap();
            let first = DistanceShape::new(first, &first_mesh, chord);
            let second = DistanceShape::new(second, &second_mesh, chord);
            let nearest = body_distance(&first, &second, 10.0).unwrap().unwrap();
            assert!(nearest.exact && (nearest.distance - gap).abs() < 1e-6, "{kind:?}: {nearest:?}");
        }
    }

    #[test]
    fn corner_join_refuses_new_overlap_with_a_third_panel_atomically() {
        let (mut sheet, [covering, covered]) = unequal_corner(40.0, 20.0, std::f64::consts::FRAC_PI_2);
        let index = sheet.sheet.joints[covering].b.panel;
        let dev = sheet.develop().unwrap();
        let place = crate::sheet_surface_convert::fold_onto(&sheet.sheet, &dev, &sheet.places).unwrap().places[index];
        let mut obstacle = sheet.sheet.panels[index].clone();
        obstacle.name = "third panel".into();
        obstacle.region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(119.0, -35.0), Vec2::new(119.5, -35.0), Vec2::new(119.5, -34.0), Vec2::new(119.0, -34.0)]),
            holes: Vec::new(),
        };
        sheet.sheet.panels.push(obstacle);
        sheet.places.push(place);
        let before = sheet.clone();
        let why = sheet.set_corner_join([covering, covered], covering, CornerJoinKind::FullOverlap, None, None).unwrap_err();
        assert!(why.to_string().contains("interferes with panel third panel"), "{why}");
        assert_eq!(sheet, before);
    }

    #[test]
    fn corner_join_full_overlap_restores_the_taller_covering_side() {
        let (mut sheet, [covering, covered]) = unequal_corner(40.0, 20.0, std::f64::consts::FRAC_PI_2);
        sheet.set_corner_join([covering, covered], covering, CornerJoinKind::FullOverlap, None, None).unwrap();
        let panel = sheet.sheet.joints[covering].b.panel;
        let corner = Vec2::new(120.0, -40.0);
        assert!(
            sheet.sheet.panels[panel].region.outer.segs.iter().any(|segment| segment.start().dist(corner) < 1e-9),
            "full overlap must not leave the old miter setback above the shorter flange: {:?}",
            sheet.sheet.panels[panel].region.outer.segs
        );
    }

    #[test]
    fn corner_join_unequal_height_modes_roundtrip_on_both_sides() {
        for taller in [0, 1] {
            let (mut sheet, joints) = if taller == 0 {
                unequal_corner(40.0, 20.0, std::f64::consts::FRAC_PI_2)
            } else {
                unequal_corner(20.0, 40.0, std::f64::consts::FRAC_PI_2)
            };
            for covering in [0, 1] {
                for (kind, overlap, gap, cut) in [
                    (CornerJoinKind::FullOverlap, None, None, 0.0),
                    (CornerJoinKind::PartialOverlap, Some(1.0), Some(0.8), 1.0),
                    (CornerJoinKind::Butt, None, None, 2.0 + 0.5 / 2.0_f64.sqrt()),
                    (CornerJoinKind::FullOverlap, None, Some(0.8), 0.0),
                ] {
                    sheet.set_corner_join(joints, joints[covering], kind, overlap, gap).unwrap();
                    let cut = if kind != CornerJoinKind::Butt && taller != covering { 2.0 + gap.unwrap_or(0.5) } else { cut };
                    let panel = sheet.sheet.joints[joints[taller]].b.panel;
                    let corner = Vec2::new(if taller == 0 { 120.0 - cut } else { cut }, -40.0);
                    assert!(
                        sheet.sheet.panels[panel].region.outer.segs.iter().any(|segment| segment.start().dist(corner) < 1e-9),
                        "{taller} {covering} {kind:?}: {:?}",
                        sheet.sheet.panels[panel].region.outer.segs
                    );
                    let folded = sheet.build().unwrap();
                    assert!(folded.face_count() > 0);
                    let area = sheet.regions.iter().map(Region2::area).sum::<f64>();
                    sheet.unfolded = true;
                    assert!(sheet.build().unwrap().face_count() > 0);
                    assert!((sheet.regions.iter().map(Region2::area).sum::<f64>() - area).abs() < 1e-9);
                    sheet.unfolded = false;
                    assert_eq!(sheet.build().unwrap().face_count(), folded.face_count());
                }
            }
        }
    }

    #[test]
    fn corner_join_slanted_unequal_height_modes_restore_the_original_butt_contour() {
        for angle in [72.0_f64, 108.0] {
            for heights in [(40.0, 20.0), (20.0, 40.0)] {
                let (mut sheet, joints) = unequal_corner(heights.0, heights.1, angle.to_radians());
                let original = sheet.sheet.panels.clone();
                for covering in joints {
                    for (kind, overlap) in
                        [(CornerJoinKind::FullOverlap, None), (CornerJoinKind::PartialOverlap, Some(1.0)), (CornerJoinKind::Butt, None)]
                    {
                        sheet.set_corner_join(joints, covering, kind, overlap, None).unwrap();
                        let folded = sheet.build().unwrap();
                        assert!(folded.face_count() > 0, "{angle} {heights:?} {covering} {kind:?}");
                        let area = sheet.regions.iter().map(Region2::area).sum::<f64>();
                        sheet.unfolded = true;
                        assert!(sheet.build().unwrap().face_count() > 0);
                        assert!((sheet.regions.iter().map(Region2::area).sum::<f64>() - area).abs() < 1e-9);
                        sheet.unfolded = false;
                        assert_eq!(sheet.build().unwrap().face_count(), folded.face_count());
                        if kind == CornerJoinKind::Butt {
                            for (before, after) in original.iter().zip(&sheet.sheet.panels) {
                                assert_eq!(before.region.outer.segs.len(), after.region.outer.segs.len());
                                for segment in &before.region.outer.segs {
                                    assert!(
                                        after.region.outer.segs.iter().any(|candidate| {
                                            segment.start().dist(candidate.start()) < 1e-9 && segment.end().dist(candidate.end()) < 1e-9
                                        }),
                                        "{angle} {heights:?} {covering}: {:?}",
                                        after.region.outer.segs
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn corner_join_modified_taller_side_is_refused_atomically() {
        let (mut sheet, joints) = unequal_corner(40.0, 20.0, std::f64::consts::FRAC_PI_2);
        let panel = sheet.sheet.joints[joints[0]].b.panel;
        let segments = &mut sheet.sheet.panels[panel].region.outer.segs;
        let index =
            segments.iter().position(|segment| matches!(*segment, Seg2::Line { a, b } if a.y == -40.0 && b.y == -20.0 && a.x == b.x)).unwrap();
        let Seg2::Line { a: start, b: end } = segments[index] else { panic!("the tail is straight") };
        let middle = start.lerp(end, 0.5) + Vec2::new(0.25, 0.0);
        segments.splice(index..=index, [Seg2::Line { a: start, b: middle }, Seg2::Line { a: middle, b: end }]);
        let before = sheet.clone();
        assert!(sheet.set_corner_join(joints, joints[0], CornerJoinKind::FullOverlap, None, None).is_err());
        assert_eq!(sheet, before);
    }

    #[test]
    fn corner_join_record_survives_body_rebuild_unfold_and_refold() {
        for kind in [CornerJoinKind::Butt, CornerJoinKind::PartialOverlap, CornerJoinKind::FullOverlap] {
            for covering in [0, 1] {
                let mut sheet = corner_sheet();
                sheet.places[0] = Some(Rigid3::IDENTITY);
                sheet.set_corner_join([0, 1], covering, kind, Some(1.0), None).unwrap();
                let JointKind::Rip(rip) = &sheet.sheet.joints[2].kind else { panic!("the corner stays a rip") };
                let lap = rip.lap;
                let folded = sheet.build().unwrap();
                assert!(folded.face_count() > 0);
                let picks = [sheet.far_edge_point(1).unwrap(), sheet.far_edge_point(2).unwrap()];
                assert_eq!(sheet.corner_joints_at(&folded, picks, 1e-7).unwrap(), [0, 1]);
                assert!(sheet.corner_joints_at(&folded, [picks[0], picks[0]], 1e-7).is_err());
                let flat_area = sheet.regions.iter().map(Region2::area).sum::<f64>();
                assert!(flat_area > 0.0);
                sheet.unfolded = true;
                let flat = sheet.build().unwrap();
                assert!(flat.face_count() > 0);
                assert!(sheet.corner_joints_at(&flat, picks, 1e-7).is_err());
                assert!((sheet.regions.iter().map(Region2::area).sum::<f64>() - flat_area).abs() < 1e-9);
                sheet.unfolded = false;
                let refolded = sheet.build().unwrap();
                assert_eq!(refolded.face_count(), folded.face_count());
                assert_eq!(sheet.corner_joints_at(&refolded, picks, 1e-7).unwrap(), [0, 1]);
                let JointKind::Rip(rip) = &sheet.sheet.joints[2].kind else { panic!("the corner stays a rip") };
                assert_eq!(rip.lap, lap);
                let saved = serde_json::to_vec(&sheet).unwrap();
                let mut reopened: SurfaceSheet = serde_json::from_slice(&saved).unwrap();
                assert_eq!(reopened.build().unwrap().face_count(), folded.face_count());
            }
        }
    }

    /// A plate with a notch in from its edge beyond a fold, 6.1 wide with a round end (what a
    /// 6 mm router leaves), its sides across the bend zone: the outline passes through the zone
    /// four times (#18560). With the round end in the flat that stays, just past the zone's start
    /// and inside the zone, the plate folds 90° into one valid solid of the flat's volume (K = 0.5
    /// puts the neutral surface mid-thickness, so the bend keeps the flat's volume), the notch open
    /// through the flange, and the flat pattern keeps the notch. The old flat-first model refused
    /// the last two; the rebuilt planner also needs a cross-joint cut for the last one.
    #[test]
    fn a_plate_folds_across_a_round_ended_notch_in_its_outline() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let rule = crate::ConvertRule {
            thickness: 1.5,
            k_factor: 0.5,
            bend_radius: 0.2,
            gap: 0.1,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 0.0,
            relief_width: 0.0,
            relief_depth: 0.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let (r, x0) = (3.05, 50.0);
        let v = Vec2::new;
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        for deepest in [75.0, 79.16, 79.5] {
            let what = format!("round end down to y = {deepest}");
            let c = deepest + r;
            let outline = Loop2 {
                segs: vec![
                    line(v(0.0, 0.0), v(200.0, 0.0)),
                    line(v(200.0, 0.0), v(200.0, 100.0)),
                    line(v(200.0, 100.0), v(x0 + 2.0 * r, 100.0)),
                    line(v(x0 + 2.0 * r, 100.0), v(x0 + 2.0 * r, c)),
                    Seg2::Arc { center: v(x0 + r, c), radius: r, start: 0.0, sweep: -PI },
                    line(v(x0, c), v(x0, 100.0)),
                    line(v(x0, 100.0), v(0.0, 100.0)),
                    line(v(0.0, 100.0), v(0.0, 0.0)),
                ],
            };
            let (mut s, _) =
                crate::SurfaceSheet::base("Body1", "R1", &rule, cad_values::Plane::XY, Region2 { outer: outline, holes: vec![] }, &[], 1)
                    .unwrap_or_else(|e| panic!("{what}: {e}"));
            let t = rule.thickness;
            let (a, b, fixed) = (Vec3::new(0.0, 80.0, t), Vec3::new(200.0, 80.0, t), Vec3::new(100.0, 10.0, t));
            let stays =
                s.fold_side(a, b, FRAC_PI_2, rule.bend_radius, "centerline", false, Some(fixed), false).unwrap_or_else(|e| panic!("{what}: {e}"));
            let j = s.add_fold(a, b, FRAC_PI_2, rule.bend_radius, "centerline", false, stays).unwrap_or_else(|e| panic!("{what}: {e}"));
            let body = s.build().unwrap_or_else(|e| panic!("{what}: {e}"));
            assert!(body.validity().is_empty(), "{what}: {:?}", body.validity());
            let area = 200.0 * 100.0 - (2.0 * r * (100.0 - c) + PI * r * r / 2.0);
            assert!(
                (solidcraft_kernel::measure(&body).unwrap().volume - area * t).abs() < 1e-6 * area * t,
                "{what}: {} vs {}",
                solidcraft_kernel::measure(&body).unwrap().volume,
                area * t
            );
            // Mid-thickness on the flange, halfway up it: in the notch is no material, beside it is.
            let dev = s.develop().unwrap();
            let folded = crate::sheet_surface_convert::fold_onto(&s.sheet, &dev, &s.places).unwrap();
            let panel = s.sheet.joints[j].b.panel;
            let place = folded.places[panel].unwrap();
            let on_flange = |x: f64| place.point(Vec3::new(x, -95.0, t / 2.0));
            assert!(matches!(body.classify_point(on_flange(x0 + r)), Ok(solidcraft_kernel::PointClass::Outside)), "{what}");
            assert!(matches!(body.classify_point(on_flange(x0 - 10.0)), Ok(solidcraft_kernel::PointClass::Inside)), "{what}");
            let flat: f64 = s.regions.iter().map(|f| f.outer.signed_area().abs() - f.holes.iter().map(|h| h.signed_area().abs()).sum::<f64>()).sum();
            assert!((flat - area).abs() < 0.02, "{what}: flat {flat} vs {area}");
        }
    }

    /// The tongue and the U-shaped piece around its slot meet three separate stretches
    /// of the fold line. The outer piece cannot have one bend that crosses the tongue's
    /// stretch. A line on the tongue alone still produces a valid solid of the flat's volume.
    #[test]
    fn a_fold_locates_the_strip_that_blocks_the_piece_around_it() {
        let rule = crate::ConvertRule {
            thickness: 2.0,
            k_factor: 0.5,
            bend_radius: 2.0,
            gap: 0.1,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 0.0,
            relief_width: 0.0,
            relief_depth: 0.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let v = Vec2::new;
        let outline = Loop2::polygon(&[v(-60.0, -40.0), v(60.0, -40.0), v(60.0, 40.0), v(-60.0, 40.0)]).ccw();
        let slot = Loop2::polygon(&[
            v(-10.0, -25.0),
            v(30.0, -25.0),
            v(30.0, 25.0),
            v(-10.0, 25.0),
            v(-10.0, 20.0),
            v(25.0, 20.0),
            v(25.0, -20.0),
            v(-10.0, -20.0),
        ]);
        let region = Region2 { outer: outline, holes: vec![slot.reversed()] };
        let (mut sheet, _) = crate::SurfaceSheet::base("Body1", "R1", &rule, Plane::XY, region, &[], 1).unwrap();
        let point = |y| Vec3::new(-7.0, y, 2.0);
        let fixed = Some(Vec3::new(-40.0, 0.0, 2.0));
        let angle = std::f64::consts::FRAC_PI_2;
        let why = sheet.fold_side(point(-40.0), point(40.0), angle, rule.bend_radius, "centerline", false, fixed, false).unwrap_err().to_string();
        assert!(why.contains("intervening strip at (-7.000, 0.000,"), "{why}");

        let (a, b) = (point(-15.0), point(15.0));
        let stays = sheet.fold_side(a, b, angle, rule.bend_radius, "centerline", false, fixed, false).unwrap();
        sheet.add_fold(a, b, angle, rule.bend_radius, "centerline", false, stays).unwrap();
        let body = sheet.build().unwrap();
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let want = (120.0 * 80.0 - (40.0 * 50.0 - 35.0 * 40.0)) * rule.thickness;
        let got = solidcraft_kernel::measure(&body).unwrap().volume;
        assert!((got - want).abs() < 1e-6 * want, "{got} vs {want}");
    }

    /// A 100° bend toward the material, R 2, T 2, K ½, anchored at its tangent lines along x from
    /// 0 to 100, between a 100 × 60 base laid flat in z = 0 (its material above) and a 20 mm
    /// flange. Folded, the zone turns round the axis along x through (y, z) = (0, 4), its outside
    /// face at radius 4 and its inside at 2: a point turned φ at radius ρ lies at y = −ρ sin φ,
    /// z = 4 − ρ cos φ. Its box: x 0..100; y −4..0, least where the outside faces −y at φ = 90°,
    /// inside the turn (read at sixteenths of 100°, the nearest, 87.5°, reaches −4 sin 87.5° =
    /// −3.9962… only); z 0..4 + 4 sin 10° (4.6945…), the outside at φ = 100°.
    #[test]
    fn a_folded_zones_box_reaches_round_its_turn() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let pts = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
            Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() }
        };
        let bend = Bend {
            angle: PI * 5.0 / 9.0,
            radius: 2.0,
            toward_material: true,
            datum: Datum::Tangent,
            length: 100.0,
            ends: ZoneEnds { near: (0.0, 100.0), far: (0.0, 100.0) },
            tails: (Tail::Keep, Tail::Keep),
            relief: (Relief::None, Relief::None),
            k_factor: None,
            keeps_overhang: [[false; 2]; 2],
        };
        let sheet = Sheet {
            thickness: 2.0,
            k_factor: 0.5,
            panels: vec![
                Panel { name: "base".into(), region: rect(0.0, 0.0, 100.0, 60.0), ..Panel::default() },
                Panel { name: "flange".into(), region: rect(0.0, -20.0, 100.0, 0.0), ..Panel::default() },
            ],
            joints: vec![Joint {
                a: Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X },
                b: Anchor { panel: 1, origin: Vec2::ZERO, dir: Vec2::X },
                kind: JointKind::Bend(bend),
            }],
            ..Sheet::default()
        };
        let Ok(dev) = develop(&sheet, &[(0, Rigid2::IDENTITY)]) else { panic!("the bracket lays out") };
        let Ok(folded) = fold(&sheet, &dev, &[Rigid3::IDENTITY]) else { panic!("the bracket folds") };
        let (Some(Some(bent)), Some(zone)) = (folded.bends.first(), dev.zones.first()) else { panic!("one bend: {dev:?}") };
        let b = bent_box(bent, &zone.region, 2.0, |p| p);
        let near = |a: Vec3, b: Vec3| a.dist(b) < 1e-9;
        let top = 4.0 + 4.0 * (PI / 18.0).det_sin();
        assert!(near(b.min, Vec3::new(0.0, -4.0, 0.0)) && near(b.max, Vec3::new(100.0, 0.0, top)), "{b:?}");
    }

    /// A hem's gap and length are finite numbers: a NaN fails `gap < 0.0` and `gap == 0.0` alike,
    /// and an infinite length leaves an infinite leg. On a 100 × 60 plate 2 thick, a NaN or an
    /// infinite gap (the length 8) and a NaN or an infinite length (the gap 1) are each refused,
    /// naming the value, before anything is made: the sheet is as it was.
    #[test]
    fn a_hem_whose_gap_or_length_is_not_finite_is_refused() {
        let rule = crate::ConvertRule {
            thickness: 2.0,
            k_factor: 0.5,
            bend_radius: 2.0,
            gap: 0.1,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 0.0,
            relief_width: 0.0,
            relief_depth: 0.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Vec2::new(100.0, 60.0), Vec2::new(0.0, 60.0)];
        let plate = Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() };
        let made = crate::SurfaceSheet::base("Plate", "R", &rule, cad_values::Plane::XY, plate, &[], 1);
        let (mut sheet, _) = made.unwrap_or_else(|e| panic!("the plate: {e}"));
        let before = sheet.clone();
        let edge = super::FreeEdge { panel: 0, a: Vec2::new(0.0, 0.0), b: Vec2::new(100.0, 0.0), far_face: false };
        let cases = [
            (8.0, f64::NAN, "the hem gap is not finite"),
            (8.0, f64::INFINITY, "the hem gap is not finite"),
            (f64::NAN, 1.0, "the hem length is not finite"),
            (f64::INFINITY, 1.0, "the hem length is not finite"),
        ];
        for (length, gap, why) in cases {
            let e = sheet.add_hem_on(edge, [false; 2], length, gap, false).err().map(|e| e.to_string()).unwrap_or_default();
            assert_eq!(e, why, "length {length}, gap {gap}");
            assert!(sheet == before, "length {length}, gap {gap}: the sheet changed");
        }
    }

    /// A side's foot moved up the bend's end must not leave an outline that crosses itself: here
    /// the side, from (5/7, 0) on the anchor to (8/7, -1), would follow the bend's end from (2, 0)
    /// down to (2, -3), across the edge from (8/7, -1) to (10, -1) the outline keeps.
    #[test]
    fn a_moved_foot_that_would_cross_the_outline_is_refused() {
        let pts = [(20.0, 0.0), (5.0 / 7.0, 0.0), (8.0 / 7.0, -1.0), (10.0, -1.0), (10.0, -10.0), (20.0, -10.0)].map(|(x, y)| Vec2::new(x, y));
        let segs = (0..pts.len()).map(|i| Seg2::Line { a: pts[i], b: pts[(i + 1) % pts.len()] }).collect();
        let region = Region2 { outer: Loop2 { segs }, holes: vec![] };
        let path = [Vec2::new(2.0, 0.0), Vec2::new(2.0, -3.0), Vec2::new(2.0, -3.0)];
        assert!(
            super::foot_moved(&region, RegionOrigins::unknown(&region), pts[1], &path, (Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)), 1e-9).is_none()
        );
    }

    #[test]
    fn trimming_a_panel_side_keeps_the_actual_parent_boundary_sources() {
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: vec![Loop2::circle(Vec2::new(5.0, 5.0), 1.0).reversed()],
        };
        let tag = |edge| Some(vec![crate::sheet_surface::ConvertedEdge { edge, faces: [0, edge + 1] }]);
        let origins = RegionOrigins { outer: (0..4).map(tag).collect(), holes: vec![vec![tag(4)]] };
        let anchor = Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::new(1.0, 0.0) };
        let moved = to_line(&region, origins.clone(), &anchor, 1.0, 0.0, 1.0, Vec2::new(0.0, 1.0), 0.0).unwrap().unwrap();
        let (cut, source) = (moved.region, moved.origins);
        // The x=0 side is replaced by x=1; only the shortened bottom/top and unchanged right retain their sources.
        assert_eq!(source.outer, vec![tag(0), tag(1), tag(2), None]);
        assert_eq!(source.holes, origins.holes);
        assert_eq!(cut.holes, region.holes);
        assert_eq!(cut.outer.segs[0].start(), Vec2::new(1.0, 0.0));
        assert_eq!(cut.outer.segs[2].end(), Vec2::new(1.0, 10.0));
        let mut mixed = origins.clone();
        for source in &mut mixed.outer {
            source.as_mut().unwrap().push(crate::sheet_surface::ConvertedEdge { edge: 8, faces: [8, 9] });
        }
        let source = to_line(&region, mixed.clone(), &anchor, 1.0, 0.0, 1.0, Vec2::new(0.0, 1.0), 0.0).unwrap().unwrap().origins;
        assert_eq!(source.outer, vec![None, mixed.outer[1].clone(), None, None]);
        assert_eq!(source.holes, mixed.holes);
    }

    #[test]
    fn a_moved_foot_keeps_parent_ends_and_marks_only_new_connectors_unknown() {
        let region =
            Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]), holes: Vec::new() };
        let tag = |edge| Some(vec![crate::sheet_surface::ConvertedEdge { edge, faces: [0, edge + 1] }]);
        let origins = RegionOrigins { outer: (0..4).map(tag).collect(), holes: Vec::new() };
        let path = [Vec2::new(1.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)];
        let (cut, source) = foot_moved(&region, origins, Vec2::ZERO, &path, (Vec2::ZERO, Vec2::new(1.0, 0.0)), 1e-9).unwrap();
        assert_eq!(cut.outer.segs.len(), 6);
        assert_eq!(source.outer, vec![tag(0), tag(1), tag(2), tag(3), None, None]);
    }

    #[test]
    fn filling_a_corner_bite_removes_only_the_consumed_arc_source() {
        let region = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a: Vec2::new(1.0, 0.0), b: Vec2::new(10.0, 0.0) },
                    Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(10.0, 10.0) },
                    Seg2::Line { a: Vec2::new(10.0, 10.0), b: Vec2::new(0.0, 10.0) },
                    Seg2::Line { a: Vec2::new(0.0, 10.0), b: Vec2::new(0.0, 1.0) },
                    Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start: PI / 2.0, sweep: -PI / 2.0 },
                ],
            },
            holes: Vec::new(),
        };
        let tag = |edge| Some(vec![crate::sheet_surface::ConvertedEdge { edge, faces: [0, edge + 1] }]);
        let origins = RegionOrigins { outer: (0..5).map(tag).collect(), holes: Vec::new() };
        let (filled, source) = fill_bites(&region, origins, Vec2::ZERO, 1.0);
        assert_eq!(filled.outer.segs.len(), 4);
        assert_eq!(source.outer, (0..4).map(tag).collect::<Vec<_>>());
        assert_eq!(filled.outer.segs[0].start(), Vec2::ZERO);
        assert_eq!(filled.outer.segs[3].end(), Vec2::ZERO);
    }

    /// #34869: a 90° wall beside a 45° flange runs on over the flange's end, and the flange stops the
    /// rule's gap behind it, whichever of the two was made first and also beside a 135° one. Two 90°
    /// walls, and a 90° wall beside a 120° one, are cut back alike.
    #[test]
    fn a_90_degree_wall_covers_the_end_of_a_45_degree_flange() {
        let (thickness, gap) = (2.5, 0.2);
        let rule = crate::ConvertRule {
            thickness,
            k_factor: 0.44,
            bend_radius: thickness,
            gap,
            corner_relief: crate::sheet::ReliefShape::Round,
            corner_relief_size: 8.0,
            relief_width: thickness,
            relief_depth: thickness,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        // The corner's lap, and whether the wall along x = 0 is the one that covers.
        let closed = |along_y: f64, along_x: f64, wall_first: bool| {
            let pts = [Vec2::new(0.0, 0.0), Vec2::new(80.0, 0.0), Vec2::new(80.0, 60.0), Vec2::new(0.0, 60.0)];
            let plate = Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() };
            let (mut sheet, _) = crate::SurfaceSheet::base("Body1", "R1", &rule, cad_values::Plane::XY, plate, &[], 1).unwrap();
            let mut flanges = [(Vec3::new(40.0, 0.0, thickness), 42.43, along_y), (Vec3::new(0.0, 30.0, thickness), 30.0, along_x)];
            if wall_first {
                flanges.reverse();
            }
            let made = flanges.map(|(at, height, angle)| {
                let edge = sheet.free_edge_at(at).unwrap().unwrap();
                let (joint, square) = sheet.flange_on(edge, height, angle.to_radians(), thickness, "inside", super::HeightFrom::Outer, true).unwrap();
                sheet.close_flange_corners(&[joint]).unwrap();
                sheet.slant_open_sides(&square).unwrap();
                sheet.clear_of_neighbours(&[joint]).unwrap();
                sheet.sheet.joints[joint].b.panel
            });
            let wall = made[usize::from(!wall_first)];
            let (a, lap) = sheet
                .sheet
                .joints
                .iter()
                .find_map(|joint| match &joint.kind {
                    JointKind::Rip(rip) if made.contains(&joint.a.panel) && made.contains(&joint.b.panel) => Some((joint.a.panel, rip.lap)),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("the corner of {along_y}° and {along_x}° did not close"));
            assert_eq!(sheet.build().unwrap().validity(), Vec::<String>::new(), "{along_y}° beside {along_x}°");
            (lap, a == wall)
        };
        for wall_first in [false, true] {
            for angle in [45.0, 135.0] {
                let (lap, wall_is_a) = closed(angle, 90.0, wall_first);
                assert_eq!(lap, Lap::Overlap { covering_a: wall_is_a, amount: None, gap }, "{angle}°, wall first: {wall_first}");
            }
            for angle in [90.0, 120.0] {
                assert_eq!(closed(angle, 90.0, wall_first).0, Lap::Miter { gap }, "{angle}°, wall first: {wall_first}");
            }
        }
    }

    #[test]
    fn opposite_side_flange_between_two_bends_stops_at_the_flat() {
        // #23366: 100 x 150 base (t=2, r=2, K=0.44), two 60 mm upward walls on y=0 and y=150,
        // then a 45 mm downward (flip=true) flange on x=100. Its bend must stop at y=4..146
        // (length 142) without crossing the two upward bends, and the folded solid must be valid.
        let rule = crate::ConvertRule {
            thickness: 2.0,
            k_factor: 0.44,
            bend_radius: 2.0,
            gap: 2.0,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 8.0,
            relief_width: 2.0,
            relief_depth: 1.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let pts = [Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Vec2::new(100.0, 150.0), Vec2::new(0.0, 150.0)];
        let plate = Region2 { outer: Loop2::polygon(&pts).ccw(), holes: Vec::new() };
        let (mut sheet, _) = crate::SurfaceSheet::base("Body1", "R1", &rule, cad_values::Plane::XY, plate.clone(), &[], 1).unwrap();
        let e1 = sheet.free_edge_at(Vec3::new(80.0, 0.0, 2.0)).unwrap().unwrap();
        let e2 = sheet.free_edge_at(Vec3::new(80.0, 150.0, 2.0)).unwrap().unwrap();
        let (j1, sq1) = sheet.flange_on(e1, 60.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).unwrap();
        let (j2, sq2) = sheet.flange_on(e2, 60.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).unwrap();
        sheet.close_flange_corners(&[j1, j2]).unwrap();
        sheet.slant_open_sides(&sq1).unwrap();
        sheet.slant_open_sides(&sq2).unwrap();
        sheet.clear_of_neighbours(&[j1, j2]).unwrap();
        sheet.build().unwrap();

        let e3 = sheet.free_edge_at(Vec3::new(100.0, 75.0, 2.0)).unwrap().unwrap();
        let (j3, sq3) = sheet.flange_on(e3, 45.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, true).unwrap();
        sheet.close_flange_corners(&[j3]).unwrap();
        sheet.slant_open_sides(&sq3).unwrap();
        sheet.clear_of_neighbours(&[j3]).unwrap();
        let solid = sheet.build().unwrap();
        assert_eq!(solid.validity(), Vec::<String>::new(), "folded solid must be valid");
        assert_eq!(solid.shell_count(), 1, "folded solid must have one shell");
        let folded_vol = solidcraft_kernel::measure(&solid).unwrap().volume;
        let flat_area: f64 = sheet.regions.iter().map(Region2::area).sum();
        eprintln!("folded_vol={folded_vol:.3}, flat_area*t={:.3}", flat_area * 2.0);
        assert!((folded_vol - flat_area * 2.0).abs() / (flat_area * 2.0) < 5e-3, "folded volume {folded_vol} vs flat*t {}", flat_area * 2.0);

        assert_eq!(sheet.bends.len(), 3);
        let b1 = &sheet.bends[0];
        let b2 = &sheet.bends[1];
        let b3 = &sheet.bends[2];
        assert!((b1.start.dist(b1.end) - 100.0).abs() < 1e-6);
        assert!((b2.start.dist(b2.end) - 100.0).abs() < 1e-6);
        assert!((b3.start.dist(b3.end) - 142.0).abs() < 1e-6, "bend 3 length should be 142, got {}", b3.start.dist(b3.end));
        // Bend 3's zone must not cross either existing bend's zone in the flat pattern.
        let mut work = crate::sheet::FlatWork::new();
        for (i, other) in [b1, b2].into_iter().enumerate() {
            let hit = crate::sheet_surface::boolean_past_holes(
                std::slice::from_ref(&b3.zone),
                std::slice::from_ref(&other.zone),
                BoolOp::Intersect,
                &[],
                &[],
                &mut work,
            )
            .unwrap();
            let overlap: f64 = hit.geometry.iter().map(Region2::area).sum();
            assert!(overlap < 1e-6, "bend 3 zone overlaps bend {} zone by {overlap}", i + 1);
        }
        // Unfolding and refolding must both produce valid single-shell solids.
        sheet.flat_matches_body().unwrap();
        sheet.unfolded = true;
        let flat_solid = sheet.build().unwrap();
        assert_eq!(flat_solid.validity(), Vec::<String>::new(), "unfolded solid must be valid");
        assert_eq!(flat_solid.shell_count(), 1);
        sheet.unfolded = false;
        let refolded = sheet.build().unwrap();
        assert_eq!(refolded.validity(), Vec::<String>::new(), "refolded solid must be valid");
        assert_eq!(refolded.shell_count(), 1);

        // Same geometry built with `material_outside` and `outside` positions (where `by > 0`
        // extends the panel edge via `move_stretch`): the flange must still stop at y=4..146
        // without extending into or crossing the existing bends.
        for pos in ["material_outside", "outside"] {
            let (mut s, _) = crate::SurfaceSheet::base("Body1", "R1", &rule, cad_values::Plane::XY, plate.clone(), &[], 1).unwrap();
            let e1 = s.free_edge_at(Vec3::new(80.0, 0.0, 2.0)).unwrap().unwrap();
            let e2 = s.free_edge_at(Vec3::new(80.0, 150.0, 2.0)).unwrap().unwrap();
            let (j1, sq1) = s.flange_on(e1, 60.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).unwrap();
            let (j2, sq2) = s.flange_on(e2, 60.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).unwrap();
            s.close_flange_corners(&[j1, j2]).unwrap();
            s.slant_open_sides(&sq1).unwrap();
            s.slant_open_sides(&sq2).unwrap();
            s.clear_of_neighbours(&[j1, j2]).unwrap();
            s.build().unwrap();

            let e3 = s.free_edge_at(Vec3::new(100.0, 75.0, 2.0)).unwrap().unwrap();
            let (j3, sq3) = s.flange_on(e3, 45.0, std::f64::consts::FRAC_PI_2, 2.0, pos, super::HeightFrom::Outer, true).unwrap();
            s.close_flange_corners(&[j3]).unwrap();
            s.slant_open_sides(&sq3).unwrap();
            s.clear_of_neighbours(&[j3]).unwrap();
            let solid = s.build().unwrap();
            assert_eq!(solid.validity(), Vec::<String>::new(), "{pos}: folded solid must be valid");
            assert_eq!(solid.shell_count(), 1, "{pos}: single shell");
            let b3 = &s.bends[2];
            assert!((b3.start.dist(b3.end) - 142.0).abs() < 1e-6, "{pos}: bend 3 length should be 142, got {}", b3.start.dist(b3.end));
            for (i, other) in [&s.bends[0], &s.bends[1]].into_iter().enumerate() {
                let hit = crate::sheet_surface::boolean_past_holes(
                    std::slice::from_ref(&b3.zone),
                    std::slice::from_ref(&other.zone),
                    BoolOp::Intersect,
                    &[],
                    &[],
                    &mut work,
                )
                .unwrap();
                let overlap: f64 = hit.geometry.iter().map(Region2::area).sum();
                assert!(overlap < 1e-6, "{pos}: bend 3 overlaps bend {} by {overlap}", i + 1);
            }
        }

        // Reverse order: downward flange on x=100 added first (full 150 mm), then upward walls on
        // y=0 and y=150 added second; each upward wall must stop at x=96 (length 96), clear of
        // the downward bend zone.
        let (mut rev, _) = crate::SurfaceSheet::base("Body1", "R1", &rule, cad_values::Plane::XY, plate.clone(), &[], 1).unwrap();
        let e3 = rev.free_edge_at(Vec3::new(100.0, 75.0, 2.0)).unwrap().unwrap();
        let (j3, sq3) = rev.flange_on(e3, 45.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, true).unwrap();
        rev.close_flange_corners(&[j3]).unwrap();
        rev.slant_open_sides(&sq3).unwrap();
        rev.clear_of_neighbours(&[j3]).unwrap();
        rev.build().unwrap();

        let e1 = rev.free_edge_at(Vec3::new(50.0, 0.0, 2.0)).unwrap().unwrap();
        let e2 = rev.free_edge_at(Vec3::new(50.0, 150.0, 2.0)).unwrap().unwrap();
        let (j1, sq1) = rev.flange_on(e1, 60.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).unwrap();
        let (j2, sq2) = rev.flange_on(e2, 60.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).unwrap();
        rev.close_flange_corners(&[j1, j2]).unwrap();
        rev.slant_open_sides(&sq1).unwrap();
        rev.slant_open_sides(&sq2).unwrap();
        rev.clear_of_neighbours(&[j1, j2]).unwrap();
        let rev_solid = rev.build().unwrap();
        assert_eq!(rev_solid.validity(), Vec::<String>::new(), "reverse order solid must be valid");
        assert_eq!(rev_solid.shell_count(), 1);
        assert!((rev.bends[0].start.dist(rev.bends[0].end) - 150.0).abs() < 1e-6);
        assert!((rev.bends[1].start.dist(rev.bends[1].end) - 96.0).abs() < 1e-6, "rev bend 1 len={}", rev.bends[1].start.dist(rev.bends[1].end));
        assert!((rev.bends[2].start.dist(rev.bends[2].end) - 96.0).abs() < 1e-6, "rev bend 2 len={}", rev.bends[2].start.dist(rev.bends[2].end));

        // A partial opposite-side flange ending well clear of the corner (x=0..85 vs x=96..100)
        // must not trim the flange on x=100.
        let (mut partial, _) = crate::SurfaceSheet::base("Body1", "R1", &rule, cad_values::Plane::XY, plate.clone(), &[], 1).unwrap();
        let e1 = partial.free_edge_at(Vec3::new(50.0, 0.0, 2.0)).unwrap().unwrap();
        let (js, sqs) = partial
            .flanges_on(
                e1,
                &[(0.0, 0.85, 60.0, std::f64::consts::FRAC_PI_2, false)],
                2.0,
                "inside",
                0.0,
                FlangeEnds::default(),
                super::HeightFrom::Outer,
            )
            .unwrap();
        partial.close_flange_corners(&js).unwrap();
        partial.slant_open_sides(&sqs).unwrap();
        partial.clear_of_neighbours(&js).unwrap();
        partial.build().unwrap();
        let e3 = partial.free_edge_at(Vec3::new(100.0, 75.0, 2.0)).unwrap().unwrap();
        let (j3, sq3) = partial.flange_on(e3, 45.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, true).unwrap();
        partial.close_flange_corners(&[j3]).unwrap();
        partial.slant_open_sides(&sq3).unwrap();
        partial.clear_of_neighbours(&[j3]).unwrap();
        let partial_solid = partial.build().unwrap();
        assert_eq!(partial_solid.validity(), Vec::<String>::new());
        assert!((partial.bends[1].start.dist(partial.bends[1].end) - 150.0).abs() < 1e-6);

        // Two bends on the opposite edges of a 6 mm strip would take y=0..4 and y=2..6, overlapping
        // (#28156): the second flange is refused cleanly, naming the overlap, without mutating the
        // sheet. (Before, it built, and a flange on the strip's end, between the two, was refused.)
        let narrow_plate = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(100.0, 0.0), Vec2::new(100.0, 6.0), Vec2::new(0.0, 6.0)]),
            holes: Vec::new(),
        };
        let (mut narrow, _) = crate::SurfaceSheet::base("Body1", "R1", &rule, cad_values::Plane::XY, narrow_plate.clone(), &[], 1).unwrap();
        let ne1 = narrow.free_edge_at(Vec3::new(50.0, 0.0, 2.0)).unwrap().unwrap();
        let (nj1, nsq1) = narrow.flange_on(ne1, 20.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).unwrap();
        narrow.close_flange_corners(&[nj1]).unwrap();
        narrow.slant_open_sides(&nsq1).unwrap();
        narrow.clear_of_neighbours(&[nj1]).unwrap();
        narrow.build().unwrap();
        let before_joints = narrow.sheet.joints.len();
        let before_panels = narrow.sheet.panels.len();
        let ne2 = narrow.free_edge_at(Vec3::new(50.0, 6.0, 2.0)).unwrap().unwrap();
        let e = narrow.flange_on(ne2, 20.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).err();
        // Each bend takes (R + T)·tan 45° = 4 of the 6 mm, so the strip lacks 4 + 4 - 6 = 2.
        let overlap = "the two bends would overlap: make the part between the two bends at least 2.000 mm wider";
        assert!(e.as_ref().is_some_and(|e| e.to_string().contains(overlap)), "{e:?}");
        assert_eq!(narrow.sheet.joints.len(), before_joints);
        assert_eq!(narrow.sheet.panels.len(), before_panels);
        // Set back 60 mm at one end, each of the two bends runs along 40 mm of its edge. At
        // opposite ends they lie beside no part of each other and both build; at the same end
        // they still overlap. Only the bends' own stretches count, not their whole edges.
        let set_back = |at_start: bool| super::FlangeEnds { setback: if at_start { (60.0, 0.0) } else { (0.0, 60.0) }, extension: (0.0, 0.0) };
        let run = [(super::WHOLE_EDGE.0, super::WHOLE_EDGE.1, 20.0, std::f64::consts::FRAC_PI_2, false)];
        let mut built = 0;
        for second_at_start in [true, false] {
            let (mut s, _) = crate::SurfaceSheet::base("Body1", "R1", &rule, cad_values::Plane::XY, narrow_plate.clone(), &[], 1).unwrap();
            let e1 = s.free_edge_at(Vec3::new(80.0, 0.0, 2.0)).unwrap().unwrap();
            let (j1, sq1) = s.flanges_on(e1, &run, 2.0, "inside", 0.0, set_back(true), super::HeightFrom::Outer).unwrap();
            s.close_flange_corners(&j1).unwrap();
            s.slant_open_sides(&sq1).unwrap();
            s.clear_of_neighbours(&j1).unwrap();
            s.build().unwrap();
            let e2 = s.free_edge_at(Vec3::new(50.0, 6.0, 2.0)).unwrap().unwrap();
            match s.flanges_on(e2, &run, 2.0, "inside", 0.0, set_back(second_at_start), super::HeightFrom::Outer) {
                Ok((j2, sq2)) => {
                    s.close_flange_corners(&j2).unwrap();
                    s.slant_open_sides(&sq2).unwrap();
                    s.clear_of_neighbours(&j2).unwrap();
                    let solid = s.build().unwrap();
                    assert_eq!(solid.validity(), Vec::<String>::new());
                    assert_eq!(s.bends.len(), 2);
                    for bend in &s.bends {
                        assert!((bend.start.dist(bend.end) - 40.0).abs() < 1e-6, "{}", bend.start.dist(bend.end));
                    }
                    built += 1;
                }
                Err(e) => assert!(e.to_string().contains("the two bends would overlap"), "{e}"),
            }
        }
        assert_eq!(built, 1, "only the bends at opposite ends build");

        // Multi-run atomicity: if a later run on the same edge is completely consumed by an
        // existing opposite-side bend (0.98..1.0 is only 3 mm < 4 mm setback), the whole call
        // fails without applying the earlier run.
        let (mut multi, _) = crate::SurfaceSheet::base("Body1", "R1", &rule, cad_values::Plane::XY, plate, &[], 1).unwrap();
        let me1 = multi.free_edge_at(Vec3::new(80.0, 0.0, 2.0)).unwrap().unwrap();
        let me2 = multi.free_edge_at(Vec3::new(80.0, 150.0, 2.0)).unwrap().unwrap();
        let (mj1, msq1) = multi.flange_on(me1, 60.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).unwrap();
        let (mj2, msq2) = multi.flange_on(me2, 60.0, std::f64::consts::FRAC_PI_2, 2.0, "inside", super::HeightFrom::Outer, false).unwrap();
        multi.close_flange_corners(&[mj1, mj2]).unwrap();
        multi.slant_open_sides(&msq1).unwrap();
        multi.slant_open_sides(&msq2).unwrap();
        multi.clear_of_neighbours(&[mj1, mj2]).unwrap();
        multi.build().unwrap();
        let m_before_joints = multi.sheet.joints.len();
        let m_before_panels = multi.sheet.panels.len();
        let me3 = multi.free_edge_at(Vec3::new(100.0, 75.0, 2.0)).unwrap().unwrap();
        assert!(
            multi
                .flanges_on(
                    me3,
                    &[(0.0, 0.98, 45.0, std::f64::consts::FRAC_PI_2, true), (0.98, 1.0, 45.0, std::f64::consts::FRAC_PI_2, true)],
                    2.0,
                    "inside",
                    0.0,
                    FlangeEnds::default(),
                    super::HeightFrom::Outer,
                )
                .is_err()
        );
        assert_eq!(multi.sheet.joints.len(), m_before_joints);
        assert_eq!(multi.sheet.panels.len(), m_before_panels);
    }
    fn review_source_plate() -> crate::SurfaceSheet {
        let rule = crate::ConvertRule {
            thickness: 2.0,
            k_factor: 0.5,
            bend_radius: 1.0,
            gap: 0.1,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 0.0,
            relief_width: 0.0,
            relief_depth: 0.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let region =
            Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(20.0, 0.0), Vec2::new(20.0, 10.0), Vec2::new(0.0, 10.0)]), holes: Vec::new() };
        crate::SurfaceSheet::base("Plate", "Rule", &rule, cad_values::Plane::XY, region, &[], 1).unwrap().0
    }

    /// A build stopped part way (cancelled, or out of its limit of work) is a stop, never a part
    /// refused for its flat lying over itself, whatever its flat does: a 100 x 80 plate (T 2, R 4)
    /// with a flange set back 2.5 at both ends, and one on the edge beside it that doubles
    /// (6 - 2.5) x 6 of the flat. Stopped at its first check for a stop, its second, its fourth
    /// and so on, up to the build that ends.
    #[test]
    fn a_build_stopped_where_the_flat_lies_over_itself_is_a_stop() {
        let rule = crate::ConvertRule {
            thickness: 2.0,
            k_factor: 0.5,
            bend_radius: 4.0,
            gap: 1.0,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 8.0,
            relief_width: 2.0,
            relief_depth: 1.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let plate =
            Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(100.0, 80.0), Vec2::new(0.0, 80.0)]), holes: Vec::new() };
        let (mut tray, _) = crate::SurfaceSheet::base("Tray", "G", &rule, cad_values::Plane::XY, plate, &[], 1).unwrap();
        let run = [(super::WHOLE_EDGE.0, super::WHOLE_EDGE.1, 20.0, std::f64::consts::FRAC_PI_2, false)];
        for (edge, back) in [(Vec3::new(50.0, 0.0, 2.0), 2.5), (Vec3::new(0.0, 40.0, 2.0), 0.0)] {
            let edge = tray.free_edge_at(edge).unwrap().unwrap();
            let ends = super::FlangeEnds { setback: (back, back), extension: (0.0, 0.0) };
            let (made, square) = tray.flanges_on(edge, &run, 4.0, "inside", 0.0, ends, super::HeightFrom::Outer).unwrap();
            tray.close_flange_corners(&made).unwrap();
            tray.slant_open_sides(&square).unwrap();
            tray.clear_of_neighbours(&made).unwrap();
        }
        let mut whole = tray.clone();
        whole.build().unwrap();
        assert!(whole.doubled.is_some_and(|area| (area - 21.0).abs() < 1e-6), "{:?}", whole.doubled);
        let mut stops = 0;
        for checks in (0..40).map(|k| 1u64 << k) {
            let (built, stopped) = solidcraft_kernel::within_polls(checks, || tray.clone().build());
            if !stopped {
                break;
            }
            assert!(matches!(built, Err(DocError::Kernel(solidcraft_kernel::KernelError::Stopped(_)))), "{checks}: {:?}", built.err());
            stops += 1;
        }
        assert!(stops > 0, "the build never looks for a stop");
    }

    #[test]
    fn mirrored_panel_origins_follow_each_loops_actual_normalization() {
        let mut sheet = review_source_plate();
        let outer = sheet.sheet.panels[0].region.outer.clone();
        let hole = Loop2::polygon(&[Vec2::new(2.0, 2.0), Vec2::new(4.0, 2.0), Vec2::new(4.0, 4.0), Vec2::new(2.0, 4.0)]);
        let tag = |edge| Some(vec![crate::sheet_surface::ConvertedEdge { edge, faces: [0, edge + 1] }]);
        for canonical in [true, false] {
            let region = Region2 {
                outer: if canonical { outer.clone() } else { outer.reversed() },
                holes: vec![if canonical { hole.reversed() } else { hole.clone() }],
            };
            sheet.sheet.panels[0].region = region;
            sheet.remember_panel_origins(0, RegionOrigins { outer: (0..4).map(tag).collect(), holes: vec![(4..8).map(tag).collect()] });
            sheet.turn_charts_over();
            let source = sheet.panel_origins(0);
            let want_outer = if canonical { (0..4).rev().map(tag).collect::<Vec<_>>() } else { (0..4).map(tag).collect() };
            let want_hole = if canonical { (4..8).rev().map(tag).collect::<Vec<_>>() } else { (4..8).map(tag).collect() };
            assert_eq!(source.outer, want_outer);
            assert_eq!(source.holes, vec![want_hole]);
        }
    }

    #[test]
    fn an_unchanged_panel_side_keeps_its_original_boundary_source() {
        let region =
            Region2 { outer: Loop2::polygon(&[Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]), holes: Vec::new() };
        let tag = |edge| Some(vec![crate::sheet_surface::ConvertedEdge { edge, faces: [0, edge + 1] }]);
        let origins = RegionOrigins { outer: (0..4).map(tag).collect(), holes: Vec::new() };
        let anchor = Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X };
        let moved = to_line(&region, origins.clone(), &anchor, 1.0, 0.0, 0.0, Vec2::Y, 0.0).unwrap().unwrap();
        let (kept, source) = (moved.region, moved.origins);
        assert_eq!(kept, region);
        assert_eq!(source, origins);
    }

    /// A plate 2 thick (R 1, K 0.44, gap 0.5, bend reliefs 2 x 1) with outline `outer` and
    /// `holes`, as a base flange makes it, and its free edges through `picks`, each running with
    /// its material on its left.
    fn plate_with_edges(outer: &[Vec2], holes: &[&[Vec2]], picks: &[Vec2]) -> (crate::SurfaceSheet, Vec<FreeEdge>) {
        let rule = crate::ConvertRule {
            thickness: 2.0,
            k_factor: 0.44,
            bend_radius: 1.0,
            gap: 0.5,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 0.0,
            relief_width: 2.0,
            relief_depth: 1.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let region = Region2 { outer: Loop2::polygon(outer).ccw(), holes: holes.iter().map(|h| Loop2::polygon(h).ccw().reversed()).collect() };
        let sheet = crate::SurfaceSheet::base("Plate", "Rule", &rule, Plane::XY, region, &[], 1).unwrap().0;
        let panel = &sheet.sheet.panels[0].region;
        let edges = picks
            .iter()
            .map(|&p| {
                // The base's chart mirrors the sketch's y.
                let p = Vec2::new(p.x, -p.y);
                let (x, y) = std::iter::once(&panel.outer)
                    .chain(&panel.holes)
                    .flat_map(|l| &l.segs)
                    .find_map(|s| match *s {
                        Seg2::Line { a, b } if s.point_at(s.closest_param(p).clamp(0.0, 1.0)).dist(p) <= 1e-9 => Some((a, b)),
                        _ => None,
                    })
                    .unwrap();
                let left = crate::sheet_surface_cuts::region_holds(panel, x.lerp(y, 0.5) + (y - x).perp() * 1e-6);
                let (a, b) = if left { (x, y) } else { (y, x) };
                FreeEdge { panel: 0, a, b, far_face: false }
            })
            .collect();
        (sheet, edges)
    }

    /// The flanges, `height` high at 90°, an Edge Flange makes on `edges` picked together (see
    /// `eval_more`): its inside corners slit, then each flange, then their corners closed and their
    /// sides slanted. Their bends' joints.
    fn flange_together(sheet: &mut crate::SurfaceSheet, edges: &[FreeEdge], height: f64) -> Result<Vec<usize>> {
        let t = sheet.sheet.thickness;
        let depth = (1.0 + t) * (PI / 4.0).det_tan() + t;
        // Picked on the sheet's surface, each bends away from the material.
        let spread = solidcraft_feature_sheet_metal::flat::corner_spread(PI / 2.0, 1.0, t, sheet.sheet.k_factor, false);
        let edges = sheet.slit_inside_corners(edges, depth, spread)?;
        let (mut made, mut square) = (Vec::new(), Vec::new());
        for edge in edges {
            let run = [(WHOLE_EDGE.0, WHOLE_EDGE.1, height, PI / 2.0, false)];
            let (joints, sides) = sheet.flanges_on(edge, &run, 1.0, "inside", 0.0, FlangeEnds::default(), HeightFrom::Outer)?;
            made.push(joints);
            square.push(sides);
        }
        for joints in &made {
            sheet.close_flange_corners(joints)?;
        }
        for sides in &square {
            sheet.slant_open_sides(sides)?;
        }
        Ok(made.into_iter().flatten().collect())
    }

    /// #34074 and #40695 together: at a corner of 60 degrees, the end of the strip a set-back flange's
    /// edge moved out by is a short slanted side that runs into the panel, as a small chamfer
    /// does. It is no side of the plate: the flange beside it ends square at the corner, and isn't
    /// carried along the strip onto the other flange. The strip is R = 1 long, so it ends
    /// cos 60 = 0.5 inside the second edge, short of that bend's start 3 inside.
    #[test]
    fn a_set_back_flanges_strip_end_at_a_sharp_corner_is_no_chamfer() {
        let v = Vec2::new;
        let top = 60.0 * (PI / 3.0).det_sin();
        let plate = [v(0.0, 0.0), v(100.0, 0.0), v(100.0, top), v(30.0, top)];
        let (mut sheet, edges) = plate_with_edges(&plate, &[], &[v(50.0, 0.0), v(15.0, top / 2.0)]);
        let hair = FlangeEnds { setback: (1e-7, 1e-7), extension: (0.0, 0.0) };
        let run = [(WHOLE_EDGE.0, WHOLE_EDGE.1, 20.0, PI / 2.0, false)];
        sheet.flanges_on(edges[0], &run, 1.0, "outside", 0.0, hair, HeightFrom::Outer).unwrap();
        // The outline's own edge: the set-back moved its end by a hair.
        let on_edge = |s: &&Seg2| s.point_at(0.5).dist(edges[1].a.lerp(edges[1].b, 0.5)) < 1e-6;
        let side = sheet.sheet.panels[0].region.outer.segs.iter().find(on_edge).unwrap();
        let (a, b) = (side.start(), side.end());
        let d = (b - a).normalized().unwrap();
        let (p, q) = sheet.moved_ends(0, (a, b, d), 0.0, 3.0);
        let (from, to) = if a.length() < b.length() { (a, p) } else { (b, q) };
        assert!(from.length() < 1e-6, "the corner is an end of the edge: {a:?} {b:?}");
        assert!(from.dist(to) < 1e-6, "the bend ends at the corner, not {} mm along from it", from.dist(to));
    }

    /// The area the flat's pieces (each panel less its trims, the bends' zones, their tabs, as
    /// `build` joins them) take together, and the sum of their own areas: the same where none lies
    /// over another.
    fn flat_overlap(sheet: &crate::SurfaceSheet) -> (f64, f64) {
        let dev = sheet.develop().unwrap();
        let pieces = crate::sheet_surface::pieces(&dev, &[], &[], &mut crate::sheet::FlatWork::new()).unwrap();
        let parts: Vec<Region2> = pieces.geometry.into_iter().map(|(_, r)| r).collect();
        let sum: f64 = parts.iter().map(|r| r.area().abs()).sum();
        let union = solidcraft_kernel::planar_regions_boolean(&parts[..1], &parts[1..], BoolOp::Union, 1e-7).unwrap();
        (union.iter().map(|r| r.area().abs()).sum(), sum)
    }

    #[test]
    fn an_inside_corner_relief_follows_the_signed_bend_offset() {
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let outer = [v(0.0, 0.0), v(200.0, 0.0), v(200.0, 200.0), v(0.0, 200.0)];
        let hole = [v(50.0, 50.0), v(150.0, 50.0), v(150.0, 150.0), v(50.0, 150.0)];
        for offset in [0.0, 5.0, -3.0, 8.0] {
            let (mut sheet, edges) = plate_with_edges(&outer, &[&hole], &[v(100.0, 50.0), v(50.0, 100.0)]);
            let depth = solidcraft_feature_sheet_metal::flat::inside_corner_depth(1.0, 2.0, PI / 2.0, offset);
            let spread = PI / 2.0 * (1.0 + 0.44 * 2.0) - 2.0;
            let cut_edges = sheet.slit_inside_corners(&edges, depth, spread).unwrap();
            // Exact line endpoints of the terminal wall, in the mirrored panel chart.
            // depth/sin(45) + gap along the bisector: each coordinate retreats
            // depth + gap/sqrt(2). The bend start retreats 3 - offset.
            let tip = sheet.sheet.panels[0]
                .region
                .holes
                .iter()
                .flat_map(|h| &h.segs)
                .filter_map(|s| match *s {
                    Seg2::Line { a, b } if (a.x + a.y + b.x + b.y).abs() < 1e-8 => Some(a.lerp(b, 0.5)),
                    _ => None,
                })
                .min_by(|a, b| a.x.total_cmp(&b.x))
                .unwrap();
            let expected = 50.0 - (5.0_f64 - offset).max(0.0) - 0.5 / 2f64.sqrt();
            assert!((tip.x - expected).abs() < 1e-8, "offset {offset}: {tip:?}, expected {expected}");
            if offset <= 5.0 {
                let bend = 47.0 + offset;
                assert!((bend - tip.x - (2.0 + 0.5 / 2f64.sqrt())).abs() < 1e-8);
            }
            let mut made = Vec::new();
            let mut square = Vec::new();
            for edge in cut_edges {
                let run = [(WHOLE_EDGE.0, WHOLE_EDGE.1, 15.0, PI / 2.0, false)];
                let (joints, sides) = sheet.flanges_on(edge, &run, 1.0, "inside", offset, FlangeEnds::default(), HeightFrom::Outer).unwrap();
                for &j in &joints {
                    let anchor = sheet.sheet.joints[j].a;
                    // These bends turn away from the picked surface: the cylinder axis
                    // is one inside radius toward material from the virtual sharp.
                    let axis = anchor.origin + anchor.dir.perp();
                    let transverse = if anchor.dir.x.abs() < 0.5 { axis.x } else { -axis.y };
                    assert!((transverse - (47.0 + offset)).abs() < 1e-8);
                    if offset <= 5.0 {
                        assert!((transverse - tip.x - (2.0 + 0.5 / 2f64.sqrt())).abs() < 1e-8);
                    }
                }
                made.push(joints);
                square.push(sides);
            }
            for joints in made {
                sheet.close_flange_corners(&joints).unwrap();
            }
            for sides in square {
                sheet.slant_open_sides(&sides).unwrap();
            }
            sheet.build().unwrap();
            let (union, sum) = flat_overlap(&sheet);
            assert!((union - sum).abs() < 1e-6, "offset {offset}: flat overlap {}", sum - union);
        }
    }

    /// Edge flanges on all four edges of a plain 100 x 80 hole, picked together (#11903): laid
    /// flat in the hole beside one another, they would run into each other at its corners. Each
    /// corner is slit on its diagonal, so each flange gives up no relief at its ends, its bend
    /// runs from slit to slit and its ends follow the diagonal: the sheet builds, and no piece of
    /// its flat lies over another. Picked on the sheet's surface, each bends away from the
    /// material: the outside of its bend, R + T = 3, gets furthest past the side it ends on
    /// `turn` = 66.738° round, where 3 cos a sin² a = 1, by 3 sin a − 2 + cot a = 1.186, more than
    /// the 0.953 its allowance puts it out laid flat. So the slit is the gap 0.5 and twice that
    /// times cos 45° wide, and leaves each edge (w / 2) / sin 45° shorter at each end. Its sharp lies a
    /// thickness (2) inside its edge, where the slit's sides lie that much further apart.
    #[test]
    fn flanges_on_a_holes_four_edges_picked_together_end_on_its_corners_diagonals() {
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let outer = [v(0.0, 0.0), v(200.0, 0.0), v(200.0, 150.0), v(0.0, 150.0)];
        let hole = [v(50.0, 35.0), v(150.0, 35.0), v(150.0, 115.0), v(50.0, 115.0)];
        let (mut sheet, edges) = plate_with_edges(&outer, &[&hole], &[v(100.0, 35.0), v(100.0, 115.0), v(50.0, 75.0), v(150.0, 75.0)]);
        let made = flange_together(&mut sheet, &edges, 15.0).unwrap();
        let turn = (2.0 / 3f64.sqrt() * 70f64.to_radians().det_cos()).det_acos();
        let spread = 3.0 * turn.det_sin() - 2.0 + 1.0 / turn.det_tan();
        let wide = 0.5 + 2.0 * spread / 2f64.sqrt();
        let cut = wide / 2.0 * 2f64.sqrt();
        let lengths: Vec<f64> = made
            .iter()
            .map(|&j| match &sheet.sheet.joints[j].kind {
                JointKind::Bend(b) => b.length,
                _ => f64::NAN,
            })
            .collect();
        for (got, want) in lengths.iter().zip([100.0, 100.0, 80.0, 80.0]) {
            assert!((got - (want - 2.0 * cut + 2.0 * 2.0)).abs() < 1e-9, "{lengths:?}");
        }
        sheet.build().unwrap();
        let (union, sum) = flat_overlap(&sheet);
        assert!((union - sum).abs() < 1e-6, "the flat's pieces overlap by {}", sum - union);
    }

    /// Edge flanges on the two edges at the corner an L's outline turns in at, picked together:
    /// laid flat beside their edges they would both take the square at that corner (#11903's
    /// geometry on the outline). The corner is slit on its diagonal as a hole's is, and no piece
    /// of the flat lies over another. A flange on one of those edges alone is as it was.
    #[test]
    fn flanges_on_both_edges_at_an_outlines_inside_corner_end_on_its_diagonal() {
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let outer = [v(0.0, 0.0), v(200.0, 0.0), v(200.0, 80.0), v(100.0, 80.0), v(100.0, 150.0), v(0.0, 150.0)];
        let (mut both, edges) = plate_with_edges(&outer, &[], &[v(150.0, 80.0), v(100.0, 115.0)]);
        flange_together(&mut both, &edges, 15.0).unwrap();
        both.build().unwrap();
        let (union, sum) = flat_overlap(&both);
        assert!((union - sum).abs() < 1e-6, "the flat's pieces overlap by {}", sum - union);
        // One edge: no slit (the corner, mirrored in the chart, is still the outline's), and its
        // flat, which nothing can overlap, reads as none by the same measure.
        let (mut one, edges) = plate_with_edges(&outer, &[], &[v(150.0, 80.0)]);
        flange_together(&mut one, &edges, 15.0).unwrap();
        assert_eq!(one.sheet.joints.len(), 1);
        assert!(one.sheet.panels[0].region.outer.segs.iter().any(|s| s.start().dist(v(100.0, -80.0)) <= 1e-9));
        one.build().unwrap();
        let (union, sum) = flat_overlap(&one);
        assert!((union - sum).abs() < 1e-6, "one flange's flat reads as overlapping by {}", sum - union);
    }

    // `SurfaceSheet::corner_join_sources` looks each flange panel's bend and each bend's source rim
    // up once (#28141). The scan as it was, which looked both up again for every rip, is kept here
    // as the reference: the corners must come out the same, in the same order, on built sheets and
    // on sheets bent out of shape.

    /// Picks on the top rims of the 150 x 100 mm sheet: the front, right and back rims.
    const TRAY: [Vec3; 3] = [Vec3::new(75.0, 0.0, 2.5), Vec3::new(150.0, 50.0, 2.5), Vec3::new(75.0, 100.0, 2.5)];
    /// The tray's three rims and the left one: four flanges, four closed corners.
    const BOX: [Vec3; 4] = [Vec3::new(75.0, 0.0, 2.5), Vec3::new(150.0, 50.0, 2.5), Vec3::new(75.0, 100.0, 2.5), Vec3::new(0.0, 50.0, 2.5)];

    /// `corner_join_sources` as it was before #28141.
    fn corner_join_sources_before(sheet: &SurfaceSheet, body: &ModelBody) -> Vec<[SheetEdgeName; 2]> {
        if sheet.unfolded || sheet.altered_by.is_some() {
            return Vec::new();
        }
        let mut corners = std::collections::BTreeMap::new();
        for joint in &sheet.sheet.joints {
            let JointKind::Rip(rip) = &joint.kind else { continue };
            if joint.a.panel == joint.b.panel
                || ![joint.a.panel, joint.b.panel]
                    .into_iter()
                    .all(|index| sheet.sheet.panels.get(index).is_some_and(|panel| panel.surface == Surface::Plane))
                || rip.turns.is_empty()
                || !rip.turns.iter().all(|turn| turn.is_finite() && turn.abs() > 1e-9 && turn.abs() < std::f64::consts::PI - 1e-9)
            {
                continue;
            }
            let bend = |panel: usize| {
                let name = &sheet.sheet.panels.get(panel)?.name;
                sheet.bend_joint_for_part(&SheetPart::Cap { panel: name.clone(), surface: true })
            };
            let (Some(first), Some(second)) = (bend(joint.a.panel), bend(joint.b.panel)) else { continue };
            let key = if first < second { [first, second] } else { [second, first] };
            let (Ok(first_source), Ok(second_source)) = (sheet.bend_source_edge(first, body), sheet.bend_source_edge(second, body)) else { continue };
            match corners.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Some([first_source, second_source]));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.insert(None);
                }
            }
        }
        corners.into_values().flatten().collect()
    }

    /// A 150 x 100 mm flat sheet on XY (2.5 mm thick) with one edge flange feature on the rims at
    /// `picks`: the folded sheet and its body.
    fn flanged(picks: &[Vec3]) -> (SurfaceSheet, ModelBody) {
        let mut doc = Document::new("corners");
        let mut sk = Sketch::new();
        let p = [Vec2::new(0.0, 0.0), Vec2::new(150.0, 0.0), Vec2::new(150.0, 100.0), Vec2::new(0.0, 100.0)].map(|q| sk.add_point(q, None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(FeatureKind::SheetBase { sketch: SketchId(sketch), profiles: ProfileSel::All, rule: None, flip: false }, None).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let names = crate::sheet::sheet_edge_names(&model.state(), picks);
        assert!(names.len() == picks.len() && names.iter().all(|name| name.contains('|')), "the model's names for the rims: {names:?}");
        let flange = FeatureKind::SheetFlange {
            edges: picks.iter().map(|pick| FlangeEdge::at(*pick)).collect(),
            height: "20 mm".into(),
            angle: "90 deg".into(),
            radius: None,
            position: "inside".into(),
            flip: false,
            body: None,
            corner_relief_shape: None,
            corner_relief: None,
            height_from: None,
            profile: None,
            bend_relief_shape: None,
            corners: Vec::new(),
            offset: None,
            start_setback: None,
            end_setback: None,
            start_extension: None,
            end_extension: None,
            k_factor: None,
            bend_allowance: None,
            open_picks: Vec::new(),
            setback_from: Vec::new(),
        };
        let id = doc.add_feature(flange, None).unwrap();
        doc.feature_mut(id).unwrap().edge_names = names;
        model.evaluate(&doc);
        assert_eq!(model.result(id).unwrap().error, None, "the flanges build");
        let state = model.state();
        let sheet =
            state.surface_sheets.iter().find(|sheet| (0..sheet.sheet.joints.len()).any(|joint| sheet.bend_feature(joint) == Some(id))).unwrap();
        let body = state.body(&sheet.body).unwrap().clone();
        (sheet.clone(), body)
    }

    /// The corners `scan` finds and the (source-edge calls, edge bend lookups) it made.
    fn counted(scan: impl FnOnce() -> Vec<[SheetEdgeName; 2]>) -> (Vec<[SheetEdgeName; 2]>, (usize, usize)) {
        corner_probe::take();
        let corners = scan();
        (corners, corner_probe::take())
    }

    /// Both scans on `sheet`: the same corners, in the same order, and no more lookups than before.
    /// The (before, after) counts.
    fn assert_same(sheet: &SurfaceSheet, body: &ModelBody, case: &str) -> ((usize, usize), (usize, usize)) {
        let (old, before) = counted(|| corner_join_sources_before(sheet, body));
        let (new, after) = counted(|| sheet.corner_join_sources(body));
        assert_eq!(new, old, "{case}");
        assert!(after.0 <= before.0 && after.1 <= before.1, "{case}: {before:?} -> {after:?}");
        (before, after)
    }

    fn rips(sheet: &SurfaceSheet) -> Vec<usize> {
        sheet.sheet.joints.iter().enumerate().filter(|(_, joint)| matches!(joint.kind, JointKind::Rip(_))).map(|(index, _)| index).collect()
    }

    fn set_turns(sheet: &mut SurfaceSheet, joint: usize, turns: Vec<f64>) {
        if let Some(JointKind::Rip(rip)) = sheet.sheet.joints.get_mut(joint).map(|joint| &mut joint.kind) {
            rip.turns = turns;
        }
    }

    /// Turns at and beside the limits a corner's turn must lie within, and numbers that are none.
    const ODD_TURNS: [f64; 12] = [
        0.0,
        1e-9,
        -1e-9,
        2e-9,
        std::f64::consts::FRAC_PI_2,
        -std::f64::consts::FRAC_PI_2,
        std::f64::consts::PI - 1e-9,
        std::f64::consts::PI,
        1e300,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];

    #[test]
    fn a_box_finds_its_four_corners_looking_each_flange_up_once() {
        let (sheet, body) = flanged(&BOX);
        let (old, before) = counted(|| corner_join_sources_before(&sheet, &body));
        let (new, after) = counted(|| sheet.corner_join_sources(&body));
        assert_eq!(new, old);
        assert_eq!(new.len(), 4, "a box has four closed corners: {new:?}");
        // Each flange meets two corners: the scan as it was looked each one's rim up twice.
        assert_eq!((before.0, after.0), (8, 4));
        assert!(after.1 > 0 && before.1 == 2 * after.1, "edge bend lookups {before:?} -> {after:?}");
    }

    #[test]
    fn a_tray_matches_the_scan_as_it_was() {
        let (sheet, body) = flanged(&TRAY);
        let (before, after) = assert_same(&sheet, &body, "tray");
        assert_eq!(sheet.corner_join_sources(&body).len(), 2, "a three-sided tray has two closed corners");
        // The middle flange meets both corners.
        assert_eq!((before.0, after.0), (4, 3));
    }

    #[test]
    fn odd_sheets_match_the_scan_as_it_was() {
        let (sheet, body) = flanged(&BOX);
        let corner_rips = rips(&sheet);
        assert_eq!(corner_rips.len(), 4);
        let first_rip = corner_rips[0];

        let mut unfolded = sheet.clone();
        unfolded.unfolded = true;
        assert_same(&unfolded, &body, "unfolded");
        assert!(unfolded.corner_join_sources(&body).is_empty());

        let mut altered = sheet.clone();
        altered.altered_by = Some("a later cut".into());
        assert_same(&altered, &body, "altered");

        let mut mismatched = sheet.clone();
        mismatched.parts.push(None);
        assert_same(&mismatched, &body, "parts not the body's faces");
        assert!(mismatched.corner_join_sources(&body).is_empty());

        // Every corner twice: each is ambiguous, none is offered.
        let mut doubled = sheet.clone();
        for &rip in &corner_rips {
            doubled.sheet.joints.push(sheet.sheet.joints[rip].clone());
        }
        assert_same(&doubled, &body, "doubled corners");
        assert!(doubled.corner_join_sources(&body).is_empty());

        for (index, turn) in ODD_TURNS.into_iter().enumerate() {
            let mut odd = sheet.clone();
            set_turns(&mut odd, first_rip, vec![turn, std::f64::consts::FRAC_PI_2]);
            assert_same(&odd, &body, &format!("turn {index}: {turn}"));
        }
        let mut no_turns = sheet.clone();
        set_turns(&mut no_turns, first_rip, Vec::new());
        assert_same(&no_turns, &body, "no turns");

        let mut same_panel = sheet.clone();
        same_panel.sheet.joints[first_rip].b.panel = same_panel.sheet.joints[first_rip].a.panel;
        assert_same(&same_panel, &body, "a rip from a panel to itself");

        for panel in [sheet.sheet.panels.len(), usize::MAX] {
            let mut missing = sheet.clone();
            missing.sheet.joints[first_rip].a.panel = panel;
            assert_same(&missing, &body, &format!("a rip to missing panel {panel}"));
        }

        let mut rolled = sheet.clone();
        let panel = rolled.sheet.joints[first_rip].b.panel;
        rolled.sheet.panels[panel].surface = Surface::Cylinder { radius: 5.0, material_inward: false };
        assert_same(&rolled, &body, "a rolled panel");

        // Two panels of one name: neither has a bend.
        let mut renamed = sheet.clone();
        let [a, b] = [renamed.sheet.joints[first_rip].a.panel, renamed.sheet.joints[first_rip].b.panel];
        renamed.sheet.panels[a].name = renamed.sheet.panels[b].name.clone();
        assert_same(&renamed, &body, "two panels of one name");

        // Two bends ending on one flange: it has no one bend.
        let mut two_bends = sheet.clone();
        let bend = two_bends.sheet.joints.iter().position(|joint| matches!(joint.kind, JointKind::Bend(_))).unwrap();
        two_bends.sheet.joints.push(two_bends.sheet.joints[bend].clone());
        assert_same(&two_bends, &body, "two bends on one flange");

        let mut reversed = sheet.clone();
        reversed.sheet.joints.reverse();
        assert_same(&reversed, &body, "joints reversed");

        let mut swapped = sheet.clone();
        for &rip in &corner_rips {
            let joint = &mut swapped.sheet.joints[rip];
            std::mem::swap(&mut joint.a, &mut joint.b);
        }
        assert_same(&swapped, &body, "rips from their other side");
    }

    /// SplitMix64: a fixed-seed generator, so a failing case can be found again.
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: usize) -> usize {
            usize::try_from(self.next_u64() % u64::try_from(n.max(1)).unwrap()).unwrap()
        }
    }

    /// One random change to `sheet`'s joints, panels or parts.
    fn mutate(sheet: &mut SurfaceSheet, rng: &mut Rng) {
        let joints = sheet.sheet.joints.len();
        let panels = sheet.sheet.panels.len();
        match rng.below(9) {
            0 if joints > 0 => {
                let joint = sheet.sheet.joints[rng.below(joints)].clone();
                sheet.sheet.joints.push(joint);
            }
            1 if joints > 0 => {
                sheet.sheet.joints.remove(rng.below(joints));
            }
            2 if joints > 0 => sheet.sheet.joints.swap(rng.below(joints), rng.below(joints)),
            3 => {
                let corner_rips = rips(sheet);
                if !corner_rips.is_empty() {
                    let rip = corner_rips[rng.below(corner_rips.len())];
                    let turns = (0..rng.below(3)).map(|_| ODD_TURNS[rng.below(ODD_TURNS.len())]).collect();
                    set_turns(sheet, rip, turns);
                }
            }
            4 if joints > 0 => {
                let panel = rng.below(panels + 2);
                let joint = &mut sheet.sheet.joints[rng.below(joints)];
                if rng.below(2) == 0 {
                    joint.a.panel = panel;
                } else {
                    joint.b.panel = panel;
                }
            }
            5 if panels > 0 => {
                let name = sheet.sheet.panels[rng.below(panels)].name.clone();
                sheet.sheet.panels[rng.below(panels)].name = name;
            }
            6 if panels > 0 => {
                let panel = &mut sheet.sheet.panels[rng.below(panels)];
                panel.surface =
                    if panel.surface == Surface::Plane { Surface::Cylinder { radius: 5.0, material_inward: true } } else { Surface::Plane };
            }
            7 if joints > 0 => {
                let joint = &mut sheet.sheet.joints[rng.below(joints)];
                std::mem::swap(&mut joint.a, &mut joint.b);
            }
            8 if rng.below(8) == 0 => sheet.parts.push(None),
            _ => {}
        }
    }

    #[test]
    fn random_sheets_match_the_scan_as_it_was() {
        let mut rng = Rng(0x2814_1281_4128_1412);
        for (scenario, picks) in [("tray", &TRAY[..]), ("box", &BOX[..])] {
            let (sheet, body) = flanged(picks);
            for case in 0..150 {
                let mut odd = sheet.clone();
                for _ in 0..=rng.below(4) {
                    mutate(&mut odd, &mut rng);
                }
                assert_same(&odd, &body, &format!("{scenario} case {case}"));
            }
        }
    }

    /// The lookups `corner_join_sources` makes on a tray and a box, before and after #28141, then its
    /// wall time per call on each: the scan as it was and as it is, alternated `RUNS` times. Run with
    /// `cargo test --profile profiling -p solidcraft-doc --lib sheet_surface_features::tests::bench_corner -- --ignored --nocapture`.
    #[test]
    #[ignore = "benchmark; run with --ignored --nocapture"]
    fn bench_corner_join_source_lookups() {
        const RUNS: usize = 5;
        const CALLS: u32 = 1000;
        let speedup = |before: usize, after: usize| before as f64 / after.max(1) as f64;
        println!("| Scenario | Before | After | Speedup |");
        println!("|---|---|---|---|");
        for (scenario, picks) in [("tray, 3 flanges", &TRAY[..]), ("box, 4 flanges", &BOX[..])] {
            let (sheet, body) = flanged(picks);
            let (old, before) = counted(|| corner_join_sources_before(&sheet, &body));
            let (new, after) = counted(|| sheet.corner_join_sources(&body));
            assert_eq!(new, old, "{scenario}");
            println!("| {scenario}: bend_source_edge calls | {} | {} | {:.2}x |", before.0, after.0, speedup(before.0, after.0));
            println!("| {scenario}: edge bend lookups | {} | {} | {:.2}x |", before.1, after.1, speedup(before.1, after.1));
        }
        // Wall time of one scan in µs, averaged over `CALLS` calls.
        let time = |scan: &dyn Fn() -> Vec<[SheetEdgeName; 2]>| {
            let start = std::time::Instant::now();
            let found: usize = (0..CALLS).map(|_| std::hint::black_box(scan()).len()).sum();
            let micros = start.elapsed().as_secs_f64() * 1e6 / f64::from(CALLS);
            assert!(found > 0, "the scan finds corners");
            micros
        };
        // (median, least, most) of the runs.
        let spread = |mut runs: Vec<f64>| {
            runs.sort_by(f64::total_cmp);
            (runs[RUNS / 2], runs[0], runs[RUNS - 1])
        };
        println!();
        println!("| Scenario, µs per call, median (range) of {RUNS} runs of {CALLS} calls | Before | After | Speedup |");
        println!("|---|---|---|---|");
        for (scenario, picks) in [("tray, 3 flanges", &TRAY[..]), ("box, 4 flanges", &BOX[..])] {
            let (sheet, body) = flanged(picks);
            let (mut before, mut after) = (Vec::new(), Vec::new());
            for _ in 0..RUNS {
                before.push(time(&|| corner_join_sources_before(&sheet, &body)));
                after.push(time(&|| sheet.corner_join_sources(&body)));
            }
            let (old, new) = (spread(before), spread(after));
            println!("| {scenario} | {:.2} ({:.2}–{:.2}) | {:.2} ({:.2}–{:.2}) | {:.2}x |", old.0, old.1, old.2, new.0, new.1, new.2, old.0 / new.0);
        }
    }

    #[test]
    fn to_line_matches_in_band_anchor_and_extends_base_to_panel_outline() {
        let region = Region2 {
            outer: Loop2::polygon(&[Vec2::new(0.0, -2.0), Vec2::new(10.0, -2.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0)]),
            holes: Vec::new(),
        };
        let tag = |edge| Some(vec![crate::sheet_surface::ConvertedEdge { edge, faces: [0, edge + 1] }]);
        let origins = RegionOrigins { outer: (0..4).map(tag).collect(), holes: Vec::new() };
        let anchor = Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X };
        let m = Vec2::new(0.5, 1.0);
        assert!(to_line(&region, origins.clone(), &anchor, 1.0, 0.0, 3.0, m, 0.0).unwrap().is_none());
        let moved = to_line(&region, origins.clone(), &anchor, 1.0, 0.0, 3.0, m, 2.0).unwrap().unwrap();
        assert!((moved.base - Vec2::new(2.0, -2.0)).len() <= 1e-12);
        assert!((moved.rise - 10.0 * 1.25_f64.sqrt()).abs() <= 1e-12);
        assert!((moved.base_ext - 2.0 * 1.25_f64.sqrt()).abs() <= 1e-12);
        assert_eq!(moved.collapsed_past, None);
        assert_eq!(moved.region.outer.segs[0].start(), moved.base);
        assert_eq!(moved.region.outer.segs[3].end(), moved.base);
        assert!((moved.region.outer.segs[3].start() - Vec2::new(8.0, 10.0)).len() <= 1e-12);
        assert_eq!(moved.origins.outer, vec![tag(0), tag(1), tag(2), None]);
    }

    #[test]
    fn to_line_collapses_zero_length_step_and_updates_origins() {
        let region = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(0.0, 0.0),
                Vec2::new(8.0, 0.0),
                Vec2::new(8.0, 6.0),
                Vec2::new(10.0, 6.0),
                Vec2::new(10.0, 10.0),
                Vec2::new(0.0, 10.0),
            ]),
            holes: Vec::new(),
        };
        let tag = |edge| Some(vec![crate::sheet_surface::ConvertedEdge { edge, faces: [0, edge + 1] }]);
        let origins = RegionOrigins { outer: (0..6).map(tag).collect(), holes: Vec::new() };
        let anchor = Anchor { panel: 0, origin: Vec2::ZERO, dir: Vec2::X };
        assert!(to_line(&region, origins.clone(), &anchor, 1.0, 10.0, 11.0, Vec2::Y, 0.0).unwrap().is_none());
        for at in [10.0, 10.0 - 1e-8] {
            let moved = to_line(&region, origins.clone(), &anchor, 1.0, 10.0, at, Vec2::Y, 0.0).unwrap().unwrap();
            assert_eq!(moved.collapsed_past, Some([Vec2::new(8.0, 6.0), Vec2::new(10.0, 6.0)]));
            assert_eq!(moved.region.outer.segs.len(), 5);
            assert_eq!(moved.origins.outer, vec![tag(0), None, tag(3), tag(4), tag(5)]);
            assert!(
                solidcraft_feature_sheet_metal::set_back_past_to_line_with_history(
                    &moved.region,
                    moved.base,
                    Vec2::Y,
                    moved.rise + moved.base_ext,
                    4.0 + moved.base_ext,
                    -Vec2::X,
                    1.0,
                    moved.collapsed_past,
                )
                .is_some(),
                "at = {at}: setback should find the snapped side"
            );
        }
    }

    #[test]
    fn a_flat_cut_across_curved_bend_end_keeps_bend_on_refold() {
        let rule = crate::ConvertRule {
            thickness: 5.0,
            k_factor: 0.44,
            bend_radius: 20.0,
            gap: 0.1,
            corner_relief: crate::sheet::ReliefShape::Notch,
            corner_relief_size: 0.0,
            relief_width: 0.0,
            relief_depth: 0.0,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let v = Vec2::new;
        let base = Loop2::polygon(&[v(0.0, 0.0), v(-720.0, 0.0), v(-720.0, 1290.3076), v(-420.0, 1290.3076)]).ccw();
        let (mut s, _) =
            crate::SurfaceSheet::base("Body1", "S5", &rule, cad_values::Plane::XY, Region2 { outer: base.clone(), holes: vec![] }, &[], 1).unwrap();
        s.add_flange(Vec3::new(-210.0, 645.1538, 5.0), 200.0, 89.3_f64.to_radians(), 20.0, "material_outside", HeightFrom::Outer, false).unwrap();
        let _folded = s.build().unwrap();
        assert_eq!(s.bend_infos().len(), 1);
        s.unfolded = true;
        let flat_body = s.build().unwrap();
        let flat_sheet = s.clone();
        let cut_loop = Loop2::polygon(&[
            v(-25.0, -2.0),
            v(14.1144, 4.5943),
            v(40.4511, 13.167),
            v(155.4013, 54.9992),
            v(600.0, 200.0),
            v(600.0, -200.0),
            v(-25.0, -200.0),
        ])
        .ccw();
        let tool =
            solidcraft_kernel::extrude_planar_regions(&cad_values::Plane::XY, &[Region2 { outer: cut_loop, holes: vec![] }], -25.0, 25.0).unwrap();
        let cut_body = solidcraft_kernel::boolean(&flat_body, &tool, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let (mut s, ..) = crate::sheet_surface_cuts::cut(&s, &flat_body, &cut_body, true, None, None).unwrap();
        let dev = s.develop().unwrap();
        let pieces = crate::sheet_surface::pieces(&dev, &[], &[], &mut crate::sheet::FlatWork::new()).unwrap().geometry;
        let panel_area: f64 = pieces.iter().filter(|(p, _)| matches!(p, crate::sheet_surface::Piece::Panel(_))).map(|(_, r)| r.area()).sum();
        let zone_area: f64 = pieces.iter().filter(|(p, _)| matches!(p, crate::sheet_surface::Piece::Zone(_))).map(|(_, r)| r.area()).sum();
        assert!(zone_area > 40_000.0, "bend zone must stay a Zone piece, not become a flat Tab: {zone_area}");
        s.unfolded = false;
        let refolded = s.build().unwrap();
        let bends = s.bend_infos();
        assert_eq!(bends.len(), 1, "refold must preserve the 89.3 deg R20 bend");
        assert!((bends[0].angle_deg - 89.3).abs() < 1e-9, "angle: {}", bends[0].angle_deg);
        assert!((bends[0].radius - 20.0).abs() < 1e-9, "radius: {}", bends[0].radius);
        assert_eq!(refolded.shell_count(), 1, "refolded sheet must be one closed shell");
        assert!(refolded.validity().is_empty(), "refolded sheet must be valid: {:?}", refolded.validity());
        let expected_vol = panel_area * 5.0 + zone_area * 5.0 * (22.5 / 22.2);
        let actual_vol = solidcraft_kernel::measure_mass(&refolded).unwrap().volume;
        assert!(((actual_vol - expected_vol) / expected_vol).abs() < 1e-5, "refolded volume {actual_vol} vs expected {expected_vol}");
        // Sweep the cut vertex across the full near-tangent band around `zone.far` (±1.5e-5 mm):
        // every perturbation that boolean_2d can snap must still preserve the bend and 1-shell solid.
        let [fa, fb] = dev.zones[0].far;
        let fu = (fb - fa).normalized().unwrap();
        let fn_perp_xy = Vec2::new(-fu.y, -fu.x);
        for shift in [-1.5e-5_f64, -9e-6, -5e-6, -1e-6, 0.0, 1e-6, 5e-6, 9e-6, 1.5e-5] {
            let v1 = v(14.114408441831184, 4.594302747849434) + fn_perp_xy * shift;
            let cut2 =
                Loop2::polygon(&[v(-25.0, -2.0), v1, v(40.4511, 13.167), v(155.4013, 54.9992), v(600.0, 200.0), v(600.0, -200.0), v(-25.0, -200.0)])
                    .ccw();
            let tool2 =
                solidcraft_kernel::extrude_planar_regions(&cad_values::Plane::XY, &[Region2 { outer: cut2, holes: vec![] }], -25.0, 25.0).unwrap();
            let cut_body2 = solidcraft_kernel::boolean(&flat_body, &tool2, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
            let (mut s2, ..) = crate::sheet_surface_cuts::cut(&flat_sheet, &flat_body, &cut_body2, true, None, None).unwrap();
            s2.unfolded = false;
            let refolded2 = s2.build().unwrap();
            assert_eq!(s2.bend_infos().len(), 1, "shift={shift:e}: bend lost");
            assert_eq!(refolded2.shell_count(), 1, "shift={shift:e}: shell count");
            assert!(refolded2.validity().is_empty(), "shift={shift:e}: validity {:?}", refolded2.validity());
        }
    }

    /// `along` keeps its pre-#35449 shortest-edge threshold (`1e-7` mm) separate from the `2e-5` mm
    /// off-line tolerance, so a zone piece touching a tangent line along a short edge between
    /// `1e-7` and `2e-5` mm still counts as running along the line.
    #[test]
    fn along_keeps_short_tangent_contact_separate_from_offline_tolerance() {
        let v = Vec2::new;
        let line = [v(0.0, 0.0), v(10.0, 0.0)];
        let make_region = |edge_len: f64, y_off: f64| {
            let outer = Loop2::polygon(&[v(1.0, y_off), v(1.0 + edge_len, y_off), v(1.0 + edge_len, 1.0), v(1.0, 1.0)]).ccw();
            Region2 { outer, holes: vec![] }
        };
        assert!(crate::sheet_surface::along(&make_region(1e-6, 0.0), line), "short 1e-6 mm contact on line must still match");
        assert!(!crate::sheet_surface::along(&make_region(5e-8, 0.0), line), "sub-1e-7 mm contact must stay rejected");
        assert!(crate::sheet_surface::along(&make_region(1.0, 1.5e-5), line), "endpoint nudged 1.5e-5 mm off line must match");
        assert!(!crate::sheet_surface::along(&make_region(1.0, 5e-5), line), "edge 5e-5 mm off line must not match");
    }

    /// #40695: an edge flange on a side ending at a small corner chamfer stays inside the sheet's
    /// end instead of extrapolating the chamfer past its far corner.
    #[test]
    fn flange_beside_small_chamfered_corner_stays_inside_sheet() {
        let v = Vec2::new;
        let run = |thickness: f64, chamfer: f64, position: &str| {
            let rule = crate::ConvertRule {
                thickness,
                k_factor: 0.44,
                bend_radius: thickness,
                gap: 0.5,
                corner_relief: crate::sheet::ReliefShape::Round,
                corner_relief_size: thickness,
                relief_width: thickness,
                relief_depth: thickness * 0.5,
                bend_relief: crate::sheet::BendReliefShape::Rectangular,
            };
            let outer = Loop2::polygon(&[v(0.0, 0.0), v(100.0, 0.0), v(100.0, 60.0 - chamfer), v(100.0 - chamfer, 60.0), v(0.0, 60.0)]).ccw();
            let (mut s, _) = crate::SurfaceSheet::base("S", "B", &rule, cad_values::Plane::XY, Region2 { outer, holes: vec![] }, &[], 1).unwrap();
            s.add_flange(Vec3::new(40.0, 60.0, thickness), 15.0, std::f64::consts::FRAC_PI_2, thickness, position, HeightFrom::Outer, false).unwrap();
            let body = s.build().unwrap();
            let mass = solidcraft_kernel::measure_mass(&body).unwrap();
            s.unfolded = true;
            let flat_body = s.build().unwrap();
            let flat_max_x = solidcraft_kernel::measure_mass(&flat_body).unwrap().bbox.max.x;
            (body, mass, flat_max_x)
        };

        // Issue #40695 table: thickness × chamfer combinations must all stay within x <= 100.
        for (t, chamfers) in [(1.0, &[0.5, 1.0][..]), (2.5, &[0.5, 1.0, 2.0, 4.0, 8.0, 15.0][..]), (4.0, &[0.5, 1.0, 2.0, 4.0][..])] {
            for &c in chamfers {
                let (body, mass, flat_max_x) = run(t, c, "inside");
                assert_eq!(body.shell_count(), 1, "t={t} c={c}: must stay one closed shell");
                assert!(body.validity().is_empty(), "t={t} c={c}: invalid {:?}", body.validity());
                assert!(mass.bbox.max.x <= 100.0 + 1e-6, "t={t} c={c}: sticks out to x = {} (vol = {})", mass.bbox.max.x, mass.volume);
                assert!(mass.bbox.min.x >= -1e-6, "t={t} c={c}: min x = {}", mass.bbox.min.x);
                assert!(flat_max_x <= 100.0 + 1e-6, "t={t} c={c}: flat pattern sticks out to x = {flat_max_x}");
            }
        }

        // Hand-derived exact volume for t = 2.5, R = 2.5, 100 x 60 sheet, 15 mm inside flange when
        // the corner chamfer (1 mm) lies wholly within the 5 mm bend setback:
        // flat base (100 * 55 * 2.5) + flat leg (100 * 10 * 2.5) + quarter-annulus
        // (100 * pi/4 * (5^2 - 2.5^2)) = 16250 + 468.75 * pi.
        let (_, mass, _) = run(2.5, 1.0, "inside");
        let expected_vol = 100.0 * 55.0 * 2.5 + 100.0 * 10.0 * 2.5 + 100.0 * std::f64::consts::FRAC_PI_4 * (25.0 - 6.25);
        assert!((mass.volume - expected_vol).abs() < 1e-3, "t=2.5 c=1 volume {} vs hand-derived {expected_vol}", mass.volume);

        // Middle bend position (by == 0, start = 2.5 > chamfer = 1.0) must also stay inside x <= 100.
        let (body, mass, flat_max_x) = run(2.5, 1.0, "middle");
        assert_eq!(body.shell_count(), 1);
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        assert!(mass.bbox.max.x <= 100.0 + 1e-6, "middle: sticks out to x = {}", mass.bbox.max.x);
        assert!(flat_max_x <= 100.0 + 1e-6, "middle: flat pattern sticks out to x = {flat_max_x}");

        // Both corners chamfered by 1 mm (t = 2.5): stays within [0, 100] with exact volume.
        let rule25 = crate::ConvertRule {
            thickness: 2.5,
            k_factor: 0.44,
            bend_radius: 2.5,
            gap: 0.5,
            corner_relief: crate::sheet::ReliefShape::Round,
            corner_relief_size: 2.5,
            relief_width: 2.5,
            relief_depth: 1.25,
            bend_relief: crate::sheet::BendReliefShape::Rectangular,
        };
        let both = Loop2::polygon(&[v(0.0, 0.0), v(100.0, 0.0), v(100.0, 59.0), v(99.0, 60.0), v(1.0, 60.0), v(0.0, 59.0)]).ccw();
        let (mut s_both, _) =
            crate::SurfaceSheet::base("S", "B", &rule25, cad_values::Plane::XY, Region2 { outer: both, holes: vec![] }, &[], 1).unwrap();
        s_both.add_flange(Vec3::new(50.0, 60.0, 2.5), 15.0, std::f64::consts::FRAC_PI_2, 2.5, "inside", HeightFrom::Outer, false).unwrap();
        let b_both = s_both.build().unwrap();
        let m_both = solidcraft_kernel::measure_mass(&b_both).unwrap();
        assert_eq!(b_both.shell_count(), 1);
        assert!(b_both.validity().is_empty(), "{:?}", b_both.validity());
        assert!(m_both.bbox.min.x >= -1e-6 && m_both.bbox.max.x <= 100.0 + 1e-6, "both ends: {:?}", m_both.bbox);
        assert!((m_both.volume - expected_vol).abs() < 1e-3, "both ends volume {} vs {expected_vol}", m_both.volume);

        // Large chamfer (c = 8 > start = 5): keeps the 45 deg slant on the flange and base
        // rather than filling it out to a square corner.
        let (_, m_large, _) = run(2.5, 8.0, "inside");
        assert!(m_large.volume < expected_vol - 100.0, "c=8 should stay slanted, got volume {}", m_large.volume);

        // Chamfered tab sticking 2 mm out of a 100 x 58 plate (tab x in [20, 40], 1 mm chamfer at
        // (40, 60)): the inward walk must stop at the horizontal plate step (x = 40), not jump to
        // x = 100.
        let tab = Loop2::polygon(&[
            v(0.0, 0.0),
            v(100.0, 0.0),
            v(100.0, 58.0),
            v(40.0, 58.0),
            v(40.0, 59.0),
            v(39.0, 60.0),
            v(20.0, 60.0),
            v(20.0, 58.0),
            v(0.0, 58.0),
        ])
        .ccw();
        let (mut s_tab, _) =
            crate::SurfaceSheet::base("S", "B", &rule25, cad_values::Plane::XY, Region2 { outer: tab, holes: vec![] }, &[], 1).unwrap();
        s_tab.add_flange(Vec3::new(30.0, 60.0, 2.5), 15.0, std::f64::consts::FRAC_PI_2, 2.5, "inside", HeightFrom::Outer, false).unwrap();
        let b_tab = s_tab.build().unwrap();
        let m_tab = solidcraft_kernel::measure_mass(&b_tab).unwrap();
        assert_eq!(b_tab.shell_count(), 1);
        assert!(b_tab.validity().is_empty(), "{:?}", b_tab.validity());
        assert!(m_tab.bbox.max.x <= 100.0 + 1e-6, "tab plate max x {}", m_tab.bbox.max.x);
        // The flange's own bend should stay 20 mm wide (x in [20, 40]), not jump to x = 100.
        let bends = s_tab.bend_infos();
        assert_eq!(bends.len(), 1);
        assert!((bends[0].length - 20.0).abs() < 1e-3, "tab bend length {} should stay 20 mm", bends[0].length);
    }
}

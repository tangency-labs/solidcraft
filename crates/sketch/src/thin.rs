//! Thin walls: the regions a wall of constant thickness covers along sketch curves (Thin
//! Extrude). Curves that meet end to end are walked as one chain, open or closed; the wall runs
//! `inside` to the left of each chain and `outside` to its right. A closed chain runs
//! counter-clockwise, so its inside is the area it encloses; an open chain runs so that it
//! bends to the left (its inside is the side it curls toward, as a U's inside), and a straight
//! one runs the way its first listed curve was drawn.
//!
//! A chain that no other curve meets is built from its own two sides. Each side is the chain's
//! segments moved over by the wall's thickness there, joined once at every joint: on the inner
//! side of a corner the two offsets are cut where they cross, on the outer side they are run on
//! to meet in a mitre (two short straight legs where curves cannot be run on closely enough,
//! one straight line past [`MITRE_LIMIT`]), and where the segments are tangent nothing is added.
//! A closed chain's sides are the region's outline and its hole; an open chain's sides are
//! joined by a square end at each end of the chain. So a slight kink between two curves leaves
//! one corner on each side of the wall and no small faces (#15246).
//!
//! A [`WallShape`] may round the free ends and the outer sides of the corners instead, each on
//! its own (#36496): an end is then the half circle over the square end's width, so the wall
//! reaches half its thickness further, and a corner's outer side is the arc about the corner as
//! far from it as the wall lies there. The inner side of a corner stays cut where the offsets
//! cross. A closed chain has no free ends.
//!
//! That outline is used only when it is clean: no part of it crosses or nearly touches another
//! part, it runs the right way round, it keeps the wall's thickness from the chain, and it
//! stays clear of every other chain's wall. Every other chain (walls that cross or meet, a
//! honeycomb, a ring and a cross, a wall thick enough to fold onto itself or to swallow an arc)
//! is built as before, as a union: a band along every segment and, where segments meet at a
//! corner, a mitred piece that closes the outer side of the corner. A band is squared off at
//! its ends, except where it meets one other segment at an angle: there it ends on the line
//! from the vertex to where the two walls' inner sides cross, so the inner side is mitred too.
//! The bands' outlines (offsets and end lines) and the mitres are laid out as sketch curves,
//! the sketch's profile detection splits them where they cross, and the faces inside the wall
//! are merged into regions. Walls that cross or meet come out as one region where they touch.

use cad_geom::det::DetMath;
use cad_geom::loop_corner::{arc_holds, arc_started_at, curve_ends_at, semicircle, side_round};
use cad_geom::plate_layout::{seg_closest_along, seg_distance};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, ArcMap, regions_apart};
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::model::{CurveKind, Result, Sketch, SketchError};
use crate::profiles::{find_profiles, merge_regions};
use crate::shape::{Shape, intersections};

/// Most curve segments one wall is built along.
pub const MAX_THIN_SEGMENTS: usize = 2_000;
/// End points closer than this are one vertex of the curves (mm).
const MERGE_TOL: f64 = 1e-6;
/// A mitre longer than this many wall thicknesses is cut off square (a bevel).
const MITRE_LIMIT: f64 = 4.0;
/// The line a band ends on at a corner is drawn at most this many wall thicknesses long.
const MAX_CORNER_CUT: f64 = 64.0;
/// Free-form offsets are approximated by cubics within this distance (mm).
const FIT_TOL: f64 = 1e-4;
/// Most cubic pieces the offset of one free-form segment is approximated with.
const MAX_FIT_PIECES: usize = 256;
/// Parts of a wall's outline closer than this (mm), and separate walls closer than this, are
/// not built from a chain's own sides: the union builds them.
const CLEAR_GAP: f64 = 1e-3;
/// Parts of an outline closer than this along it (mm) are neighbours: they may come close to
/// each other, but not cross.
const CLEAR_SKIP: f64 = 1e-2;
/// Most chord pairs the checks of one outline compare before they give up.
const MAX_CHECK_WORK: usize = 4_000_000;
/// Chords for finding where two pieces of an outline cross lie this close to them (mm).
const CROSS_TOL: f64 = 1e-5;

/// How a thin wall ends where nothing meets it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallEnds {
    /// Cut square to the curve at its end point.
    #[default]
    Square,
    /// A half circle over the wall's thickness, past the end point.
    Round,
}

impl WallEnds {
    pub fn is_square(&self) -> bool {
        *self == WallEnds::Square
    }

    pub fn parse(s: &str) -> Option<WallEnds> {
        match s.trim().to_ascii_lowercase().as_str() {
            "square" => Some(WallEnds::Square),
            "round" => Some(WallEnds::Round),
            _ => None,
        }
    }
}

/// How a thin wall turns the outer side of a corner between its curves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallCorners {
    /// Run on to a point (a bevel past [`MITRE_LIMIT`]).
    #[default]
    Mitre,
    /// An arc about the corner.
    Round,
}

impl WallCorners {
    pub fn is_mitre(&self) -> bool {
        *self == WallCorners::Mitre
    }

    pub fn parse(s: &str) -> Option<WallCorners> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mitre" | "miter" => Some(WallCorners::Mitre),
            "round" => Some(WallCorners::Round),
            _ => None,
        }
    }
}

/// The section of a thin wall across its curves and what it does at their ends and corners.
/// Nothing in it, or in [`thin_wall_profile`], says what the profile is then used for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallShape {
    /// The thickness to the left of the curves, as the module docs run them.
    pub inside: f64,
    /// The thickness to their right.
    pub outside: f64,
    pub ends: WallEnds,
    pub corners: WallCorners,
}

impl WallShape {
    /// The wall with square ends and mitred corners.
    fn square(inside: f64, outside: f64) -> WallShape {
        WallShape { inside, outside, ends: WallEnds::Square, corners: WallCorners::Mitre }
    }
}

/// An arc that rounds an end or a corner of a thin wall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WallRound {
    pub arc: Seg2,
    /// The end point of the curves it stands at.
    pub at: Vec2,
    /// Whether it is a free end's, not a corner's.
    pub end: bool,
}

impl WallRound {
    /// The ends of the wall's `curves` it stands at, in their order: the curve's index, and `false`
    /// for its start, `true` for its end. `curves` as [`thin_wall_profile`] takes them. None at the
    /// corner of an area whose curves cross there.
    pub fn curve_ends(&self, curves: &[Vec<Seg2>]) -> Vec<(usize, bool)> {
        curve_ends_at(curves, self.at, MERGE_TOL)
    }
}

/// A thin wall's profile in its sketch.
#[derive(Clone, Debug, Default)]
pub struct WallProfile {
    /// The regions the wall covers, each with whether it is one closed chain's wall
    /// ([`thin_wall_regions_closed`]).
    pub regions: Vec<(Region2, bool)>,
    /// The arcs its ends and corners were rounded with, some of which other walls may cover.
    pub rounds: Vec<WallRound>,
}

impl WallProfile {
    /// The round that `segment` of one of the regions is, or is a part of.
    pub fn round_of(&self, segment: &Seg2) -> Option<&WallRound> {
        self.rounds.iter().find(|round| arc_holds(&round.arc, segment, MERGE_TOL))
    }
}

/// Each segment of a thin wall's `region` (outline, then holes), for a free-form one with the
/// curve of `curves` it is an offset of and the side, true for the left of the curve as drawn: a
/// piece whose middle lies `left` or `right` from exactly one curve, within 1 µm (the offsets
/// are fitted within 0.1 µm, [`thin_wall_regions`]; which side is `left` depends on the way the
/// wall walks its chain, so either distance counts). Lines and arcs, and a piece near two curves
/// alike, have none. The pieces of one curve's offset on one side can then be
/// swept as one wall (Rib along the sketch normal, thin Extrude).
pub fn offset_owners(curves: &[Vec<Seg2>], region: &Region2, left: f64, right: f64) -> Vec<(Seg2, Option<(usize, bool)>)> {
    let close = 1e-3_f64.max(left.max(right) * 1e-6);
    let owner = |s: &Seg2| -> Option<(usize, bool)> {
        if matches!(s, Seg2::Line { .. } | Seg2::Arc { .. }) {
            return None;
        }
        let m = s.point_at(0.5);
        let mut found = None;
        for (k, pieces) in curves.iter().enumerate() {
            let near = pieces
                .iter()
                .map(|p| {
                    let u = p.closest_param(m);
                    (p.point_at(u).dist(m), p, u)
                })
                .min_by(|x, y| x.0.total_cmp(&y.0));
            let Some((d, p, u)) = near else { continue };
            if (d - left).abs() <= close || (d - right).abs() <= close {
                if found.is_some() {
                    return None;
                }
                found = Some((k, p.derivative(u).cross(m - p.point_at(u)) > 0.0));
            }
        }
        found
    };
    region.outer.segs.iter().chain(region.holes.iter().flat_map(|h| h.segs.iter())).map(|s| (*s, owner(s))).collect()
}

/// [`offset_owners`] of a wall that keeps its chain's direction ([`thin_wall_regions_along`]):
/// where the wall has no thickness on one side, a piece on its curve is that side's, as rounding
/// alone would put it on either.
pub fn offset_owners_along(curves: &[Vec<Seg2>], region: &Region2, left: f64, right: f64) -> Vec<(Seg2, Option<(usize, bool)>)> {
    let on_curve = |s: &Seg2, k: usize| {
        let m = s.point_at(0.5);
        curves.get(k).is_some_and(|pieces| pieces.iter().any(|p| p.point_at(p.closest_param(m)).dist(m) < 0.5 * left.max(right)))
    };
    let mut owners = offset_owners(curves, region, left, right);
    for (s, owner) in &mut owners {
        if let Some((k, on_left)) = owner
            && on_curve(s, *k)
        {
            *on_left = left < right;
        }
    }
    owners
}

fn bad(message: impl Into<String>) -> SketchError {
    SketchError::Invalid(message.into())
}

/// The regions of a wall `inside` thick to the left of the curves and `outside` to their
/// right (see the module docs for which way the curves run). `curves` holds each selected
/// curve's exact segments in its drawn direction, in the order the curves were listed.
pub fn thin_wall_regions(curves: &[Vec<Seg2>], inside: f64, outside: f64) -> Result<Vec<Region2>> {
    Ok(thin_wall_regions_closed(curves, inside, outside)?.into_iter().map(|(region, _)| region).collect())
}

/// [`thin_wall_regions`], but every chain keeps the direction of the first listed of its curves
/// instead of turning so that it bends to the left: the wall is `left` thick to the left of that
/// direction and `right` thick to its right, whichever way the curves bend (Rib and Web's
/// thickness side). List a chain's curves each in the direction the chain runs.
pub fn thin_wall_regions_along(curves: &[Vec<Seg2>], left: f64, right: f64) -> Result<Vec<Region2>> {
    let wall = wall_profile(curves, &WallShape::square(left, right), FIT_TOL, true)?;
    Ok(wall.regions.into_iter().map(|(region, _)| region).collect())
}

/// [`thin_wall_regions`], each region with whether it is the wall of one closed chain that no
/// other curve meets, built from its own two sides: its outline is then the chain's outer side
/// and its one hole the chain's inner side, whole. False for an open chain's wall and for every
/// region the union builds. A tapered Thin Extrude leans both sides of such a wall the same way.
pub fn thin_wall_regions_closed(curves: &[Vec<Seg2>], inside: f64, outside: f64) -> Result<Vec<(Region2, bool)>> {
    Ok(thin_wall_profile(curves, &WallShape::square(inside, outside))?.regions)
}

/// The profile of a wall of `shape` along `curves`, given as [`thin_wall_regions`] takes them.
pub fn thin_wall_profile(curves: &[Vec<Seg2>], shape: &WallShape) -> Result<WallProfile> {
    wall_profile(curves, shape, FIT_TOL, false)
}

/// [`thin_wall_regions`] whose sides run on along their own lines and circles at an outer corner
/// that an arc ends in, instead of along its tangent there: what a closed outline moved to that
/// side is, with no short line added at the corner (a D stays an arc and a line).
pub(crate) fn wall_regions_run_on(curves: &[Vec<Seg2>], inside: f64, outside: f64) -> Result<Vec<Region2>> {
    let wall = wall_profile(curves, &WallShape::square(inside, outside), f64::INFINITY, false)?;
    Ok(wall.regions.into_iter().map(|(region, _)| region).collect())
}

/// The wall's profile as [`thin_wall_profile`] gives it. `stray` is how far from the mitre point
/// (where the tangents meet) two sides may be run on to where they cross themselves.
/// `along`: its chains keep their direction ([`thin_wall_regions_along`]).
fn wall_profile(curves: &[Vec<Seg2>], shape: &WallShape, stray: f64, along: bool) -> Result<WallProfile> {
    let &WallShape { inside, outside, .. } = shape;
    if !(inside.is_finite() && outside.is_finite()) || inside < 0.0 || outside < 0.0 {
        return Err(bad("the wall thickness must be a positive length"));
    }
    if inside + outside <= 1e-6 {
        return Err(bad("the wall thickness must be positive"));
    }
    if inside.max(outside) > crate::MAX_COORD {
        return Err(bad("the wall thickness is too large"));
    }
    // Every segment with the index of the curve it belongs to.
    let mut segs: Vec<(usize, Seg2)> = Vec::new();
    for (k, curve) in curves.iter().enumerate() {
        for s in curve {
            if !seg_is_finite(s) {
                return Err(bad("a wall curve is not finite"));
            }
            if s.length() > 1e-9 {
                segs.push((k, *s));
            }
            if segs.len() > MAX_THIN_SEGMENTS {
                return Err(SketchError::TooLarge);
            }
        }
    }
    if segs.is_empty() {
        return Err(bad("a thin wall needs at least one curve"));
    }
    let chains = chains(&segs, along)?;
    // Every segment's offsets, both sides: a wall thicker than a free-form curve bends is
    // refused here, whichever way its chain is then built.
    let mut offsets: Vec<[Vec<Vec<Seg2>>; 2]> = Vec::with_capacity(chains.len());
    for chain in &chains {
        let (mut left, mut right) = (Vec::with_capacity(chain.segs.len()), Vec::with_capacity(chain.segs.len()));
        for s in &chain.segs {
            left.push(offset_seg(s, inside)?);
            right.push(offset_seg(s, -outside)?);
        }
        offsets.push([left, right]);
    }
    // Each chain's wall from its own two sides where that gives a clean outline.
    let (mut direct, chain_rounds): (Vec<Option<Region2>>, Vec<Vec<WallRound>>) = chains
        .iter()
        .zip(&offsets)
        .map(|(chain, [left, right])| {
            chain_wall(chain, [left, right], shape, stray).map_or((None, Vec::new()), |(region, rounds)| (Some(region), rounds))
        })
        .unzip();
    keep_walls_apart(&chains, &mut direct, inside.max(outside));
    // The regions in the order the union alone gives them (see [`union_wall`]): by the first
    // chain on each one's outline, in the order the chains were walked. A chain built from its
    // own sides is one region; the union says which chain each of its regions stands at.
    let rest: Vec<(usize, &Chain)> = chains.iter().enumerate().zip(&direct).filter(|(_, d)| d.is_none()).map(|(c, _)| c).collect();
    // A chain's own wall is a closed chain's when the chain is closed and stands alone.
    let closed = |k: usize, region: &Region2| chains.get(k).is_some_and(|c| c.closed && c.alone) && region.holes.len() == 1;
    let mut rounds: Vec<WallRound> = direct.iter().zip(chain_rounds).filter(|(region, _)| region.is_some()).flat_map(|(_, rounds)| rounds).collect();
    let mut regions: Vec<(usize, Region2, bool)> = direct
        .into_iter()
        .enumerate()
        .filter_map(|(k, d)| {
            let region = d?;
            let closed = closed(k, &region);
            Some((k, region, closed))
        })
        .collect();
    if !rest.is_empty() {
        let alone = regions.is_empty();
        let (built, joined) = union_wall(&rest, shape, stray, !alone)?;
        rounds.extend(joined);
        if alone {
            return Ok(WallProfile { regions: built.into_iter().map(|(_, region)| (region, false)).collect(), rounds });
        }
        // The union's regions keep their own order.
        let mut after = 0;
        regions.extend(built.into_iter().map(|(first, region)| {
            after = after.max(first);
            (after, region, false)
        }));
        // No two share a chain (a stable sort): the union's chains are not built directly.
        regions.sort_by_key(|(first, _, _)| *first);
    }
    Ok(WallProfile { regions: regions.into_iter().map(|(_, region, closed)| (region, closed)).collect(), rounds })
}

/// A thin wall with the space it goes round, for closing that space at an end of an extrude.
#[derive(Clone, Debug, PartialEq)]
pub struct ClosableWall {
    /// The wall's outline with that space filled in: what a plate across an end covers.
    pub filled: Region2,
    /// The space itself, one region for each room of it, without the walls that stand in it.
    /// Empty for a wall that goes round nothing (an open chain's).
    pub rooms: Vec<Region2>,
}

/// The walls of `regions` (a thin wall's, [`thin_wall_regions`]) as closed boxes: each region
/// with holes is a wall round the space of its holes. A region that stands in that space is part
/// of the same box, and what it goes round itself stays open, as the hole of a ring-shaped area
/// does; a wall in there again starts a box of its own.
pub fn closable_walls(regions: &[Region2]) -> Vec<ClosableWall> {
    let rooms: Vec<Vec<Region2>> = regions.iter().map(|r| r.holes.iter().map(|h| Region2 { outer: h.ccw(), holes: Vec::new() }).collect()).collect();
    let prepared: Vec<Vec<_>> = rooms.iter().map(|rooms| rooms.iter().map(|room| room.prepared()).collect()).collect();
    // For each region, the rooms of the others it stands in: (the other, its room).
    let within: Vec<Vec<(usize, usize)>> = regions
        .iter()
        .enumerate()
        .map(|(k, r)| {
            let at = r.interior_point();
            let others = prepared.iter().enumerate().filter(|(q, _)| *q != k);
            others.filter_map(|(q, rooms)| rooms.iter().position(|room| room.contains(at)).map(|room| (q, room))).collect()
        })
        .collect();
    regions
        .iter()
        .enumerate()
        .zip(&rooms)
        .filter(|((k, _), _)| within.get(*k).is_some_and(|w| w.len() % 2 == 0))
        .map(|((k, r), rooms)| {
            let depth = within.get(k).map_or(0, Vec::len);
            let mut filled = Region2 { outer: r.outer.clone(), holes: Vec::new() };
            let mut rooms = rooms.clone();
            for (inner, stands) in regions.iter().zip(&within) {
                // One room deeper than this wall, and in one of its rooms: directly inside it.
                if stands.len() != depth + 1 {
                    continue;
                }
                if let Some(room) = stands.iter().find(|(q, _)| *q == k).and_then(|(_, room)| rooms.get_mut(*room)) {
                    room.holes.push(inner.outer.reversed());
                    filled.holes.extend(inner.holes.iter().cloned());
                }
            }
            ClosableWall { filled, rooms }
        })
        .collect()
}

/// The wall as the union alone builds it, no chain from its own sides: what the order of
/// [`thin_wall_regions`]' regions is tested against.
#[cfg(test)]
pub(crate) fn union_only_regions(curves: &[Vec<Seg2>], inside: f64, outside: f64) -> Result<Vec<Region2>> {
    let segs: Vec<(usize, Seg2)> = curves.iter().enumerate().flat_map(|(k, curve)| curve.iter().map(move |s| (k, *s))).collect();
    let chains = chains(&segs, false)?;
    let all: Vec<(usize, &Chain)> = chains.iter().enumerate().collect();
    Ok(union_wall(&all, &WallShape::square(inside, outside), FIT_TOL, false)?.0.into_iter().map(|(_, region)| region).collect())
}

/// The wall along `chains` as the union of a band along every segment and a mitred piece at
/// every corner (see the module docs): for chains whose walls meet, cross, or fold onto
/// themselves. Each chain comes with its place among all the wall's chains, and (when `placed`)
/// each region with the place of the chain that decides where it stands among the regions. Then
/// the arcs the ends and corners were rounded with.
///
/// The regions' order is the one the profile search and the merge give. The faces come in the
/// order of the first outline curve around each (the outlines are laid out chain by chain and
/// segment by segment, the corner cuts and mitres after them), and each merged region where
/// the first face with a side on its outline is. So a region comes before another when a
/// chain on its outline was walked before every chain on the other's.
///
/// `stray` as for [`wall_profile`]: with no limit to it, an outer corner that an arc ends in is
/// filled up to where the two sides meet ([`run_on_corner`]), as a chain's own sides have it.
fn union_wall(chains: &[(usize, &Chain)], shape: &WallShape, stray: f64, placed: bool) -> Result<(Vec<(usize, Region2)>, Vec<WallRound>)> {
    let &WallShape { inside, outside, .. } = shape;
    let (mut bands, mut boundary) = (Vec::new(), Vec::new());
    // The chain each outline segment was laid out for.
    let mut owners: Vec<usize> = Vec::new();
    // Each vertex's segment ends: (vertex, end point, direction away from it, thickness to the
    // left of that direction, to its right, the band's index, whether it is the band's start).
    let mut ends: Vec<(usize, Vec2, Vec2, f64, f64, usize, bool)> = Vec::new();
    for &(place, chain) in chains {
        for (k, s) in chain.segs.iter().enumerate() {
            let (start_v, end_v) = chain.vertices.get(k).copied().ok_or_else(|| bad("wall chain"))?;
            for side in [inside, -outside] {
                boundary.extend(offset_seg(s, side)?);
            }
            for (p, n) in [(s.start(), s.start_tangent().perp()), (s.end(), s.end_tangent().perp())] {
                boundary.push(Seg2::Line { a: p + n * inside, b: p - n * outside });
            }
            owners.resize(boundary.len(), place);
            ends.push((start_v, s.start(), s.start_tangent(), inside, outside, bands.len(), true));
            ends.push((end_v, s.end(), -s.end_tangent(), outside, inside, bands.len(), false));
            bands.push(Band { seg: *s, left: inside, right: outside, cuts: Vec::new() });
        }
    }
    // Where exactly two segments meet at an angle, their bands overlap on the inner side of the
    // corner, and at a corner sharper than a right angle a band's square end reaches past the
    // other segment, out of the wall. Each band there ends instead on the line from the vertex
    // to where the two walls' inner sides cross (the corner's bisector between lines), so the
    // two meet in a mitre.
    ends.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.angle().total_cmp(&b.2.angle())));
    for group in ends.chunk_by(|a, b| a.0 == b.0) {
        let [a, b] = group else { continue };
        let (Some(ea), Some(eb)) = (a.2.normalized(), b.2.normalized()) else { continue };
        let gap = (eb.angle() - ea.angle()).rem_euclid(TAU);
        if (gap - PI).abs() <= 1e-7 {
            continue;
        }
        // The inner side is the narrower angle between the two directions; `first` turns
        // counter-clockwise into it, `second` clockwise.
        let (first, second, efirst, esecond) = if gap < PI { (a, b, ea, eb) } else { (b, a, eb, ea) };
        let thickness = first.3;
        if thickness <= 1e-12 {
            continue;
        }
        let (Some(fb), Some(sb)) = (bands.get(first.5), bands.get(second.5)) else { continue };
        let vertex = first.1;
        let Some(bisector) = (efirst + esecond).normalized() else { continue };
        let half = 0.5 * (if gap < PI { gap } else { TAU - gap });
        let along_bisector = vertex + bisector * (thickness / half.det_sin().max(1e-9));
        // The walls' inner sides: left of `first`'s direction, right of `second`'s.
        let inner = |band: &Band, at_start: bool, left_of_direction: bool| -> Option<Shape> {
            let to_left_of_seg = at_start == left_of_direction;
            let d = if to_left_of_seg { thickness } else { -thickness };
            offset_shape(&band.seg, d)
        };
        let crossing = match (inner(fb, first.6, true), inner(sb, second.6, false)) {
            (Some(x), Some(y)) => intersections(&x, &y)
                .into_iter()
                .filter(|p| (*p - vertex).dot(bisector) > 0.0 && p.dist(vertex) <= 2.0 * along_bisector.dist(vertex) + thickness)
                .min_by(|p, q| p.dist(vertex).total_cmp(&q.dist(vertex))),
            _ => None,
        };
        let corner = crossing.unwrap_or(along_bisector);
        let Some(dir) = (corner - vertex).normalized() else { continue };
        let corner = vertex + dir * corner.dist(vertex).min(MAX_CORNER_CUT * thickness);
        for (end, e) in [(first, efirst), (second, esecond)] {
            if let Some(band) = bands.get_mut(end.5) {
                band.cuts.push((vertex, dir, dir.cross(e).signum(), corner.dist(vertex)));
            }
        }
        boundary.push(Seg2::Line { a: vertex, b: corner });
    }
    // Close the outer side of every corner with a mitre (or a bevel where the mitre would run
    // far out) or a round: between two neighbouring segment ends around a vertex whose walls
    // leave a gap of more than half a turn. And put a half circle on every free end that is round.
    let mut fills: Vec<Loop2> = Vec::new();
    let mut rounds: Vec<WallRound> = Vec::new();
    ends.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.angle().total_cmp(&b.2.angle())));
    for group in ends.chunk_by(|a, b| a.0 == b.0) {
        if let [end] = group {
            let (from, to) = (end.1 + end.2.perp() * end.3, end.1 - end.2.perp() * end.4);
            let others = || bands.iter().enumerate().filter(|(k, _)| *k != end.5).map(|(_, band)| band);
            // An end on another of the wall's curves, as the stem of a T has it, is no free end: a
            // round there would reach out of the far side of a wall that lies beside its curve.
            let stays_straight = || {
                others().find(|band| seg_distance(&band.seg, end.1) <= MERGE_TOL).is_some_and(|band| {
                    // But where a corner of the straight end hangs short of that wall, above an arc that
                    // bends away or a line met at a slant, only the round joins the two.
                    let hangs =
                        |corner: Vec2| seg_closest_along(&band.seg, corner, end.2) < -MERGE_TOL && !others().any(|other| other.contains(corner));
                    ![from, to].into_iter().any(hangs)
                })
            };
            if shape.ends == WallEnds::Round && !stays_straight() {
                let arc = semicircle(from, to);
                boundary.push(arc);
                rounds.push(WallRound { arc, at: end.1, end: true });
                fills.push(Loop2 { segs: vec![arc, Seg2::Line { a: to, b: from }] });
            }
            continue;
        }
        for (i, a) in group.iter().enumerate() {
            let Some(b) = group.get((i + 1) % group.len()) else { continue };
            let gap = (b.2.angle() - a.2.angle()).rem_euclid(TAU);
            if gap <= PI + 1e-7 {
                continue;
            }
            let (vertex, ui, uj) = (a.1, a.2, b.2);
            let (ti, tj) = (a.3, b.4);
            if ti.max(tj) <= 0.0 {
                continue;
            }
            let pi = vertex + ui.perp() * ti;
            let pj = b.1 - uj.perp() * tj;
            if shape.corners == WallCorners::Round
                && let Some(round) = corner_round(vertex, -ui, b.1, uj, [ti, tj], pi, pj)
            {
                boundary.extend(&round);
                rounds.extend(round.iter().filter(|s| matches!(s, Seg2::Arc { .. })).map(|arc| WallRound { arc: *arc, at: vertex, end: false }));
                let spokes = [Seg2::Line { a: vertex, b: pi }, Seg2::Line { a: pj, b: vertex }].map(|s| (s.length() > 1e-9).then_some(s));
                let [out, back] = spokes;
                fills.push(Loop2 { segs: out.into_iter().chain(round).chain(back).collect() });
                continue;
            }
            let den = ui.cross(uj);
            let mitre = (den.abs() > 1e-9)
                .then(|| {
                    let s = (pj - pi).cross(uj) / den;
                    let r = (pj - pi).cross(ui) / den;
                    let m = pi + ui * s;
                    (s <= 1e-12 && r <= 1e-12 && m.dist(vertex) <= MITRE_LIMIT * ti.max(tj)).then_some(m)
                })
                .flatten();
            // Pinned by `a_corner_runs_on_where_a_mouth_elsewhere_closes`: with the mitre here too, a
            // corner far from what needs the union took a tangent leg and material past the arc.
            let run_on = mitre.filter(|_| stray.is_infinite()).zip(bands.get(a.5).zip(bands.get(b.5)));
            if let Some([tail, head]) = run_on.and_then(|(m, (ba, bb))| run_on_corner((&ba.seg, a.6, ti), (&bb.seg, b.6, tj), m)) {
                let segs = vec![Seg2::Line { a: vertex, b: pi }, tail, head, Seg2::Line { a: pj, b: vertex }];
                fills.push(Loop2 { segs });
                boundary.extend([tail, head]);
                continue;
            }
            let pts = match mitre {
                Some(m) => vec![vertex, pi, m, pj],
                None => vec![vertex, pi, pj],
            };
            let fill = Loop2::polygon(&pts);
            if fill.signed_area().abs() < 1e-10 {
                continue;
            }
            for w in pts.windows(2).skip(1) {
                boundary.push(Seg2::Line { a: w[0], b: w[1] });
            }
            fills.push(fill);
        }
    }
    let inside_wall = |q: Vec2| bands.iter().any(|b| b.contains(q)) || fills.iter().any(|f| f.contains(q));
    // Lay the outlines out as a sketch, read its regions, and keep the ones in the wall.
    let (sketch, laid) = outline_sketch(&boundary)?;
    // Each face in the wall with the chain of the first outline curve around it (a face with
    // only cuts and mitres around it, if there is one, counts as after every chain).
    let after_all = chains.iter().map(|(place, _)| place + 1).max().unwrap_or(0);
    let index: BTreeMap<&str, usize> = sketch.curves.iter().enumerate().map(|(k, c)| (c.id.as_str(), k)).collect();
    let place_of = |ids: &[String]| -> usize {
        let first = ids.iter().filter_map(|id| index.get(id.as_str())).min();
        first.and_then(|k| laid.get(*k)).and_then(|at| owners.get(*at)).copied().unwrap_or(after_all)
    };
    let kept: Vec<(usize, Region2)> =
        find_profiles(&sketch).into_iter().map(|p| (place_of(&p.outer_curves), p.region)).filter(|(_, r)| inside_wall(r.interior_point())).collect();
    if kept.is_empty() {
        return Err(bad("the wall has no area"));
    }
    let faces: Vec<Region2> = kept.iter().map(|(_, r)| r.clone()).collect();
    let merged = merge_regions(&faces);
    if !placed || chains.len() < 2 {
        let place = chains.first().map_or(0, |(place, _)| *place);
        return Ok((merged.into_iter().map(|region| (place, region)).collect(), rounds));
    }
    // The merge walks the faces' sides in order and starts a region at the first one left on
    // its outline, so a region stands where the first face with a side on its outline does.
    let mut places: Vec<Option<usize>> = vec![None; merged.len()];
    let outlines: Vec<Vec<(&Seg2, Aabb2)>> =
        merged.iter().map(|r| r.outer.segs.iter().map(|s| (s, s.bounds().inflated(MERGE_TOL))).collect()).collect();
    let on = |outline: &[(&Seg2, Aabb2)], p: Vec2| {
        outline.iter().any(|(s, bounds)| bounds.contains(p) && s.point_at(s.closest_param(p)).dist(p) <= MERGE_TOL)
    };
    let mut left = merged.len();
    for (place, face) in &kept {
        if left == 0 {
            break;
        }
        for (outline, found) in outlines.iter().zip(&mut places).filter(|(_, found)| found.is_none()) {
            if face.outer.segs.iter().any(|s| on(outline, s.mid())) {
                *found = Some(*place);
                left -= 1;
                break;
            }
        }
    }
    Ok((merged.into_iter().zip(places).map(|(region, place)| (place.unwrap_or(after_all), region)).collect(), rounds))
}

/// The pieces that round the outer side of a corner, from `from` to `to`, where the wall coming
/// in to `p` along `tin` ends and the one leaving `q` along `tout` starts, each `reach` to the right
/// of its curve (to the left where negative): the arc about the corner, or between walls that reach
/// unequally far an arc tangent to both. `None` where the corner is mitred after all: a turn so
/// slight that the arc would be a face no longer than [`CLEAR_GAP`], and walls no arc fits between.
fn corner_round(p: Vec2, tin: Vec2, q: Vec2, tout: Vec2, reach: [f64; 2], from: Vec2, to: Vec2) -> Option<Vec<Seg2>> {
    if from.dist(to) <= CLEAR_GAP {
        return None;
    }
    side_round((p, tin, from), (q, tout, to), reach, MERGE_TOL, FIT_TOL)
}

/// The two pieces that fill a corner's outer side where the sides run on along their own line and
/// circle to where they meet ([`carrier_crossing`]). `a` and `b` are the segments at the corner, each
/// with whether it starts there and its wall's thickness on this side: the left of the way `a`
/// leaves the corner, the right of the way `b` does. `mitre` is where their tangents meet. `None`
/// between two lines, which meet at `mitre` itself, and where the sides do not meet so.
fn run_on_corner(a: (&Seg2, bool, f64), b: (&Seg2, bool, f64), mitre: Vec2) -> Option<[Seg2; 2]> {
    if let (Seg2::Line { .. }, Seg2::Line { .. }) = (a.0, b.0) {
        return None;
    }
    // The side of a segment as it leaves the corner.
    let leaving = |(seg, starts, by): (&Seg2, bool, f64), left: bool| -> Option<Seg2> {
        let run = offset_seg(seg, if starts == left { by } else { -by }).ok()?;
        if starts { run.first().copied() } else { run.last().map(Seg2::reversed) }
    };
    let (first, second) = (leaving(a, true)?.reversed(), leaving(b, false)?);
    let (u, w, x) = carrier_crossing(&first, &second, mitre, f64::INFINITY)?;
    let pieces = [with_end(&extended(&first, 1.0, u)?, x), with_start(&extended(&second, w, 0.0)?, x)];
    pieces.iter().all(|s| s.length() > MERGE_TOL).then_some(pieces)
}

fn seg_is_finite(s: &Seg2) -> bool {
    let radius_ok = match *s {
        Seg2::Arc { radius, start, sweep, .. } => radius.is_finite() && start.is_finite() && sweep.is_finite(),
        _ => true,
    };
    radius_ok && s.start().is_finite() && s.end().is_finite() && s.mid().is_finite()
}

/// The side of a [`VertexIndex`] cell (mm): a cell is twice [`MERGE_TOL`] wide, so two points
/// within [`MERGE_TOL`] of each other (even after rounding) are always in the same or adjacent cells.
const VERTEX_CELL: f64 = 2.0 * MERGE_TOL;
/// Points further from the origin than this (mm), and points that are not finite, are not put in
/// the cell grid (its cell numbers would lose their precision); they are looked up linearly.
const VERTEX_GRID_LIMIT: f64 = 1e9;

/// The vertices of the curves found so far, looked up by position: a point is the first vertex
/// within [`MERGE_TOL`] of it, as a linear scan finds, but through a grid of cells.
#[derive(Default)]
struct VertexIndex {
    verts: Vec<Vec2>,
    cells: HashMap<(i64, i64), Vec<usize>>,
    /// Vertices outside the grid, every one of which a lookup in the grid must also try.
    loose: Vec<usize>,
}

impl VertexIndex {
    fn len(&self) -> usize {
        self.verts.len()
    }

    fn cell(p: Vec2) -> Option<(i64, i64)> {
        // Written so that NaN lands outside the grid.
        if p.x.abs() <= VERTEX_GRID_LIMIT && p.y.abs() <= VERTEX_GRID_LIMIT {
            Some(((p.x / VERTEX_CELL).floor() as i64, (p.y / VERTEX_CELL).floor() as i64))
        } else {
            None
        }
    }

    fn near(&self, i: usize, p: Vec2) -> bool {
        #[cfg(test)]
        scan_tests::count(&scan_tests::DISTANCES);
        self.verts.get(i).is_some_and(|v| v.dist(p) <= MERGE_TOL)
    }

    /// The lowest-numbered vertex within [`MERGE_TOL`] of `p`.
    fn find(&self, p: Vec2) -> Option<usize> {
        #[cfg(test)]
        if scan_tests::reference() {
            return scan_tests::vertex_reference(&self.verts, p);
        }
        let Some((cx, cy)) = Self::cell(p) else {
            return (0..self.verts.len()).find(|&i| self.near(i, p));
        };
        let mut best: Option<usize> = None;
        for dx in -1..=1_i64 {
            for dy in -1..=1_i64 {
                let key = (cx.saturating_add(dx), cy.saturating_add(dy));
                for &i in self.cells.get(&key).into_iter().flatten().chain(&self.loose) {
                    if best.is_none_or(|b| i < b) && self.near(i, p) {
                        best = Some(i);
                    }
                }
            }
        }
        best
    }

    /// The vertex at `p` (see [`VertexIndex::find`]), a new one when there is none.
    fn find_or_add(&mut self, p: Vec2) -> usize {
        if let Some(i) = self.find(p) {
            return i;
        }
        let i = self.verts.len();
        self.verts.push(p);
        match Self::cell(p) {
            Some(key) => self.cells.entry(key).or_default().push(i),
            None => self.loose.push(i),
        }
        i
    }
}

/// A run of segments end to end, oriented as the wall's sides are measured.
struct Chain {
    segs: Vec<Seg2>,
    /// The vertex at each segment's start and end.
    vertices: Vec<(usize, usize)>,
    /// Whether the last segment ends where the first starts.
    closed: bool,
    /// Whether no other segment meets the chain: it is closed, or both its ends are free.
    alone: bool,
}

/// The segments walked into chains: maximal runs through vertices where exactly two segments
/// meet, each oriented as the module docs say, or (`along`) the way its first listed curve runs.
fn chains(segs: &[(usize, Seg2)], along: bool) -> Result<Vec<Chain>> {
    let mut vertices = VertexIndex::default();
    let mut vertex = |p: Vec2| vertices.find_or_add(p);
    let ends: Vec<(usize, usize)> = segs.iter().map(|(_, s)| (vertex(s.start()), vertex(s.end()))).collect();
    // Each vertex's segment ends: (segment, whether it's the segment's start).
    let mut at: Vec<Vec<(usize, bool)>> = vec![Vec::new(); vertices.len()];
    for (e, (a, b)) in ends.iter().enumerate() {
        if let Some(v) = at.get_mut(*a) {
            v.push((e, true));
        }
        if let Some(v) = at.get_mut(*b) {
            v.push((e, false));
        }
    }
    let degree = |v: usize| at.get(v).map_or(0, Vec::len);
    let mut used = vec![false; segs.len()];
    // Walk from segment `e` entered at its start (or its end), through vertices of degree 2.
    let walk = |mut e: usize, mut from_start: bool, used: &mut Vec<bool>| -> Vec<(usize, bool)> {
        let mut run = Vec::new();
        for _ in 0..segs.len() {
            if used.get(e).copied().unwrap_or(true) {
                break;
            }
            if let Some(u) = used.get_mut(e) {
                *u = true;
            }
            run.push((e, !from_start));
            let Some(&(a, b)) = ends.get(e) else { break };
            let far = if from_start { b } else { a };
            if degree(far) != 2 {
                break;
            }
            let next = at.get(far).and_then(|v| v.iter().find(|(e2, s2)| !(*e2 == e && *s2 != from_start)).copied());
            match next {
                Some((e2, s2)) => {
                    e = e2;
                    from_start = s2;
                }
                None => break,
            }
        }
        run
    };
    let mut runs: Vec<(Vec<(usize, bool)>, bool)> = Vec::new();
    for v in 0..vertices.len() {
        if degree(v) == 2 {
            continue;
        }
        for &(e, s) in at.get(v).map(Vec::as_slice).unwrap_or_default() {
            if !used.get(e).copied().unwrap_or(true) {
                runs.push((walk(e, s, &mut used), false));
            }
        }
    }
    for e in 0..segs.len() {
        if !used.get(e).copied().unwrap_or(true) {
            runs.push((walk(e, true, &mut used), true));
        }
    }
    let mut out = Vec::with_capacity(runs.len());
    for (mut run, closed) in runs {
        let oriented = |run: &[(usize, bool)]| -> Vec<Seg2> {
            run.iter().filter_map(|(e, rev)| segs.get(*e).map(|(_, s)| if *rev { s.reversed() } else { *s })).collect()
        };
        let path = oriented(&run);
        let Some(first) = path.first() else { continue };
        let length: f64 = path.iter().map(Seg2::length).sum();
        // Summed about the chain's first point, not the sketch origin: far from the origin each
        // term about it is the distance squared, whose rounding swamps a straight chain's zero
        // area and gave it a side. About that point an open chain's closing term is zero.
        let o = first.start();
        let area: f64 = path.iter().map(|s| s.mapped(|p| p - o, ArcMap::turn(0.0, false)).area_term()).sum();
        let backwards = if !along && area.abs() > 1e-9 * length * length {
            area < 0.0
        } else {
            // Straight, or kept as listed: the way the first listed curve of the chain was drawn.
            run.iter().min_by_key(|(e, _)| segs.get(*e).map_or(usize::MAX, |(k, _)| *k)).is_some_and(|(_, rev)| *rev)
        };
        if backwards {
            run.reverse();
            for item in &mut run {
                item.1 = !item.1;
            }
        }
        let vertices = run
            .iter()
            .map(|(e, rev)| ends.get(*e).map(|&(a, b)| if *rev { (b, a) } else { (a, b) }))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("wall chain"))?;
        let alone = closed || matches!((vertices.first(), vertices.last()), (Some(first), Some(last)) if degree(first.0) == 1 && degree(last.1) == 1);
        out.push(Chain { segs: oriented(&run), vertices, closed, alone });
    }
    Ok(out)
}

/// The wall along one segment: `left` thick to its left, `right` to its right.
struct Band {
    seg: Seg2,
    left: f64,
    right: f64,
    /// Where the band ends at a corner on a line other than its square end: (the vertex, the
    /// direction of that line on the corner's inner side, the side of it the band keeps as the
    /// sign of a cross product, how far from the vertex the line reaches). Only the band's part
    /// within that reach of the vertex is cut, as a curved band can come round to the line's
    /// other side further along.
    cuts: Vec<(Vec2, Vec2, f64, f64)>,
}

impl Band {
    fn contains(&self, q: Vec2) -> bool {
        band_contains(&self.seg, self.left, self.right, q)
            && self.cuts.iter().all(|&(v, dir, keep, reach)| {
                let rel = q - v;
                rel.dot(dir) <= 1e-12 || rel.len() > reach + 1e-9 || dir.cross(rel) * keep >= -1e-12
            })
    }
}

/// `s` moved `d` to its left as an unbounded line or circle, for finding where walls cross.
fn offset_shape(s: &Seg2, d: f64) -> Option<Shape> {
    match *s {
        Seg2::Line { a, b } => {
            let n = (b - a).normalized()?.perp();
            Some(Shape::Line { a: a + n * d, b: b + n * d })
        }
        Seg2::Arc { center, radius, start, sweep } => {
            let r = if sweep > 0.0 { radius - d } else { radius + d };
            (r > 1e-9).then_some(Shape::Round { c: center, r, start, sweep: sweep.abs() })
        }
        _ => None,
    }
}

/// Whether `q` lies in the band `left` thick to the left of `s` and `right` thick to its right,
/// between the lines square to `s` at its ends (a whole circle's band has no ends: all round it
/// is the wall, its centre too once the wall reaches it).
fn band_contains(s: &Seg2, left: f64, right: f64, q: Vec2) -> bool {
    let within = |d: f64| d >= -right - 1e-9 && d <= left + 1e-9;
    match *s {
        Seg2::Line { a, b } => {
            let d = b - a;
            let (t, n) = ((q - a).dot(d) / d.len2(), d.len());
            t > 1e-12 && t < 1.0 - 1e-12 && within((q - a).dot(d.perp()) / n)
        }
        Seg2::Arc { center, radius, start, sweep } => {
            let angle = (q - center).angle();
            let along = if sweep > 0.0 { (angle - start).rem_euclid(TAU) } else { (start - angle).rem_euclid(TAU) };
            let rho = q.dist(center);
            let inside_ends = sweep.abs() >= TAU - 1e-12 || along > 1e-12 && along < sweep.abs() - 1e-12;
            inside_ends && within(if sweep > 0.0 { radius - rho } else { rho - radius })
        }
        _ => {
            let t = s.closest_param(q);
            if t <= 1e-9 || t >= 1.0 - 1e-9 {
                return false;
            }
            s.derivative(t).normalized().is_some_and(|tangent| within((q - s.point_at(t)).dot(tangent.perp())))
        }
    }
}

/// `s` moved `d` to its left (to its right when `d` is negative): exact for lines and arcs,
/// cubics within [`FIT_TOL`] for free-form segments.
fn offset_seg(s: &Seg2, d: f64) -> Result<Vec<Seg2>> {
    match *s {
        Seg2::Line { a, b } => {
            let n = (b - a).normalized().ok_or_else(|| bad("a wall curve has no length"))?.perp();
            Ok(vec![Seg2::Line { a: a + n * d, b: b + n * d }])
        }
        Seg2::Arc { center, radius, start, sweep } => {
            // The centre is on the left of a counter-clockwise arc.
            let r = if sweep > 0.0 { radius - d } else { radius + d };
            if r <= 1e-6 {
                // The wall reaches the arc's centre or past it: that side has no outline of its
                // own, the band is the whole sector (its square ends already close it).
                return Ok(Vec::new());
            }
            Ok(vec![Seg2::Arc { center, radius: r, start, sweep }])
        }
        _ => offset_freeform(s, d),
    }
}

/// A free-form segment's offset as Hermite cubics through exact offset points and tangents,
/// halved until each is within [`FIT_TOL`] of the exact offset.
fn offset_freeform(s: &Seg2, d: f64) -> Result<Vec<Seg2>> {
    if d == 0.0 && matches!(s, Seg2::Cubic { .. }) {
        return Ok(vec![*s]);
    }
    // The exact offset and its derivative at `t`. Along a curve of signed curvature κ the
    // offset's derivative is the curve's scaled by 1 − dκ; it turns back where that reaches 0.
    let at = |t: f64| -> Result<(Vec2, Vec2)> {
        let d1 = s.derivative(t);
        let speed = d1.len();
        let tangent = d1.normalized().ok_or_else(|| bad("a wall curve has a point without a direction"))?;
        let h = 1e-6;
        let d2 = (s.derivative((t + h).min(1.0)) - s.derivative((t - h).max(0.0))) / ((t + h).min(1.0) - (t - h).max(0.0));
        let kappa = d1.cross(d2) / (speed * speed * speed);
        let scale = 1.0 - d * kappa;
        if !(scale > 0.05) || !kappa.is_finite() {
            return Err(bad("the wall is thicker than the radius of a curve it follows"));
        }
        let p = s.point_at(t) + tangent.perp() * d;
        if !p.is_finite() {
            return Err(bad("a wall offset is not finite"));
        }
        Ok((p, d1 * scale))
    };
    for k in 0..=64 {
        at(k as f64 / 64.0)?;
    }
    let mut out = Vec::new();
    let mut stack = vec![(0.0f64, 1.0f64)];
    while let Some((t0, t1)) = stack.pop() {
        let ((q0, v0), (q1, v1)) = (at(t0)?, at(t1)?);
        let h = (t1 - t0) / 3.0;
        let cubic = Seg2::Cubic { p0: q0, p1: q0 + v0 * h, p2: q1 - v1 * h, p3: q1 };
        let mut error = 0.0f64;
        for k in 1..8 {
            let u = k as f64 / 8.0;
            error = error.max(cubic.point_at(u).dist(at(t0 + (t1 - t0) * u)?.0));
        }
        if error <= FIT_TOL || out.len() + stack.len() >= MAX_FIT_PIECES {
            if error > FIT_TOL * 10.0 {
                return Err(bad("could not follow a free-form wall curve closely enough"));
            }
            out.push((t0, cubic));
        } else {
            let mid = 0.5 * (t0 + t1);
            stack.push((mid, t1));
            stack.push((t0, mid));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(out.into_iter().map(|(_, c)| c).collect())
}

/// The outline segments as the curves of a sketch (duplicate lines once), and for each curve
/// of the sketch the outline segment it was made from.
pub(crate) fn outline_sketch(boundary: &[Seg2]) -> Result<(Sketch, Vec<usize>)> {
    let mut sk = Sketch::new();
    let mut lines: Vec<(Vec2, Vec2)> = Vec::new();
    let mut laid: Vec<usize> = Vec::new();
    for (at, s) in boundary.iter().enumerate() {
        match *s {
            Seg2::Line { a, b } => {
                if a.dist(b) <= 1e-9 {
                    continue;
                }
                let same = |(p, q): &(Vec2, Vec2)| (p.dist(a) <= 1e-9 && q.dist(b) <= 1e-9) || (p.dist(b) <= 1e-9 && q.dist(a) <= 1e-9);
                if lines.iter().any(same) {
                    continue;
                }
                lines.push((a, b));
                sk.add_line(a, b, None, None, None)?;
            }
            Seg2::Arc { center, sweep, .. } => {
                let (p0, p1) = if sweep > 0.0 { (s.start(), s.end()) } else { (s.end(), s.start()) };
                sk.add_arc(center, p0, p1, [None; 3], None)?;
            }
            Seg2::Cubic { p0, p1, p2, p3 } => {
                let pts = [p0, p1, p2, p3].iter().map(|p| sk.add_point(*p, None)).collect::<Result<Vec<_>>>()?;
                sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)?;
            }
            _ => return Err(bad("not supported yet: this kind of wall curve")),
        }
        laid.resize(sk.curves.len(), at);
    }
    Ok((sk, laid))
}

/// One side of a chain's wall: its pieces in the chain's direction, and for each whether it is
/// part of a segment's offset (not a mitre, a bevel or a round).
#[derive(Default)]
struct Side {
    pieces: Vec<Seg2>,
    offset: Vec<bool>,
    /// The arcs its corners are rounded with.
    rounds: Vec<WallRound>,
}

/// A chain's wall built from its two sides (see the module docs), or `None` when the union
/// has to build it, with the arcs that round its ends and corners. `left` and `right` are each
/// segment's offset to that side (`stray` as [`wall_profile`] has it).
fn chain_wall(chain: &Chain, [left, right]: [&[Vec<Seg2>]; 2], shape: &WallShape, stray: f64) -> Option<(Region2, Vec<WallRound>)> {
    if !chain.alone {
        return None;
    }
    let &WallShape { inside, outside, ends, corners } = shape;
    let mut left = side_path(chain, left, inside, corners, stray)?;
    let mut right = side_path(chain, right, -outside, corners, stray)?;
    let mut rounds = std::mem::take(&mut left.rounds);
    rounds.append(&mut right.rounds);
    let back = left.pieces.iter().rev().map(Seg2::reversed);
    let region = if chain.closed {
        Region2 { outer: Loop2 { segs: right.pieces.clone() }, holes: vec![Loop2 { segs: back.collect() }] }
    } else {
        // Its ends, square or round, where the chain starts and ends.
        let mut end = |a: Vec2, b: Vec2, at: Vec2| match ends {
            WallEnds::Square => Seg2::Line { a, b },
            WallEnds::Round => {
                let arc = semicircle(a, b);
                rounds.push(WallRound { arc, at, end: true });
                arc
            }
        };
        let (r0, r1) = (right.pieces.first()?.start(), right.pieces.last()?.end());
        let (l0, l1) = (left.pieces.first()?.start(), left.pieces.last()?.end());
        let mut segs = right.pieces.clone();
        segs.push(end(r1, l1, chain.segs.last()?.end()));
        segs.extend(back);
        segs.push(end(l0, r0, chain.segs.first()?.start()));
        Region2 { outer: Loop2 { segs }, holes: Vec::new() }
    };
    outline_is_clean(chain, &region, [(&left, inside), (&right, outside)]).then_some((region, rounds))
}

/// The side of a chain's wall `d` to its left (to its right when `d` is negative), from each
/// segment's offset `runs`: joined at every joint as the module docs say.
///
/// Tangent joints and the outer sides of corners are made first, each run taking its half of
/// the mitre. Then the runs are cut where they cross: at the inner side of every corner, and
/// where a run between two others is left out. A run is left out when the cuts at its two ends
/// leave nothing of it (a short segment between two corners, an arc of a smaller radius than
/// the wall is thick): its neighbours then end where they cross each other.
///
/// `None` when the side cannot be made that way: a run at an open chain's end is cut away, the
/// runs that are left do not cross, or what a cut takes away is not a loop that folds back on
/// itself but a pocket the wall would close off.
fn side_path(chain: &Chain, runs: &[Vec<Seg2>], d: f64, corners: WallCorners, stray: f64) -> Option<Side> {
    let n = runs.len();
    if n == 0 || n != chain.segs.len() {
        return None;
    }
    let mut side = Side::default();
    if d == 0.0 {
        if runs.iter().any(Vec::is_empty) {
            return None;
        }
        side.pieces = runs.iter().flatten().copied().collect();
        side.offset = vec![false; side.pieces.len()];
        return Some(side);
    }
    let joint_count = if chain.closed { n } else { n - 1 };
    // What the joint at each run's start and end makes of it: the parameter its first (last)
    // piece starts (ends) at, the point to start (end) at exactly, and a mitre's leg, a bevel or
    // a round before (after) it.
    let mut heads: Vec<(f64, Option<Vec2>, Option<Seg2>)> = vec![(0.0, None, None); n];
    let mut tails: Vec<(f64, Option<Vec2>, Option<Seg2>)> = vec![(1.0, None, None); n];
    // Whether the run and the next one have to be cut where they cross.
    let mut cut_after = vec![false; n];
    // Whether the run starts with an arc that is turned to start at its head's point.
    let mut turned = vec![false; n];
    for i in 0..joint_count {
        let j = (i + 1) % n;
        let (Some(a), Some(b)) = (runs.get(i)?.last(), runs.get(j)?.first()) else {
            *cut_after.get_mut(i)? = true;
            continue;
        };
        let (pa, pb) = (a.end(), b.start());
        if pa.dist(pb) <= MERGE_TOL {
            // Tangent: nothing to add. The two ends are moved onto each other, so the side has
            // no gap there: a fitted end onto an exact one, any end onto an arc's (of two arcs
            // the second is turned about its far end to start where the first ends), and two
            // of a kind half-way.
            if i == j {
                continue;
            }
            let at = match (a, b) {
                (Seg2::Cubic { .. }, Seg2::Cubic { .. }) | (Seg2::Line { .. }, Seg2::Line { .. }) => pa.lerp(pb, 0.5),
                (Seg2::Cubic { .. }, _) | (_, Seg2::Arc { .. }) => pb,
                _ => pa,
            };
            tails.get_mut(i)?.1 = Some(at);
            heads.get_mut(j)?.1 = Some(at);
            if let (Seg2::Arc { .. }, Seg2::Arc { .. }) = (a, b) {
                // `at` is the second arc's own start: it is turned to start at the first's end.
                heads.get_mut(j)?.1 = Some(pa);
                *turned.get_mut(j)? = pa != pb;
            }
            continue;
        }
        let (ta, tb) = (a.end_tangent(), b.start_tangent());
        let turn = ta.cross(tb);
        if i == j || !(turn.abs() > 1e-9) {
            // A curve closing on itself at a corner; ends apart without an angle, or a cusp.
            return None;
        }
        if d * turn > 0.0 {
            // The corner's inner side: the offsets overlap.
            *cut_after.get_mut(i)? = true;
            continue;
        }
        // Its outer side: the offsets leave a gap.
        if corners == WallCorners::Round {
            let (p, q) = (chain.segs.get(i)?.end(), chain.segs.get(j)?.start());
            if let Some(&[arc]) = corner_round(p, ta, q, tb, [-d; 2], pa, pb).as_deref() {
                tails.get_mut(i)?.2 = Some(arc);
                side.rounds.push(WallRound { arc, at: p, end: false });
                continue;
            }
        }
        // The mitre point is where their end tangents meet, ahead of `a`'s end and behind `b`'s
        // start.
        let (ahead, behind) = ((pb - pa).cross(tb) / turn, (pb - pa).cross(ta) / turn);
        if !(ahead >= 0.0 && behind <= 0.0) {
            return None;
        }
        let mitre = pa + ta * ahead;
        let (tail, head) = (tails.get_mut(i)?, heads.get_mut(j)?);
        if mitre.dist(chain.segs.get(i)?.end()) > MITRE_LIMIT * d.abs() {
            tail.2 = Some(Seg2::Line { a: pa, b: pb });
        } else if let Some((u, w, x)) = carrier_crossing(a, b, mitre, stray) {
            // The two offsets run on along their own curves to where they meet.
            (tail.0, tail.1, head.0, head.1) = (u, Some(x), w, Some(x));
        } else {
            // Straight legs to the mitre point; a line runs on to it instead.
            if matches!(a, Seg2::Line { .. }) {
                tail.1 = Some(mitre);
            } else {
                tail.2 = Some(Seg2::Line { a: pa, b: mitre });
            }
            if matches!(b, Seg2::Line { .. }) {
                head.1 = Some(mitre);
            } else {
                head.2 = Some(Seg2::Line { a: mitre, b: pb });
            }
        }
    }
    // Each run with those joints made: its pieces, and which of them are offsets.
    let mut made: Vec<(Vec<Seg2>, Vec<bool>)> = Vec::with_capacity(n);
    for (((run, head), tail), turned) in runs.iter().zip(&heads).zip(&tails).zip(&turned) {
        let mut pieces = Vec::with_capacity(run.len() + 2);
        pieces.extend(head.2);
        let last = run.len().saturating_sub(1);
        for (k, piece) in run.iter().enumerate() {
            let (t0, t1) = (if k == 0 { head.0 } else { 0.0 }, if k == last { tail.0 } else { 1.0 });
            let mut piece = if t0 == 0.0 && t1 == 1.0 { *piece } else { extended(piece, t0, t1)? };
            if let (0, Some(p)) = (k, head.1) {
                // An arc that cannot be turned stays as it is, starting up to `MERGE_TOL` from
                // where the run before it ends.
                piece = if *turned { arc_started_at(&piece, p, FIT_TOL).unwrap_or(piece) } else { with_start(&piece, p) };
            }
            if let (true, Some(p)) = (k == last, tail.1) {
                piece = with_end(&piece, p);
            }
            pieces.push(piece);
        }
        pieces.extend(tail.2);
        let offset = (0..pieces.len()).map(|k| !(k == 0 && head.2.is_some() || k + 1 == pieces.len() && tail.2.is_some())).collect();
        made.push((pieces, offset));
    }
    // The runs still in the side, and where two of them that follow each other are cut: (the
    // piece of the first, the parameter on it, the piece of the second, the parameter on it,
    // the point).
    let mut alive: Vec<usize> = (0..n).filter(|i| runs.get(*i).is_some_and(|r| !r.is_empty())).collect();
    let mut cuts: BTreeMap<(usize, usize), (usize, f64, usize, f64, Vec2)> = BTreeMap::new();
    let joined = |i: usize, j: usize| j == (i + 1) % n && (chain.closed || j > i) && !cut_after.get(i).copied().unwrap_or(true);
    let length = |i: usize| made.get(i).map_or(0.0, |(pieces, _)| pieces.iter().map(Seg2::length).sum::<f64>());
    // Where run `alive[k]` starts and ends: (the piece, the parameter on it).
    let extent = |alive: &[usize], cuts: &BTreeMap<(usize, usize), (usize, f64, usize, f64, Vec2)>, k: usize| {
        let m = alive.len();
        let i = *alive.get(k)?;
        let before = (chain.closed || k > 0).then(|| cuts.get(&(*alive.get((k + m - 1) % m)?, i))).flatten();
        let after = (chain.closed || k + 1 < m).then(|| cuts.get(&(i, *alive.get((k + 1) % m)?))).flatten();
        let last = made.get(i)?.0.len().checked_sub(1)?;
        Some((before.map_or((0, 0.0, None), |c| (c.2, c.3, Some(c.4))), after.map_or((last, 1.0, None), |c| (c.0, c.1, Some(c.4)))))
    };
    loop {
        let m = alive.len();
        if m == 0 || (m < n && m < 2) || (!chain.closed && (alive.first() != Some(&0) || alive.last() != Some(&(n - 1)))) {
            return None;
        }
        // A run to leave out: one of two that should cross and do not (the shorter), or one
        // whose cut at its start is at or past the cut at its end.
        let mut out: Option<usize> = None;
        for k in 0..if chain.closed { m } else { m - 1 } {
            let (i, j) = (*alive.get(k)?, *alive.get((k + 1) % m)?);
            if joined(i, j) || cuts.contains_key(&(i, j)) {
                continue;
            }
            if i == j {
                return None;
            }
            match run_crossing(&made.get(i)?.0, &made.get(j)?.0) {
                Some(cut) => {
                    cuts.insert((i, j), cut);
                }
                None => {
                    out = Some(if length(i) <= length(j) { i } else { j });
                    break;
                }
            }
        }
        if out.is_none() {
            for k in 0..m {
                let ((first, t0, _), (last, t1, _)) = extent(&alive, &cuts, k)?;
                if first > last || (first == last && !(t0 < t1)) {
                    out = alive.get(k).copied();
                    break;
                }
            }
        }
        match out {
            Some(i) => alive.retain(|k| *k != i),
            None => break,
        }
    }
    let m = alive.len();
    // What each cut takes away (the end of the first run, the runs left out, the start of the
    // second) has to be a loop that folds back on itself: one that runs the same way round as
    // the side is a pocket between two parts of the wall, which this outline would fill in.
    for k in 0..if chain.closed { m } else { m - 1 } {
        let (i, j) = (*alive.get(k)?, *alive.get((k + 1) % m)?);
        let Some(&(ia, u, ib, w, x)) = cuts.get(&(i, j)) else { continue };
        let mut gone: Vec<Seg2> = Vec::new();
        let (a, b) = (&made.get(i)?.0, &made.get(j)?.0);
        if u < 1.0 {
            gone.push(extended(a.get(ia)?, u, 1.0)?);
        }
        gone.extend(a.iter().skip(ia + 1));
        let mut between = (i + 1) % n;
        while between != j {
            gone.extend(&made.get(between)?.0);
            between = (between + 1) % n;
        }
        gone.extend(b.iter().take(ib));
        if w > 0.0 {
            gone.push(extended(b.get(ib)?, 0.0, w)?);
        }
        let ring: Vec<Vec2> = std::iter::once(x).chain(gone.iter().flat_map(|s| s.polyline(FIT_TOL))).collect();
        let (mut area, mut around) = (0.0, 0.0);
        for (p, q) in ring.iter().zip(ring.iter().skip(1).chain(ring.first())) {
            // Summed about `x`, not the origin: far from it, the products' rounding would be
            // larger than the area.
            area += 0.5 * (*p - x).cross(*q - x);
            around += p.dist(*q);
        }
        if !(area * d.signum() <= 2.0 * FIT_TOL * around + 1e-12) {
            return None;
        }
    }
    for k in 0..m {
        let (pieces, offset) = made.get(*alive.get(k)?)?;
        let ((first, t0, from), (last, t1, to)) = extent(&alive, &cuts, k)?;
        let mut kept: Vec<(Seg2, bool)> = Vec::with_capacity((last + 1).saturating_sub(first));
        for (at, (piece, offset)) in pieces.iter().zip(offset).enumerate().take(last + 1).skip(first) {
            let (u, w) = (if at == first { t0 } else { 0.0 }, if at == last { t1 } else { 1.0 });
            kept.push((if u == 0.0 && w == 1.0 { *piece } else { extended(piece, u, w)? }, *offset));
        }
        // A cut that lands on the end of a piece leaves no stub of the next one.
        let stub = |s: &(Seg2, bool)| s.0.length() <= MERGE_TOL;
        while kept.len() > 1 && kept.first().is_some_and(stub) {
            kept.remove(0);
        }
        while kept.len() > 1 && kept.last().is_some_and(stub) {
            kept.pop();
        }
        if kept.iter().all(stub) {
            return None;
        }
        if let (Some(p), Some(s)) = (from, kept.first_mut()) {
            s.0 = with_start(&s.0, p);
        }
        if let (Some(p), Some(s)) = (to, kept.last_mut()) {
            s.0 = with_end(&s.0, p);
        }
        side.pieces.extend(kept.iter().map(|s| s.0));
        side.offset.extend(kept.iter().map(|s| s.1));
    }
    Some(side)
}

/// Where run `a`, followed back from its end, and run `b`, followed on from its start, cross
/// nearest the joint between them (the least length of both cut away): (the piece of `a`, the
/// parameter on it, the piece of `b`, the parameter on it, the point).
fn run_crossing(a: &[Seg2], b: &[Seg2]) -> Option<(usize, f64, usize, f64, Vec2)> {
    let mut best: Option<(f64, (usize, f64, usize, f64, Vec2))> = None;
    let mut walked_a = 0.0;
    for (ia, pa) in a.iter().enumerate().rev() {
        if best.is_some_and(|(cost, _)| cost <= walked_a) {
            break;
        }
        let la = pa.length();
        let mut walked_b = 0.0;
        for (ib, pb) in b.iter().enumerate() {
            if best.is_some_and(|(cost, _)| cost <= walked_a + walked_b) {
                break;
            }
            let lb = pb.length();
            for (u, w, x) in piece_crossings(pa, pb, ia + 1 == a.len() && ib == 0) {
                let cost = walked_a + (1.0 - u) * la + walked_b + w * lb;
                if best.is_none_or(|(c, _)| cost < c) {
                    best = Some((cost, (ia, u, ib, w, x)));
                }
            }
            walked_b += lb;
        }
        walked_a += la;
    }
    best.map(|(_, crossing)| crossing)
}

/// Where pieces `a` and `b` cross within their extents: (the parameter on `a`, on `b`, the
/// point). `joint` also looks from `a`'s end and `b`'s start, where two offsets that meet at a
/// slight angle cross closer together than their chords tell.
fn piece_crossings(a: &Seg2, b: &Seg2, joint: bool) -> Vec<(f64, f64, Vec2)> {
    let mut out: Vec<(f64, f64, Vec2)> = Vec::new();
    let mut look = |u: f64, w: f64| {
        let Some((u, w, x)) = refine_crossing(a, b, u, w) else { return };
        let within = |t: f64| (-1e-9..=1.0 + 1e-9).contains(&t);
        if within(u) && within(w) && out.iter().all(|(u2, w2, _)| (u - u2).abs() > 1e-9 || (w - w2).abs() > 1e-9) {
            out.push((u.clamp(0.0, 1.0), w.clamp(0.0, 1.0), x));
        }
    };
    if joint {
        look(1.0, 0.0);
    }
    if !a.bounds().inflated(4.0 * CROSS_TOL).meets(&b.bounds()) {
        return out;
    }
    let (pa, pb) = (a.polyline(CROSS_TOL), b.polyline(CROSS_TOL));
    let (na, nb) = ((pa.len().max(2) - 1) as f64, (pb.len().max(2) - 1) as f64);
    for (i, (p, q)) in pa.iter().zip(pa.iter().skip(1)).enumerate() {
        for (j, (r, s)) in pb.iter().zip(pb.iter().skip(1)).enumerate() {
            if chord_distance(*p, *q, *r, *s) > 2.0 * CROSS_TOL {
                continue;
            }
            // From where the chords' lines meet, or from their middles when they are parallel.
            let (dp, dr) = (*q - *p, *s - *r);
            let den = dp.cross(dr);
            let (tp, tr) = if den.abs() > 1e-12 * dp.len() * dr.len() {
                (((*r - *p).cross(dr) / den).clamp(0.0, 1.0), ((*r - *p).cross(dp) / den).clamp(0.0, 1.0))
            } else {
                (0.5, 0.5)
            };
            look((i as f64 + tp) / na, (j as f64 + tr) / nb);
        }
    }
    out
}

/// Where `a` near its parameter `u` meets `b` near its parameter `w` (either may lie past the
/// piece's ends, on the line, circle, or polynomial it is part of), by Newton's method on both
/// parameters: (the parameter on `a`, on `b`, the point). `None` where the two run parallel or
/// the search does not settle.
fn refine_crossing(a: &Seg2, b: &Seg2, mut u: f64, mut w: f64) -> Option<(f64, f64, Vec2)> {
    for _ in 0..50 {
        let gap = a.point_at(u) - b.point_at(w);
        let (da, db) = (a.derivative(u), b.derivative(w));
        let det = da.cross(db);
        if !(det.abs() > 1e-14 * da.len() * db.len()) {
            return None;
        }
        let (du, dw) = (-gap.cross(db) / det, da.cross(gap) / det);
        u += du;
        w += dw;
        if !(u.abs() < 1e6 && w.abs() < 1e6) {
            return None;
        }
        if du.abs() + dw.abs() < 1e-15 {
            break;
        }
    }
    let (p, q) = (a.point_at(u), b.point_at(w));
    (p.dist(q) <= 1e-9 * (1.0 + p.len())).then(|| (u, w, p.lerp(q, 0.5)))
}

/// Where `a` run on past its end meets `b` run back past its start, when that is within
/// `stray` of the mitre point `mitre` ([`FIT_TOL`] for a free-form piece, which bends away from
/// its curve's offset past its end) and neither is run on further than twice as far as
/// to that point: (the parameter on `a`, on `b`, the point). Two lines always meet at the
/// mitre point itself.
fn carrier_crossing(a: &Seg2, b: &Seg2, mitre: Vec2, stray: f64) -> Option<(f64, f64, Vec2)> {
    let own = |s: &Seg2| matches!(s, Seg2::Line { .. } | Seg2::Arc { .. });
    let stray = if own(a) && own(b) { stray } else { FIT_TOL };
    let (pa, pb) = (a.end(), b.start());
    let (la, lb) = (pa.dist(mitre), pb.dist(mitre));
    let (da, db) = (a.derivative(1.0).len(), b.derivative(0.0).len());
    if !(da > 1e-300 && db > 1e-300) {
        return None;
    }
    let (u, w, x) = refine_crossing(a, b, 1.0 + la / da, -lb / db)?;
    // How far past its end a piece may be run on: a line as far as it takes, a curve its own
    // length again, an arc less than its whole circle.
    let reach = |s: &Seg2| match *s {
        Seg2::Line { .. } => f64::INFINITY,
        Seg2::Arc { sweep, .. } => (TAU / sweep.abs().max(1e-300) - 1.0).clamp(0.0, 1.0),
        _ => 1.0,
    };
    let slack = 1e-12 * (1.0 + la + lb);
    let ok = u >= 1.0 - 1e-12
        && u - 1.0 <= reach(a)
        && w <= 1e-12
        && -w <= reach(b)
        && x.dist(mitre) <= stray
        && x.dist(pa) <= 2.0 * la + slack
        && x.dist(pb) <= 2.0 * lb + slack;
    ok.then_some((u.max(1.0), w.min(0.0), x))
}

/// The part of `s` over the parameters `t0` to `t1`, on the line, circle, or polynomial it is
/// part of: `t0` below 0 or `t1` above 1 runs it on past its ends.
fn extended(s: &Seg2, t0: f64, t1: f64) -> Option<Seg2> {
    match *s {
        Seg2::Line { a, b } => Some(Seg2::Line { a: a.lerp(b, t0), b: a.lerp(b, t1) }),
        Seg2::Arc { center, radius, start, sweep } => Some(Seg2::Arc { center, radius, start: start + sweep * t0, sweep: sweep * (t1 - t0) }),
        Seg2::Cubic { p0, p1, p2, p3 } => {
            // The cubic's blossom: its control points over [t0, t1] are its values at
            // (t0, t0, t0), (t0, t0, t1), (t0, t1, t1), and (t1, t1, t1).
            let blossom = |u: f64, v: f64, w: f64| {
                let (q0, q1, q2) = (p0.lerp(p1, u), p1.lerp(p2, u), p2.lerp(p3, u));
                q0.lerp(q1, v).lerp(q1.lerp(q2, v), w)
            };
            Some(Seg2::Cubic { p0: blossom(t0, t0, t0), p1: blossom(t0, t0, t1), p2: blossom(t0, t1, t1), p3: blossom(t1, t1, t1) })
        }
        _ => None,
    }
}

/// `s` starting at `p` instead: a line's start, or a cubic's start and its handle together. An
/// arc stays as it is.
fn with_start(s: &Seg2, p: Vec2) -> Seg2 {
    match *s {
        Seg2::Line { b, .. } => Seg2::Line { a: p, b },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: p, p1: p1 + (p - p0), p2, p3 },
        _ => *s,
    }
}

/// `s` ending at `p` instead (see [`with_start`]).
fn with_end(s: &Seg2, p: Vec2) -> Seg2 {
    match *s {
        Seg2::Line { a, .. } => Seg2::Line { a, b: p },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0, p1, p2: p2 + (p - p3), p3: p },
        _ => *s,
    }
}

/// Whether segments `ab` and `cd` cross, each strictly between the other's ends.
fn chords_cross(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    let (d1, d2, d3, d4) = (side(c, d, a), side(c, d, b), side(a, b, c), side(a, b, d));
    ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0)) && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
}

/// The distance between segments `ab` and `cd` (0 where they cross).
fn chord_distance(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    if chords_cross(a, b, c, d) {
        return 0.0;
    }
    let to = |p: Vec2, s: Vec2, e: Vec2| {
        let v = e - s;
        let len2 = v.len2();
        let t = if len2 > 0.0 { ((p - s).dot(v) / len2).clamp(0.0, 1.0) } else { 0.0 };
        p.dist(s + v * t)
    };
    to(a, c, d).min(to(b, c, d)).min(to(c, a, b)).min(to(d, a, b))
}

/// A chain's segments with their boxes, sorted by how far left each box starts, to ask which
/// ones come near a point without trying them all.
struct NearIndex<'a> {
    segs: &'a [Seg2],
    boxes: Vec<Aabb2>,
    /// The segments whose boxes are finite and not empty, by the box's left side.
    order: Vec<usize>,
    lefts: Vec<f64>,
    /// For each place in `order`, the furthest right any box up to it reaches.
    rights: Vec<f64>,
    /// The segments with any other box, always tried.
    loose: Vec<usize>,
}

impl<'a> NearIndex<'a> {
    fn new(segs: &'a [Seg2]) -> Self {
        let boxes: Vec<Aabb2> = segs.iter().map(Seg2::bounds).collect();
        let regular = |b: &Aabb2| [b.min.x, b.min.y, b.max.x, b.max.y].iter().all(|v| v.is_finite()) && b.min.x <= b.max.x && b.min.y <= b.max.y;
        let (mut order, loose): (Vec<usize>, Vec<usize>) = (0..boxes.len()).partition(|&k| boxes.get(k).is_some_and(regular));
        let left = |k: usize| boxes.get(k).map_or(f64::NAN, |b| b.min.x);
        order.sort_by(|&a, &b| left(a).total_cmp(&left(b)));
        let lefts: Vec<f64> = order.iter().map(|&k| left(k)).collect();
        let mut furthest = f64::NEG_INFINITY;
        let rights: Vec<f64> = order
            .iter()
            .map(|&k| {
                furthest = furthest.max(boxes.get(k).map_or(f64::NEG_INFINITY, |b| b.max.x));
                furthest
            })
            .collect();
        NearIndex { segs, boxes, order, lefts, rights, loose }
    }

    /// Whether some segment has `p` in its box grown by `reach` and passes within `least` of it.
    fn any_near(&self, p: Vec2, reach: f64, least: f64) -> bool {
        #[cfg(test)]
        if scan_tests::reference() {
            return scan_tests::any_near_reference(self.segs, &self.boxes, p, reach, least);
        }
        let near = |k: usize| match (self.segs.get(k), self.boxes.get(k)) {
            (Some(s), Some(bounds)) => {
                #[cfg(test)]
                scan_tests::count(&scan_tests::SEGMENTS);
                bounds.inflated(reach).contains(p) && s.point_at(s.closest_param(p)).dist(p) < least
            }
            _ => false,
        };
        // A box can hold `p` only when it starts no further right than `p.x + reach` and ends no
        // further left than `p.x - reach`; the margin covers the rounding of the grown box.
        let margin = 1e-9 * (1.0 + p.x.abs() + reach.abs());
        let (low, high) = (p.x - reach - margin, p.x + reach + margin);
        let started = self.lefts.partition_point(|&left| left <= high);
        let mut in_range = (0..started).rev().take_while(|&at| self.rights.get(at).is_some_and(|&right| right >= low));
        in_range.any(|at| self.order.get(at).is_some_and(|&k| near(k))) || self.loose.iter().any(|&k| near(k))
    }
}

/// Whether a chain's wall built from its two sides is a sound outline: it runs the right way
/// round, every offset keeps its distance from the chain, and no two parts of it cross or come
/// within [`CLEAR_GAP`] of each other (parts within [`CLEAR_SKIP`] along the outline may come
/// close, but not cross). `sides` are the left and right side with the wall's thickness there.
fn outline_is_clean(chain: &Chain, region: &Region2, sides: [(&Side, f64); 2]) -> bool {
    let outer = region.outer.signed_area();
    if !(outer > 1e-10 && region.area() > 1e-10) {
        return false;
    }
    for hole in &region.holes {
        let area = hole.signed_area();
        if !(area < 0.0 && -area < outer) || !hole.segs.first().is_some_and(|s| region.outer.contains(s.start())) {
            return false;
        }
    }
    // Clearance: a side that folded through the wall, or was cut at the wrong crossing, comes
    // nearer the chain than the wall is thick.
    let near_index = NearIndex::new(&chain.segs);
    for (side, d) in sides {
        let least = d - 10.0 * FIT_TOL;
        if least <= 0.0 {
            continue;
        }
        for (piece, _) in side.pieces.iter().zip(&side.offset).filter(|(_, offset)| **offset) {
            for t in [0.1, 0.3, 0.5, 0.7, 0.9] {
                let p = piece.point_at(t);
                if !p.is_finite() || near_index.any_near(p, d + 1e-3, least) {
                    return false;
                }
            }
        }
    }
    // Crossings and near-touches, on chords within FIT_TOL of the outline: (the chord's ends,
    // its loop, where along the loop it starts and ends).
    let mut chords: Vec<(Vec2, Vec2, usize, f64, f64)> = Vec::new();
    let mut lengths: Vec<f64> = Vec::new();
    for (k, lp) in region.loops().enumerate() {
        let mut along = 0.0;
        for seg in &lp.segs {
            let pts = seg.polyline(FIT_TOL);
            for (p, q) in pts.iter().zip(pts.iter().skip(1)) {
                let len = p.dist(*q);
                if !len.is_finite() {
                    return false;
                }
                if len > 0.0 {
                    chords.push((*p, *q, k, along, along + len));
                    along += len;
                }
            }
        }
        lengths.push(along);
    }
    chords.sort_by(|a, b| a.0.x.min(a.1.x).total_cmp(&b.0.x.min(b.1.x)));
    let mut work = 0usize;
    for (i, &(a, b, loop_a, a0, a1)) in chords.iter().enumerate() {
        let (right, low, high) = (a.x.max(b.x) + CLEAR_GAP, a.y.min(b.y) - CLEAR_GAP, a.y.max(b.y) + CLEAR_GAP);
        for &(c, d, loop_c, c0, c1) in chords.iter().skip(i + 1) {
            if c.x.min(d.x) > right {
                break;
            }
            work += 1;
            if work > MAX_CHECK_WORK {
                return false;
            }
            if c.y.min(d.y) > high || c.y.max(d.y) < low {
                continue;
            }
            // How far apart along their loop (the shorter way round).
            let along = match lengths.get(loop_a) {
                Some(total) if loop_a == loop_c => {
                    let ((first0, first1), (second0, second1)) = if a0 <= c0 { ((a0, a1), (c0, c1)) } else { ((c0, c1), (a0, a1)) };
                    (second0 - first1).min(total - second1 + first0)
                }
                _ => f64::INFINITY,
            };
            if along <= 0.0 {
                // One follows the other: they share an end.
                continue;
            }
            let meet = if along <= CLEAR_SKIP { chords_cross(a, b, c, d) } else { chord_distance(a, b, c, d) <= CLEAR_GAP };
            if meet {
                return false;
            }
        }
    }
    true
}

/// How far a region's polylines may stray from its arcs, however fine a tolerance they are asked
/// for: an arc's polyline is never finer than its sampler allows ([`Seg2Geom::polyline`]), so a
/// large arc's chords can lie further inside it than the tolerance asked for. Measured at each
/// chord's middle, where a chord strays furthest from an arc, sampled as finely as the sampler goes.
fn arc_polyline_stray(region: &Region2) -> f64 {
    let mut most: f64 = 0.0;
    for s in region.loops().flat_map(|l| &l.segs).filter(|s| matches!(s, Seg2::Arc { .. })) {
        let pts = s.polyline(0.0);
        let n = (pts.len().max(2) - 1) as f64;
        for (i, (p, q)) in pts.iter().zip(pts.iter().skip(1)).enumerate() {
            most = most.max(s.point_at((i as f64 + 0.5) / n).dist(p.lerp(*q, 0.5)));
        }
    }
    most
}

/// The pairs of boxes that meet (as `(i, j)`, `i < j`, in order), and for each box the group it is in:
/// boxes are in one group when they meet, directly or through others. A group is named by the
/// number of the box that first met it, as a scan over the pairs in order names it.
fn touching_groups(reach: &[Aabb2]) -> (Vec<usize>, Vec<(usize, usize)>) {
    let n = reach.len();
    let regular = |b: &Aabb2| [b.min.x, b.min.y, b.max.x, b.max.y].iter().all(|v| v.is_finite()) && b.min.x <= b.max.x && b.min.y <= b.max.y;
    #[cfg(test)]
    if scan_tests::reference() {
        return scan_tests::groups_reference(reach);
    }
    let (mut order, loose): (Vec<usize>, Vec<usize>) = (0..n).partition(|&k| reach.get(k).is_some_and(regular));
    let left = |k: usize| reach.get(k).map_or(f64::NAN, |b| b.min.x);
    order.sort_by(|&a, &b| left(a).total_cmp(&left(b)));
    let meet = |i: usize, j: usize| -> bool {
        #[cfg(test)]
        scan_tests::count(&scan_tests::PAIRS);
        matches!((reach.get(i), reach.get(j)), (Some(a), Some(b)) if a.meets(b))
    };
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    // Sweep and prune: a box can meet only the boxes that start before it ends.
    for (at, &a) in order.iter().enumerate() {
        let right = reach.get(a).map_or(f64::NEG_INFINITY, |b| b.max.x);
        for &b in order.iter().skip(at + 1).take_while(|&&b| left(b) <= right) {
            let (i, j) = (a.min(b), a.max(b));
            if meet(i, j) {
                pairs.push((i, j));
            }
        }
    }
    let mut is_loose = vec![false; n];
    for &l in &loose {
        if let Some(flag) = is_loose.get_mut(l) {
            *flag = true;
        }
    }
    for &l in &loose {
        for k in (0..n).filter(|&k| k != l && !(k < l && is_loose.get(k).copied().unwrap_or(false))) {
            let (i, j) = (l.min(k), l.max(k));
            if meet(i, j) {
                pairs.push((i, j));
            }
        }
    }
    pairs.sort_unstable();
    // Union-find over the pairs; a root holds the name of its group.
    let mut parent: Vec<usize> = (0..n).collect();
    let mut name: Vec<usize> = (0..n).collect();
    let mut size = vec![1_usize; n];
    for &(i, j) in &pairs {
        let (ri, rj) = (find_root(&mut parent, i), find_root(&mut parent, j));
        if ri == rj {
            continue;
        }
        // The group of `j` takes the name of the group of `i`.
        let kept = name.get(ri).copied().unwrap_or(ri);
        let (big, small) = if size.get(ri) >= size.get(rj) { (ri, rj) } else { (rj, ri) };
        let total = size.get(big).copied().unwrap_or(1) + size.get(small).copied().unwrap_or(1);
        if let (Some(p), Some(s), Some(nm)) = (parent.get_mut(small), size.get_mut(big), name.get_mut(big)) {
            *p = big;
            *s = total;
            *nm = kept;
        }
    }
    let group: Vec<usize> = (0..n).map(|k| name.get(find_root(&mut parent, k)).copied().unwrap_or(k)).collect();
    (group, pairs)
}

/// The root of `k` in a union-find forest, every box on the way pointed straight at it.
fn find_root(parent: &mut [usize], k: usize) -> usize {
    let mut root = k;
    while let Some(&up) = parent.get(root) {
        if up == root {
            break;
        }
        root = up;
    }
    let mut at = k;
    while let Some(&up) = parent.get(at) {
        if up == root {
            break;
        }
        if let Some(slot) = parent.get_mut(at) {
            *slot = root;
        }
        at = up;
    }
    root
}

/// Leaves only walls that stand clear of every other chain's wall built from their own sides:
/// chains whose walls could reach each other (their boxes, grown by the furthest a mitre
/// reaches, meet) are built that way only when all of them are and no two of their walls come
/// within [`CLEAR_GAP`] of each other or hold one another. The rest are cleared, for the union
/// to build together. The gap asked of two walls grows by how far their arcs' polylines may stray
/// ([`arc_polyline_stray`]), so walls the polylines cannot hold apart go to the union.
fn keep_walls_apart(chains: &[Chain], direct: &mut [Option<Region2>], thickness: f64) {
    let n = chains.len();
    if n < 2 {
        return;
    }
    let reach: Vec<Aabb2> = chains
        .iter()
        .map(|c| c.segs.iter().fold(Aabb2::default(), |all, s| all.union(&s.bounds())).inflated(MITRE_LIMIT * thickness + 2e-3))
        .collect();
    let (group, pairs) = touching_groups(&reach);
    let mut together = vec![false; n];
    for (wall, g) in direct.iter().zip(&group) {
        if let (None, Some(t)) = (wall, together.get_mut(*g)) {
            *t = true;
        }
    }
    let mut strays: Vec<Option<f64>> = vec![None; n];
    let mut stray = |k: usize, wall: &Region2| match strays.get_mut(k) {
        Some(Some(s)) => *s,
        Some(slot) => *slot.insert(arc_polyline_stray(wall)),
        None => arc_polyline_stray(wall),
    };
    for (i, j) in pairs {
        let Some(t) = group.get(i).and_then(|g| together.get_mut(*g)) else { continue };
        if let (false, Some(Some(a)), Some(Some(b))) = (*t, direct.get(i), direct.get(j)) {
            *t = !regions_apart(&[a.clone(), b.clone()], CLEAR_GAP + stray(i, a) + stray(j, b));
        }
    }
    for (wall, g) in direct.iter_mut().zip(&group) {
        if together.get(*g).copied().unwrap_or(true) {
            *wall = None;
        }
    }
}

#[cfg(test)]
#[path = "thin_scan_tests.rs"]
mod scan_tests;

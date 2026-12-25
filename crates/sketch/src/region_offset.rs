//! Profile regions with every side moved by one distance, an extrude's Profile Offset (#36512):
//! material grows or shrinks by it on every side alike, so an island in a profile shrinks where
//! the profile grows.
//!
//! Each loop is moved by the wall [`wall_regions_run_on`] builds along it on the side it moves to:
//! what the loop encloses with that wall, or without it. So lines stay lines and arcs stay arcs,
//! exactly, a free-form side becomes cubics fitted to its offset as a thin wall's side does,
//! corners are mitred (cut off where a mitre would run far out), and a line or an arc the move
//! swallows is gone. The moved loops are the new regions as they are where they lie clear of each
//! other; loops that meet (a hole grown into the outline, two regions grown together) are laid out
//! as a sketch, whose profiles are kept where the material is, and merged.

use cad_geom::moved_profile::{DrawnPieces, apart_inside};
use cad_values::{Loop2, Region2, Seg2, Vec2};
use solidcraft_geom::prelude::*;
use solidcraft_geom::regions_apart;

use crate::model::{Result, SketchError};
use crate::profiles::{find_profiles, merge_regions};
use crate::thin::{outline_sketch, wall_regions_run_on};

/// A move of this much or less (mm) moves nothing: the walls are no thinner.
const LEAST: f64 = 1e-6;
/// Moved loops closer than this (mm) are laid out as a sketch, not taken as they are.
const CLEAR_GAP: f64 = 1e-3;
/// Most halvings that find how far a region can shrink.
const FIT_STEPS: usize = 32;
/// The search for it ends within this (mm), half of what the refusal shows.
const FIT_WITHIN: f64 = 5e-4;

/// Profile regions moved by [`offset_regions`].
#[derive(Clone, Debug, Default)]
pub struct OffsetRegions {
    pub regions: Vec<Region2>,
    /// Pieces of the regions' outlines, each with the piece of the drawn profile it was moved from
    /// (once for each, where it was moved from several drawn in one line), so its wall keeps the
    /// names theirs have. A line that cuts off a corner has none.
    pub drawn: Vec<(Seg2, Seg2)>,
    /// The holes the move filled in.
    pub filled_holes: usize,
}

/// What one loop encloses once moved: the areas inside `outers` that are not in `pockets`, which a
/// mouth growing shut leaves outside.
struct Area {
    outers: Vec<Loop2>,
    pockets: Vec<Loop2>,
}

impl Area {
    fn contains(&self, p: Vec2) -> bool {
        self.outers.iter().any(|l| l.contains(p)) && !self.pockets.iter().any(|l| l.contains(p))
    }

    fn loops(&self) -> impl Iterator<Item = &Loop2> {
        self.outers.iter().chain(&self.pockets)
    }
}

/// A region once moved: what its outline encloses without what its holes do.
struct Moved {
    outline: Area,
    holes: Vec<Area>,
}

impl Moved {
    fn of(region: &Region2, distance: f64) -> Result<Moved> {
        let holes = region.holes.iter().map(|h| moved_loop(h, -distance)).collect::<Result<Vec<_>>>()?;
        Ok(Moved { outline: moved_loop(&region.outer, distance)?, holes })
    }

    fn contains(&self, p: Vec2) -> bool {
        self.outline.contains(p) && !self.holes.iter().any(|h| h.contains(p))
    }

    /// The region its loops outline as they stand, when they lie clear of each other.
    fn clear(&self) -> Option<Region2> {
        let one = |a: &Area| (a.outers.len() <= 1 && a.pockets.is_empty()).then(|| a.outers.first().cloned());
        let outer = one(&self.outline)??;
        let holes: Vec<Loop2> = self.holes.iter().map(one).collect::<Option<Vec<_>>>()?.into_iter().flatten().collect();
        let clear = holes.is_empty() || apart_inside(&outer, &holes, CLEAR_GAP);
        clear.then(|| Region2 { outer: outer.ccw(), holes: holes.iter().map(|h| h.ccw().reversed()).collect() })
    }
}

fn solid(l: &Loop2) -> Region2 {
    Region2 { outer: l.ccw(), holes: Vec::new() }
}

/// What `l` encloses once its sides moved `out` away from it (into it when negative).
fn moved_loop(l: &Loop2, out: f64) -> Result<Area> {
    let walls = wall_regions_run_on(std::slice::from_ref(&l.segs), (-out).max(0.0), out.max(0.0)).map_err(|e| match e {
        SketchError::Invalid(why) if why.contains("thicker than the radius") => {
            // The wall stops short of the radius, where the offset curve would bend without end.
            SketchError::Invalid("the profile offset is more than 95 % of the tightest radius of a curve of the profile, or larger: use a smaller offset, or a gentler curve".into())
        }
        SketchError::Invalid(why) => SketchError::Invalid(format!("the profile offset: {why}")),
        e => e,
    })?;
    let drawn = solid(l);
    let within = |h: &&Loop2| drawn.contains(solid(h).interior_point());
    let holes = walls.iter().flat_map(|w| &w.holes);
    Ok(if out > 0.0 {
        // The walls' holes are the drawn area itself and the pockets their far sides close off.
        Area { outers: walls.iter().map(|w| w.outer.clone()).collect(), pockets: holes.filter(|h| !within(h)).cloned().collect() }
    } else {
        Area { outers: holes.filter(within).cloned().collect(), pockets: Vec::new() }
    })
}

/// `regions` moved by `distance`: the new regions, for each drawn region whether any of it is left,
/// and how many of the drawn holes have nothing left open. The regions are to be apart, as
/// [`merge_regions`] leaves them.
fn moved(regions: &[Region2], distance: f64) -> Result<(Vec<Region2>, Vec<bool>, usize)> {
    let areas = regions.iter().map(|r| Moved::of(r, distance)).collect::<Result<Vec<_>>>()?;
    let holes: Vec<&Area> = areas.iter().flat_map(|m| &m.holes).collect();
    if let Some(clear) = areas.iter().map(Moved::clear).collect::<Option<Vec<_>>>()
        && (clear.len() == 1 || regions_apart(&clear, CLEAR_GAP))
    {
        let closed = holes.iter().filter(|h| h.outers.is_empty()).count();
        return Ok((clear, vec![true; regions.len()], closed));
    }
    let boundary: Vec<Seg2> =
        areas.iter().flat_map(|m| m.outline.loops().chain(m.holes.iter().flat_map(Area::loops))).flat_map(|l| l.segs.iter().copied()).collect();
    let mut left = vec![false; regions.len()];
    let mut open = vec![false; holes.len()];
    let mut kept = Vec::new();
    for face in find_profiles(&outline_sketch(&boundary)?.0) {
        let at = face.region.interior_point();
        let mut material = false;
        for (area, left) in areas.iter().zip(&mut left) {
            if area.contains(at) {
                (material, *left) = (true, true);
            }
        }
        if material {
            kept.push(face.region);
        } else {
            for (hole, open) in holes.iter().zip(&mut open) {
                *open |= hole.contains(at);
            }
        }
    }
    let closed = open.iter().filter(|open| !**open).count();
    Ok((merge_regions(&kept), left, closed))
}

/// How far the region can shrink, up to `asked`, with something of it left (mm, rounded down to a
/// thousandth).
fn most_shrink(region: &Region2, asked: f64) -> f64 {
    let fits = |by: f64| moved(std::slice::from_ref(region), -by).is_ok_and(|(_, left, _)| left.iter().all(|l| *l));
    // No region outlasts half its own width, however much more was asked: searched for from there, the
    // most it can shrink is found to the same thousandth. Pinned by
    // `how_far_a_profile_can_shrink_does_not_depend_on_what_was_asked`.
    let bounds = region.outer.segs.iter().map(|s| s.bounds()).reduce(|a, b| a.union(&b));
    let half = bounds.map_or(asked, |b| 0.5 * (b.max.x - b.min.x).min(b.max.y - b.min.y) + FIT_WITHIN);
    let (mut most, mut too_much) = (0.0, asked.min(half));
    for _ in 0..FIT_STEPS {
        if too_much - most <= FIT_WITHIN {
            break;
        }
        let by = 0.5 * (most + too_much);
        if fits(by) {
            most = by;
        } else {
            too_much = by;
        }
    }
    (most * 1e3).floor() / 1e3
}

/// Every side of the profile `regions` moved by `distance`: outwards, away from the material, when
/// positive, and into it when negative (see the module docs). A region that would be gone is
/// refused with how far it can shrink; a hole that would be is filled in.
pub fn offset_regions(regions: &[Region2], distance: f64) -> Result<OffsetRegions> {
    if !distance.is_finite() || distance.abs() > crate::MAX_COORD {
        return Err(SketchError::Invalid("the profile offset is out of range".into()));
    }
    if distance.abs() <= LEAST {
        return Ok(OffsetRegions { regions: regions.to_vec(), ..OffsetRegions::default() });
    }
    let (new, left, closed) = moved(regions, distance)?;
    if let Some((gone, _)) = regions.iter().zip(&left).find(|(_, left)| !**left) {
        let at = gone.interior_point();
        return Err(SketchError::Invalid(format!(
            "a profile offset of {distance:.3} mm leaves nothing of the profile at ({:.3}, {:.3}): it can shrink by up to {:.3} mm",
            at.x,
            at.y,
            most_shrink(gone, -distance)
        )));
    }
    if new.is_empty() {
        return Err(SketchError::Invalid("the profile offset leaves nothing of the profile".into()));
    }
    // Outlines run counter-clockwise and holes clockwise, so away from the material is to the right.
    let pieces: Vec<Seg2> =
        regions.iter().flat_map(|r| std::iter::once(r.outer.ccw()).chain(r.holes.iter().map(|h| h.ccw().reversed()))).flat_map(|l| l.segs).collect();
    let sources = DrawnPieces::new(&pieces, distance);
    let sides = new.iter().flat_map(|r| r.loops()).flat_map(|l| &l.segs);
    let drawn = sides.flat_map(|s| sources.sources(s).into_iter().map(|piece| (*s, piece))).collect();
    // Only growing fills a hole in; shrinking can join two, or open one into the outside.
    let filled_holes = if distance > 0.0 { closed } else { 0 };
    Ok(OffsetRegions { regions: new, drawn, filled_holes })
}

#[cfg(test)]
#[path = "region_offset_tests.rs"]
mod tests;

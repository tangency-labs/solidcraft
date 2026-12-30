//! A flange and the walls and bends of its sheet past the panels it is joined to (#41347): the lip
//! of a contour flange that a flange on the end of its wall reaches once it is high enough. The
//! corners a flange closes and the panel beside its own are settled before
//! ([`SurfaceSheet::close_flange_corners`], [`SurfaceSheet::clear_of_neighbours`]); here the flange
//! leaves out what the rest of the sheet takes, with the gap it keeps from the panel beside it.
//!
//! What stands square to the flange passes through its metal in one constant section, so a notch of
//! that section, grown by the gap, is exact. The flange goes only as far as it hangs together
//! from its bend: a piece the notch cuts off is left out. Any other wall it runs through (one that
//! leans, or a notch that would cut into the flange's bend) is named in a warning, and the flange
//! is built as it is drawn. What a panel at the flange's own corner does is not looked at here.

use scx_num::extent3d::Extent3d;
use solidcraft_feature_sheet_metal::{Bend, Bent, Development, Fold, JointKind, Lap, Rigid3, Surface};
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::sheet_section::{SectionPiece, bend_line, clearance, flat_piece, panel_band, ring_piece, through_slab};
use solidcraft_kernel::{BoolOp, planar_regions_boolean};
use solidcraft_values::{Plane, Region2, Vec2, Vec3};

use crate::scx_values::xp;
use crate::sheet::{FlatWork, MIN_CORNER_GAP};
use crate::sheet_surface::{Piece, RegionOrigins, Regions, boolean_past_holes, pieces, planar_union};
use crate::sheet_surface_features::{area, band, bent_box, edges_on, extent, half};
use crate::sheet_surface_sides::unless_stopped;
use crate::{DocError, Result, SurfaceSheet};

/// Two pieces that overlap by no more than this (mm) only touch.
const TOUCH: f64 = 1e-6;
/// How near the planar booleans take two points for one (mm).
const NEAR: f64 = 1e-9;

/// What stands in a flange's way, seen from it.
struct InTheWay {
    /// The wall it is, or is the bend of.
    wall: usize,
    /// The panels it is joined to: a bend's two, or the wall itself.
    joined: [usize; 2],
    section: SectionPiece,
    /// Whether the sheet runs on past each end of the section to a panel beside the flange, which
    /// the corner keeps clear of it.
    settled: [bool; 2],
}

/// A sheet laid out and folded.
struct Folded {
    dev: Development,
    fold: Fold,
}

impl Folded {
    fn of(sheet: &SurfaceSheet) -> Result<Folded> {
        let dev = sheet.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let fold = crate::sheet_surface_convert::fold_onto(&sheet.sheet, &dev, &sheet.places)?;
        Ok(Folded { dev, fold })
    }

    fn place(&self, i: usize) -> Option<Rigid3> {
        self.fold.places.get(i).copied().flatten()
    }

    fn bent(&self, joint: usize) -> Option<Bent> {
        self.fold.bends.get(joint).copied().flatten()
    }

    /// A piece of panel `i` in the flat, in the panel's own chart.
    fn own(&self, i: usize, flat: &Region2) -> Option<Region2> {
        Some(self.dev.placements.get(i).copied().flatten()?.inverse().region(flat))
    }

    /// The box in space round panel `i`, `t` thick.
    fn panel_box(&self, i: usize, t: f64) -> Option<Aabb3> {
        let (place, flat) = (self.place(i)?, self.dev.panels.get(i)?.as_ref()?);
        Some(slab_box(&place, &self.own(i, &flat.region)?, t))
    }
}

fn slab_box(place: &Rigid3, own: &Region2, t: f64) -> Aabb3 {
    let face = |z: f64| crate::sheet_surface_cuts::loop_box_in(&own.outer, |p| place.point(p.extend(z)));
    face(0.0).union(&face(t))
}

/// Whether what the two boxes hold may share more than a touch: along no axis do they overlap by
/// less than [`TOUCH`]. A box inside the other counts, also one that lies against a face of it from
/// inside. A box that is empty or not finite says nothing, so it counts too.
fn may_share(a: &Aabb3, b: &Aabb3) -> bool {
    let corners = |b: &Aabb3| Extent3d::from_corners(xp(b.min), xp(b.max));
    let (Some(a), Some(b)) = (corners(a), corners(b)) else { return true };
    // scx's boxes are disjoint where a gap wider than its allowance parts them: a gap of -TOUCH is
    // an overlap of TOUCH.
    !a.are_disjoint(&b, -TOUCH)
}

/// The metal the two regions share, where it is more than a touch.
fn shared(a: &[Region2], b: &Region2) -> Result<Vec<Region2>> {
    let mut out = planar_regions_boolean(a, std::slice::from_ref(b), BoolOp::Intersect, NEAR)?;
    out.retain(|r| crate::sheet_surface_features::width(r) > TOUCH);
    Ok(out)
}

impl SurfaceSheet {
    /// Cuts each flat flange of the bends `made` clear of the walls and bends of the sheet that
    /// stand square in its way past the panels beside it, and says which other walls it runs
    /// through. A flange that reaches none is left as it is.
    pub(crate) fn clear_of_walls(&mut self, made: &[usize]) -> Result<Vec<String>> {
        let mut notes = Vec::new();
        let mut folded = Folded::of(self)?;
        for &j in made {
            let (changed, said) = self.clear_flange(j, &folded)?;
            notes.extend(said);
            if changed {
                folded = Folded::of(self)?;
            }
        }
        Ok(notes)
    }

    /// [`SurfaceSheet::clear_of_walls`] for the flange of the bend `j`: whether it was cut, and
    /// what there is to say.
    fn clear_flange(&mut self, j: usize, folded: &Folded) -> Result<(bool, Vec<String>)> {
        let none = Ok((false, Vec::new()));
        let t = self.sheet.thickness;
        let Some(joint) = self.sheet.joints.get(j).cloned() else { return none };
        let JointKind::Bend(bend) = &joint.kind else { return none };
        let (p, f) = (joint.a.panel, joint.b.panel);
        let flat = |i: usize| matches!(self.sheet.panels.get(i).map(|x| &x.surface), Some(Surface::Plane));
        let (Some(view), Some(reach), true) = (folded.place(f), folded.panel_box(f, t), flat(f)) else { return none };
        let near = |b: &Aabb3| may_share(&reach, b);
        let touches = |x: usize, y: usize| self.sheet.joints.iter().any(|q| (q.a.panel == x && q.b.panel == y) || (q.a.panel == y && q.b.panel == x));
        // A panel beside the flange (on its own panel, or closed against it) and that panel's bend
        // are the corner's to settle.
        let beside = |i: usize| i == p || i == f || touches(i, p) || touches(i, f);
        // The boxes first: nearly every flange reaches nothing, and is done here.
        let bends: Vec<usize> = (0..folded.dev.zones.len())
            .filter(|&z| {
                folded.dev.zones.get(z).is_some_and(|zone| {
                    let own = zone.joint == j || zone.panels.contains(&f) || zone.panels.contains(&p);
                    !own && folded.bent(zone.joint).is_some_and(|bent| near(&bent_box(&bent, &zone.region, t, |p| p)))
                })
            })
            .collect();
        let reaches = |i: usize| folded.panel_box(i, t).is_some_and(|b| near(&b));
        // A wall that only touches the flange, or stands just off it, counts too where the bend it
        // runs on from is reached: a notch round the bend keeps its gap from the wall as well.
        let runs_on = |i: usize| bends.iter().filter_map(|&z| folded.dev.zones.get(z)).any(|zone| zone.panels.contains(&i));
        let walls: Vec<usize> = (0..self.sheet.panels.len()).filter(|&i| flat(i) && !beside(i)).filter(|&i| reaches(i) || runs_on(i)).collect();
        if walls.is_empty() && bends.is_empty() {
            return none;
        }
        let laid = pieces(&folded.dev, &[], &[], &mut FlatWork::new())?.geometry;
        let metal_of = |i: usize| -> Vec<Region2> {
            laid.iter()
                .filter(|(piece, _)| matches!(*piece, Piece::Panel(q) | Piece::Tab(_, q) if q == i))
                .filter_map(|(_, r)| folded.own(i, r))
                .collect()
        };
        let mut metal = metal_of(f);
        let mut seen = Vec::new();
        let mut leaning = Vec::new();
        for &i in &walls {
            let Some(place) = folded.place(i) else { continue };
            let Some((n, from, to)) = panel_band(&view, &place, t) else {
                if reaches(i) {
                    leaning.push(i);
                }
                continue;
            };
            for own in metal_of(i) {
                for part in band(&own, n, from, to)? {
                    let (lo, hi) = extent(&part, n);
                    if hi - lo > TOUCH {
                        let section = flat_piece(&view, &place, n.perp(), extent(&part, n.perp()), t);
                        seen.push(InTheWay { wall: i, joined: [i, i], section, settled: [false; 2] });
                    }
                }
            }
        }
        for &z in &bends {
            let Some(zone) = folded.dev.zones.get(z) else { continue };
            let Some(bent) = folded.bent(zone.joint) else { continue };
            let [a, b] = zone.panels;
            let wall = if beside(b) { a } else { b };
            for (_, region) in laid.iter().filter(|(piece, _)| *piece == Piece::Zone(z)) {
                for (section, whole) in bend_sections(&view, &bent, region, t)? {
                    seen.push(InTheWay { wall, joined: [a, b], section, settled: [whole[0] && beside(a), whole[1] && beside(b)] });
                }
            }
        }
        let mut hits = Vec::new();
        for (k, x) in seen.iter().enumerate() {
            let common = shared(&metal, &x.section.outline())?;
            if let Some(r) = common.first() {
                hits.push((k, crate::sheet_surface_cuts::loop_box(&r.outer).center()));
            }
        }
        // The point of the flange's metal over `at` in its chart, half way through it.
        let point = |at: Vec2| view.point(at.extend(t / 2.0));
        let mut through: Vec<(usize, Vec3)> = Vec::new();
        let mut changed = false;
        if !hits.is_empty() {
            let reached: Vec<usize> = hits.iter().map(|h| h.0).collect();
            let tools = self.notch(f, &seen, &reached);
            let wall = reached.first().and_then(|&k| seen.get(k)).map(|x| x.wall);
            if let Some((region, origins)) = self.notched(j, bend, tools, wall)? {
                metal = planar_regions_boolean(&metal, std::slice::from_ref(&region), BoolOp::Intersect, NEAR)?;
                self.set_panel_region(f, region, origins)?;
                changed = true;
            }
        }
        if !changed {
            through.extend(hits.iter().filter_map(|&(k, at)| Some((seen.get(k)?.wall, point(at)))));
        }
        for i in leaning {
            if let Some(at) = self.solid_crossing(&view, &metal, folded.place(i), &metal_of(i))? {
                through.push((i, at));
            }
        }
        let mut told = Vec::new();
        let mut notes = Vec::new();
        for (wall, at) in through {
            if told.contains(&wall) {
                continue;
            }
            told.push(wall);
            notes.push(crate::kernel::warned_at(
                format!(
                    "the flange runs through the wall {} at ({:.3}, {:.3}, {:.3}): make it lower, or put it outside",
                    self.wall_name(Some(wall)),
                    at.x,
                    at.y,
                    at.z
                ),
                crate::kernel::failure::location::Site::point(at),
            ));
        }
        Ok((changed, notes))
    }

    /// What flange `f` leaves out to keep clear of the pieces `hit` of `seen`, and of those the
    /// sheet runs on to from them, each with the gap `f` keeps from the panel beside it.
    fn notch(&self, f: usize, seen: &[InTheWay], hit: &[usize]) -> Vec<Region2> {
        let mut chain: Vec<usize> = hit.to_vec();
        let mut next = 0;
        while let Some(from) = chain.get(next).and_then(|&k| seen.get(k)) {
            for (k, x) in seen.iter().enumerate() {
                if !chain.contains(&k) && x.section.meets(&from.section) {
                    chain.push(k);
                }
            }
            next += 1;
        }
        let sections: Vec<SectionPiece> = seen.iter().map(|x| x.section).collect();
        let gap = self.gap_beside(f, chain.iter().filter_map(|&k| seen.get(k)).flat_map(|x| x.joined));
        chain.iter().filter_map(|&k| seen.get(k)).flat_map(|x| clearance(&x.section, &sections, x.settled, gap)).collect()
    }

    /// The gap flange `f` keeps from the panel beside it: the corner's it closes with one of
    /// `panels` (a Corner Join's own, where one set it), else the rule's. A mitre's gap is split by
    /// the plane half way between the two, which keeps a flange square to the panel 1/√2 of it off.
    fn gap_beside(&self, f: usize, panels: impl Iterator<Item = usize>) -> f64 {
        let panels: Vec<usize> = panels.collect();
        let lap = self.sheet.joints.iter().find_map(|q| match &q.kind {
            JointKind::Rip(rip) if (q.a.panel == f && panels.contains(&q.b.panel)) || (q.b.panel == f && panels.contains(&q.a.panel)) => {
                Some(rip.lap)
            }
            _ => None,
        });
        let gap = match lap {
            Some(Lap::Overlap { gap, .. }) => gap,
            Some(Lap::Miter { gap }) => gap * std::f64::consts::FRAC_1_SQRT_2,
            Some(Lap::Cut(..)) | None => self.reliefs.gap * std::f64::consts::FRAC_1_SQRT_2,
        };
        gap.max(MIN_CORNER_GAP)
    }

    /// The region of the flange of bend `j` less `tools`, as far as it hangs together from its
    /// bend. `None` where the notch would leave part of the bend with no flange past it; refused
    /// where it leaves none at all, naming `wall`.
    fn notched(&self, j: usize, bend: &Bend, tools: Vec<Region2>, wall: Option<usize>) -> Result<Option<(Region2, RegionOrigins)>> {
        let Some(on) = self.sheet.joints.get(j).map(|x| x.b) else { return Ok(None) };
        let Some(region) = self.sheet.panels.get(on.panel).map(|x| x.region.clone()) else { return Ok(None) };
        // The flange proper starts at the bend's tangent line, `level` along `into`.
        let into = -on.dir.perp();
        let (level, stretch) = bend_line(on.origin, on.dir, into, bend.setback(self.sheet.thickness), bend.length);
        let mut clipped = Vec::new();
        for tool in tools {
            clipped.extend(half(&tool, into, level)?);
        }
        if clipped.is_empty() {
            return Ok(None);
        }
        let mut work = FlatWork::new();
        let tools = planar_union(Regions::unknown(clipped), &mut work)?;
        let left = boolean_past_holes(
            std::slice::from_ref(&region),
            &tools.geometry,
            BoolOp::Cut,
            &[self.panel_origins(on.panel)],
            &tools.origins,
            &mut work,
        )?;
        // The strip the bend's zone takes is whole, so the piece that starts nearest the anchor
        // is the one that hangs from the bend.
        let kept = left.geometry.into_iter().zip(left.origins).min_by(|a, b| extent(&a.0, into).0.total_cmp(&extent(&b.0, into).0));
        let Some((kept, origins)) = kept else { return Ok(None) };
        // How much of the bend's length has flange past it.
        let held = |r: &Region2| -> Result<f64> {
            let past = half(r, into, level)?;
            let runs = past.iter().flat_map(|x| edges_on(x, (into, on.dir), level, TOUCH));
            Ok(runs.map(|(lo, hi)| (hi.min(stretch.1) - lo.max(stretch.0)).max(0.0)).sum())
        };
        if area(&half(&kept, into, level)?) <= TOUCH * bend.length {
            return Err(DocError::Invalid(format!(
                "the wall {} stands in the flange's way and leaves nothing of it past its bend: put the flange outside, or end the wall short of it",
                self.wall_name(wall)
            )));
        }
        if held(&kept)? < held(&region)? - TOUCH {
            return Ok(None);
        }
        Ok(Some((kept, origins)))
    }

    fn wall_name(&self, wall: Option<usize>) -> &str {
        wall.and_then(|i| self.sheet.panels.get(i)).map_or("past it", |x| x.name.as_str())
    }

    /// Where the flange's `metal`, in the frame `view`, and a wall's not square to it, in the
    /// frame `place`, run through each other. `None` too where the solids can't tell; only a stopped
    /// evaluation fails.
    fn solid_crossing(&self, view: &Rigid3, metal: &[Region2], place: Option<Rigid3>, wall: &[Region2]) -> Result<Option<Vec3>> {
        let t = self.sheet.thickness;
        let solid = |at: &Rigid3, regions: &[Region2]| -> Result<Option<_>> {
            let Some(plane) = Plane::new(at.shift, at.x, at.y) else { return Ok(None) };
            unless_stopped(solidcraft_kernel::extrude_planar_regions(&plane, regions, 0.0, t).map_err(DocError::from))
        };
        let Some(place) = place else { return Ok(None) };
        let (Some(metal), Some(wall)) = (solid(view, metal)?, solid(&place, wall)?) else { return Ok(None) };
        let common = unless_stopped(solidcraft_kernel::boolean(&metal, &wall, BoolOp::Intersect).map_err(DocError::from))?;
        let Some(common) = common.flatten() else { return Ok(None) };
        let mass = unless_stopped(solidcraft_kernel::measure_mass(&common).map_err(DocError::from))?;
        Ok(mass.filter(|m| m.volume > TOUCH * t).map(|m| m.centroid))
    }
}

/// The sections of a bend's zone `region` (in the flat, which `bent` folds) in the slab of `view`:
/// none for a bend whose axis is not square to it. With each, whether it starts and ends where the
/// bend does, at its first and at its second panel.
fn bend_sections(view: &Rigid3, bent: &Bent, region: &Region2, t: f64) -> Result<Vec<(SectionPiece, [bool; 2])>> {
    let mut out = Vec::new();
    // Lengths along the bend are counted from its joint's origin.
    let foot = bent.at(0.0, 0.0, 0.0);
    let Some(first) = through_slab(view, foot, bent.at(1.0, 0.0, 0.0) - foot, t) else { return Ok(out) };
    let (axis, _) = bent.axis();
    let along = bent.flat_way();
    let origin = -bent.wrapped(Vec2::ZERO).0;
    for part in band(region, along, origin + first.0, origin + first.1)? {
        let (lo, hi) = extent(&part, along);
        if hi - lo <= TOUCH {
            continue;
        }
        let across = along.perp();
        let (v0, v1) = extent(&part, across);
        let (a, b) = (bent.wrapped(across * v0).1, bent.wrapped(across * v1).1);
        // From the first panel's side to the second's.
        let (from, to) = (a.min(b), a.max(b));
        let whole = [from <= TOUCH, to >= bent.angle() - TOUCH];
        // The bend's own end where it runs that far: the flat's pieces are laid to a nanometre.
        let (from, to) = (if whole[0] { 0.0 } else { from }, if whole[1] { bent.angle() } else { to });
        let start = [0.0, t].map(|depth| bent.at(0.0, from, depth));
        let mid = bent.at(0.0, (from + to) / 2.0, 0.0);
        out.extend(ring_piece(view, axis, start, mid, to - from).map(|section| (section, whole)));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::may_share;
    use solidcraft_geom::Aabb3;
    use solidcraft_values::Vec3;

    fn bx(lo: [f64; 3], hi: [f64; 3]) -> Aabb3 {
        Aabb3 { min: Vec3::new(lo[0], lo[1], lo[2]), max: Vec3::new(hi[0], hi[1], hi[2]) }
    }

    /// The unit box, and one that spans `from..to` along `axis` and 0.2 to 0.8 along the others.
    fn pair(axis: usize, from: f64, to: f64) -> [Aabb3; 2] {
        let (mut lo, mut hi) = ([0.2; 3], [0.8; 3]);
        lo[axis] = from;
        hi[axis] = to;
        [bx([0.0; 3], [1.0; 3]), bx(lo, hi)]
    }

    /// Boxes that overlap by no more than a touch (1e-6 mm) along one axis only touch there; one
    /// that holds the other along every axis is kept however thin it is.
    #[test]
    fn boxes_that_overlap_less_than_the_tolerance_along_an_axis_cannot_penetrate() {
        for (from, reaches) in [(1.5, false), (1.0, false), (1.0 - 1e-7, false), (1.0 - 1e-5, true), (0.5, true)] {
            for axis in 0..3 {
                let [unit, other] = pair(axis, from, from + 1.0);
                assert_eq!(may_share(&unit, &other), reaches, "{from} along {axis}");
                assert_eq!(may_share(&other, &unit), reaches, "{from} along {axis}, the other way");
            }
        }
        let [unit, thin] = pair(0, 0.5, 0.5 + 1e-8);
        assert!(may_share(&unit, &thin) && may_share(&thin, &unit));
    }

    /// A wall inside a flange's box is looked at, also where it lies against one of the box's faces
    /// from inside: it overlaps by its whole thickness there.
    #[test]
    fn a_box_inside_at_a_face_may_share() {
        for axis in 0..3 {
            for (from, to) in [(0.9, 1.0), (0.0, 0.1), (1.0 - 1e-5, 1.0), (0.4, 0.6), (0.0, 1.0)] {
                let [unit, inside] = pair(axis, from, to);
                assert!(may_share(&unit, &inside) && may_share(&inside, &unit), "{from} to {to} along {axis}");
            }
        }
    }

    /// An empty box rules nothing out.
    #[test]
    fn an_empty_box_may_share() {
        let [unit, _] = pair(0, 0.0, 1.0);
        assert!(may_share(&unit, &Aabb3::EMPTY) && may_share(&Aabb3::EMPTY, &unit));
    }
}

//! Tab on a sheet made from surfaces (#8325, #6748): the closed profiles of a sketch on a flat
//! panel's face join that panel's outline, in the panel's chart, through the thickness. It is a
//! change of the panel's outline, and of the sheet's cuts across joints where the tab fills what
//! they took (#22259): the panel lays flat with it, the flat pattern and the DXF follow, and no
//! joint changes.

use cad_geom::profile::total_area as area;
use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_feature_sheet_metal::{Cut, Development, JointKind, Rigid3, Surface};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::BoolOp;

use crate::sheet::{FlatWork, TAB_ADDS_NOTHING, TAB_APART, TAB_CUT_AWAY, TAB_IN_BEND, TAB_OFF_SHEET, TAB_OVERLAPS, TAB_PAST_BEND, TAB_SEVERAL};
use crate::sheet_surface::{Piece, RegionOrigins, compose_regions};
use crate::sheet_surface_features::PieceMetal;
use crate::{DocError, Result, SurfaceSheet};

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(DocError::Invalid(msg.into()))
}

/// The largest coordinate a tab's profile may reach, in mm: past it the planar booleans lose the
/// sheet's tolerance.
const FAR: f64 = 1e7;

fn profile_in_range(r: &Region2) -> bool {
    let finite = |p: Vec2| p.is_finite() && p.x.abs() < FAR && p.y.abs() < FAR;
    r.loops().all(|l| (&l.polyline(1e-3)).into_iter().all(|p| finite(*p)))
}

fn finite_plane(plane: &Plane) -> bool {
    [plane.origin, plane.x, plane.y].into_iter().all(Vec3::is_finite)
}

/// `r` with its outer loop counter-clockwise and its holes clockwise.
fn oriented(r: Region2) -> Region2 {
    Region2 { outer: r.outer.ccw(), holes: r.holes.iter().map(|h| h.ccw().reversed()).collect() }
}

impl SurfaceSheet {
    /// Resolve all selected faces before changing any panel. A tall face on
    /// another flange can share a support plane, but not the same free edge.
    /// Return the staged sheet and expected blank area increase for the caller
    /// to check during its single rebuild. If the sheet cannot take the
    /// whole extension, leave the original sheet for the ordinary Join.
    pub(crate) fn join_rims(
        &self,
        panels: &[(usize, Rigid3, Region2)],
        plane: &Plane,
        span: (f64, f64),
        regions: &[Region2],
    ) -> Result<Option<(Self, f64)>> {
        if !span.0.is_finite() || !span.1.is_finite() || !finite_plane(plane) {
            return err("Press Pull needs a finite distance and face plane.");
        }
        let mut strips = std::collections::BTreeMap::<usize, Vec<_>>::new();
        for face in regions {
            let mut matches = panels.iter().filter_map(|(p, frame, own)| {
                solidcraft_feature_sheet_metal::route::rim_strip(face, plane, span, frame, self.thickness, own).map(|strip| (*p, strip))
            });
            let Some((p, strip)) = matches.next() else { return Ok(None) };
            // The panel chart can run out of range even for a valid extrusion distance.
            if matches.next().is_some() || !profile_in_range(&strip.region) {
                return Ok(None);
            }
            strips.entry(p).or_default().push(strip);
        }
        if strips.is_empty() {
            return Ok(None);
        }
        let mut out = self.clone();
        // Check clearance in the folded part even when the edit was made unfolded.
        out.unfolded = false;
        let mut added = 0.0;
        for (p, extensions) in strips {
            let mut profiles = Vec::with_capacity(extensions.len());
            for strip in extensions {
                out.carry_rim_lines(p, &strip);
                added += strip.area;
                profiles.push(strip.region);
            }
            if out.tab_on(p, &profiles).is_err() {
                return Ok(None);
            }
        }
        if out.sheet.cuts != self.sheet.cuts {
            return Ok(None);
        }
        out.unfolded = self.unfolded;
        Ok(Some((out, added)))
    }

    /// A tab: the closed `regions` of a sketch in `plane` join the flat panel whose face (either
    /// side) the plane lies in, through the thickness. Where the plane lies in the faces of several
    /// panels, the one panel that takes them; which is never a matter of the panels' order, so a
    /// tab more than one would take is refused. Returns that panel's index; an error leaves the
    /// sheet as it was.
    pub fn add_tab(&mut self, plane: &Plane, regions: &[Region2]) -> Result<usize> {
        if self.unfolded {
            return err("refold the sheet before adding a tab");
        }
        if regions.is_empty() {
            return err("the tab needs a closed profile");
        }
        if !regions.iter().all(profile_in_range) || !finite_plane(plane) {
            return err(TAB_OFF_SHEET);
        }
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let frames = crate::sheet_surface_cuts::frames(self, &dev)?;
        let t = self.thickness;
        let mut first = None;
        let mut took: Vec<(usize, SurfaceSheet)> = Vec::new();
        for (i, (panel, frame)) in self.sheet.panels.iter().zip(&frames).enumerate() {
            let (Surface::Plane, Some(frame)) = (&panel.surface, frame) else { continue };
            let z = (plane.origin - frame.shift).dot(frame.z);
            if frame.z.cross(plane.normal()).len() > 1e-6 || !(z.abs() < 1e-6 || (z - t).abs() < 1e-6) {
                continue;
            }
            // The profile in the panel's chart.
            let back = frame.inverse();
            let map = |p: Vec2| {
                let q = back.point(plane.to_world(p));
                Vec2::new(q.x, q.y)
            };
            let profile: Vec<Region2> = regions.iter().map(|r| oriented(crate::sheet_surface_convert::rigid_region(r, map))).collect();
            let mut work = self.clone();
            match work.tab_on(i, &profile) {
                Ok(()) => took.push((i, work)),
                Err(e) => {
                    first.get_or_insert(e);
                }
            }
        }
        match <[(usize, SurfaceSheet); 1]>::try_from(took) {
            Ok([(i, work)]) => {
                *self = work;
                Ok(i)
            }
            Err(took) if !took.is_empty() => err(TAB_SEVERAL),
            Err(_) => Err(first.unwrap_or_else(|| DocError::Invalid(TAB_OFF_SHEET.into()))),
        }
    }

    /// Joins `profile` (panel `i`'s chart) to panel `i`'s outline. Where it meets the sheet's
    /// cuts across joints (see [`Cut`]), it also gives back what they took there, as it fills a
    /// hole cut inside its panel (see [`Self::fill_cuts`]), or it is refused, with the reason.
    /// Before tabs could fill such cuts, a tab over one joined the outline and the cut kept what
    /// it took under the tab, without saying so. So a saved design with such a tab rebuilds
    /// differently: where the tab can fill the cut, with that material too (a tab over a cut at a
    /// bend's end: +140 mm3 before, +190 now); where it cannot, refused, not built with part of
    /// it missing.
    fn tab_on(&mut self, i: usize, profile: &[Region2]) -> Result<()> {
        let region = self.sheet.panels.get(i).map(|p| p.region.clone()).ok_or_else(|| DocError::Invalid("tab".into()))?;
        // The sheet's cuts across joints that the profile meets, each in panel `i`'s chart:
        // through the flat, where every panel's chart has its place.
        let dev = if self.sheet.cuts.is_empty() { None } else { Some(self.develop().map_err(|e| DocError::Invalid(e.to_string()))?) };
        let mut met: Vec<(usize, Region2)> = Vec::new();
        if let Some((dev, back)) = dev.as_ref().and_then(|d| Some((d, d.placements.get(i).copied().flatten()?.inverse()))) {
            for (k, c) in self.sheet.cuts.iter().enumerate() {
                // Every cut's panel has its place: the development refuses a sheet with a cut on
                // a panel it does not lay out.
                let Some(there) = dev.placements.get(c.panel).copied().flatten() else { continue };
                let cut = there.then(&back).region(&c.region);
                let inside = solidcraft_kernel::planar_regions_boolean(profile, std::slice::from_ref(&cut), BoolOp::Intersect, 1e-9)?;
                if area(&inside) > 1e-6 {
                    met.push((k, cut));
                }
            }
        }
        // The panel's bends: each runs along a line of its chart, the panel's material on one
        // side (an `a` anchor's on its left, a `b` anchor's on its right, see
        // [`solidcraft_feature_sheet_metal::Anchor`]). Across a bend line, along its length, is the
        // bend's zone: no part of this panel. Rips and seams have no bend zone (a tab extending
        // across a closed-corner rip is checked in 3D by `clear_folded` and in the flat by
        // `flat_apart` / `cut_by_rips`, #34870). These are the strips across bends, along what
        // `cuts` (panel `i`'s chart) leave of each bend: where a cut took a bend away, the tab
        // may fill the gap (see [`Self::fill_cuts`], which checks what it fills).
        let reach = {
            let b = region.outer.polyline(1e-3).bounds();
            let p = profile.iter().map(|r| r.outer.polyline(1e-3).bounds()).fold(b, |x, y| x.union(&y));
            (p.size().len() + p.min.len() + p.max.len() + 1.0) * 4.0
        };
        let across = |cuts: &[Region2]| {
            let mut strips = Vec::new();
            for joint in &self.sheet.joints {
                let JointKind::Bend(b) = &joint.kind else {
                    continue;
                };
                let length = b.length;
                for (an, away) in [(&joint.a, -1.0), (&joint.b, 1.0)] {
                    if an.panel != i {
                        continue;
                    }
                    let left = if !cuts.is_empty() { crate::sheet_surface_convert::left_along(an, length, cuts, 1e-6) } else { vec![(0.0, length)] };
                    let across = an.dir.perp() * away;
                    for (from, to) in left {
                        let (p, q) = (an.origin + an.dir * from, an.origin + an.dir * to);
                        strips.push(Region2 { outer: Loop2::polygon(&[p, q, q + across * reach, p + across * reach]).ccw(), holes: Vec::new() });
                    }
                }
            }
            strips
        };
        let whole = across(&[]);
        match dev.as_ref().filter(|_| !met.is_empty()) {
            None => self.join_outline(i, profile, &region, &whole),
            Some(dev) => {
                let met_cuts: Vec<Region2> = met.iter().map(|(_, c)| c.clone()).collect();
                self.fill_cuts(i, profile, &region, (&across(&met_cuts), &whole), dev, &met)
            }
        }
    }

    /// Joins `profile` (panel `i`'s chart) to panel `i`'s outline `region`, as it is: no part of
    /// it in the `strips` across the panel's joints (see [`Self::tab_on`]).
    fn join_outline(&mut self, i: usize, profile: &[Region2], region: &Region2, strips: &[Region2]) -> Result<()> {
        clear_of(profile, strips)?;
        let (one, origins) = joined(region, profile, self.panel_origins(i))?;
        let added = solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(&one), std::slice::from_ref(region), BoolOp::Cut, 1e-9)?;
        if area(&added) <= 1e-6 * area(std::slice::from_ref(region)).max(1.0) {
            return err(TAB_ADDS_NOTHING);
        }
        // Folded, what the tab adds must stay clear of the sheet's other pieces.
        let others = self.others(|piece| matches!(piece, Piece::Panel(p) if p == i));
        self.clear_folded(i, &added, &others)?;
        self.set_panel_region(i, one, origins)?;
        self.flat_apart(i, &added)
    }

    /// Flat, what the tab adds (`added`, panel `i`'s chart) runs onto no other piece of the sheet:
    /// the areas of what the flat's pieces cover of it add up to the area they cover together, as
    /// no two of them overlap there. An overlap the flat has elsewhere (two flanges whose bends run
    /// past each other's ends at a corner) was there before the tab, and is not the tab's.
    fn flat_apart(&self, i: usize, added: &[Region2]) -> Result<()> {
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let back = dev.placements.get(i).copied().flatten().ok_or_else(|| DocError::Invalid(TAB_OFF_SHEET.into()))?.inverse();
        let pieces = crate::sheet_surface::pieces(&dev, &[], &[], &mut FlatWork::new())?.geometry;
        let reach: Vec<_> = added.iter().map(|r| crate::sheet_surface_cuts::loop_box(&r.outer)).collect();
        let mut covered = Vec::new();
        for (_, r) in &pieces {
            let r = back.region(r);
            if crate::sheet_surface::boxes_clear(&crate::sheet_surface_cuts::loop_box(&r.outer), &reach) {
                continue;
            }
            covered.extend(solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(&r), added, BoolOp::Intersect, 1e-9)?);
        }
        let whole = crate::sheet_surface::planar_union(crate::sheet_surface::Regions::unknown(covered.clone()), &mut FlatWork::new())?.geometry;
        let all: f64 = pieces.iter().map(|(_, r)| r.area().abs()).sum();
        if (area(&covered) - area(&whole)).abs() > 1e-6 * all.max(1.0) {
            return err(TAB_OVERLAPS);
        }
        Ok(())
    }

    /// The sheet's pieces as they are now, folded, but those `mine` keeps out (see [`Others`]).
    fn others(&self, mine: impl Fn(Piece) -> bool) -> Others {
        let pieces: Vec<_> = self
            .piece_boxes_in_space()
            .map(|(_, boxes)| boxes)
            .unwrap_or_default()
            .into_iter()
            .filter(|(piece, _, _)| !piece.is_some_and(&mine))
            .map(|(piece, b, metal)| (b, piece, metal))
            .collect();
        let bent = pieces.iter().any(|(_, _, metal)| matches!(metal, PieceMetal::Bent(_)));
        let fold = bent.then(|| self.develop().ok()).flatten().and_then(|dev| {
            let fold = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places).ok()?;
            Some((dev, fold))
        });
        Others { pieces, fold }
    }

    /// Folded, `added` (panel `i`'s chart) must stay clear of the sheet's `others`. Where its box
    /// meets another piece's box (the body's coordinates) by more than the allowance across every
    /// direction, that piece's metal, where it is known (its slab, or a bend's zone as the bend
    /// folds it), must share no metal with the slab `added` makes that spans more than the
    /// allowance across every direction (a face on a face shares none): a box holds much that is
    /// not metal wherever a panel stands at a slant (a tab beside a slanted wall, #23742) and
    /// round every bend (a tab in the hollow inside one, #24365). A panel on a curved surface has
    /// only its box, and a meeting box refuses the tab.
    fn clear_folded(&self, i: usize, added: &[Region2], others: &Others) -> Result<()> {
        let t = self.thickness;
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let Some(frame) = crate::sheet_surface_cuts::frames(self, &dev)?.get(i).copied().flatten() else { return Ok(()) };
        let mut b = solidcraft_geom::Aabb3::EMPTY;
        for r in added {
            for p in &r.outer.polyline(1e-3) {
                for z in [0.0, t] {
                    b.add(frame.point(Vec3::new(p.x, p.y, z)));
                }
            }
        }
        let shrink = crate::sheet_surface_through::touch(t);
        let overlaps = |o: &solidcraft_geom::Aabb3| {
            let part = |lo: f64, hi: f64, olo: f64, ohi: f64| hi.min(ohi) - lo.max(olo) > shrink;
            part(b.min.x, b.max.x, o.min.x, o.max.x) && part(b.min.y, b.max.y, o.min.y, o.max.y) && part(b.min.z, b.max.z, o.min.z, o.max.z)
        };
        let slab_body = |frame: &Rigid3, regions: &[Region2]| {
            let plane = Plane::new(frame.shift, frame.x, frame.y).ok_or_else(|| DocError::Invalid(TAB_OVERLAPS.into()))?;
            Ok::<_, DocError>(solidcraft_kernel::extrude_planar_regions(&plane, regions, 0.0, t)?)
        };
        let mut tab = None;
        for (o, piece, metal) in &others.pieces {
            if !overlaps(o) {
                continue;
            }
            let theirs = match (metal, piece, &others.fold) {
                (PieceMetal::Slab(at, own), _, _) => slab_body(at, std::slice::from_ref(own))?,
                (PieceMetal::Bent(own), Some(piece), Some((dev, fold))) => {
                    let zone = [(*piece, own.clone())];
                    let source = crate::sheet_surface::PieceSource { geometry: &zone, origins: &[] };
                    match crate::sheet_surface_fold::solid(dev, fold, t, source, &[], &[], &mut FlatWork::new(), &|_, _| None) {
                        Ok((body, _)) => body,
                        Err(_) => return err(TAB_OVERLAPS),
                    }
                }
                _ => return err(TAB_OVERLAPS),
            };
            let tab = match &mut tab {
                Some(body) => &*body,
                None => &*tab.insert(slab_body(&frame, added)?),
            };
            if !matches!(crate::sheet_surface_through::shared(tab, &theirs, shrink), Ok(None)) {
                return err(TAB_OVERLAPS);
            }
        }
        Ok(())
    }

    /// The tab `profile` (panel `i`'s chart, outline `region`), which meets the sheet's cuts
    /// across joints `met` (each its place in the sheet's cuts and its region in panel `i`'s
    /// chart): each of those cuts loses what the profile covers of it, so that a tab fills what an
    /// earlier cut across a bend took, as it fills a hole cut inside its panel. What it gives back
    /// of a bend's zone rides flat with the panel, as a piece of zone the cuts leave joined to that
    /// panel only does (see [`crate::sheet_surface::Piece::Tab`]); the rest of the profile joins
    /// the outline. `strips` are the strips across the panel's joints (see [`Self::tab_on`]):
    /// along what the met cuts leave of each bend, where no part of the profile may lie, and along
    /// each whole joint, past which what the profile covers of a cut is given back to the cut's
    /// pieces only, never to the outline as well. The profile must touch or overlap the outline,
    /// as any tab's must. The flat it makes is checked against the one before, exactly, and
    /// refused unless:
    /// - what it joins touches material the panel has built (its own, or a piece of zone riding
    ///   with it): no part of it floats in a gap;
    /// - what it gives back ends before the far side of each bend it fills, and no other piece of
    ///   the flat changes: what it gives back must not bend with what is left of a bend, nor join
    ///   the next panel;
    /// - all of what it gives back rides with the panel, none of it cut away again;
    /// - it adds material;
    /// - folded, what it adds stays clear of the sheet's other pieces, and flat, no piece runs
    ///   onto another where it adds material (see [`Self::flat_apart`]).
    fn fill_cuts(
        &mut self,
        i: usize,
        profile: &[Region2],
        region: &Region2,
        strips: (&[Region2], &[Region2]),
        dev: &Development,
        met: &[(usize, Region2)],
    ) -> Result<()> {
        clear_of(profile, strips.0)?;
        let tiny = 1e-6 * area(std::slice::from_ref(&joined(region, profile, self.panel_origins(i))?.0)).max(1.0);
        let here = dev.placements.get(i).copied().flatten().ok_or_else(|| DocError::Invalid(TAB_OFF_SHEET.into()))?;
        let others = self.others(|piece| matches!(piece, Piece::Panel(p) | Piece::Tab(_, p) if p == i));
        let (riding, rest) = riding_with(dev, i)?;
        let before = crate::sheet_surface::planar_union(crate::sheet_surface::Regions::unknown(riding), &mut FlatWork::new())?.geometry;
        // The profile touches what the panel has built: no part of what it joins floats apart.
        let with = crate::sheet_surface::planar_union(
            crate::sheet_surface::Regions::unknown(before.iter().cloned().chain(profile.iter().cloned()).collect()),
            &mut FlatWork::new(),
        )?
        .geometry;
        for r in &with {
            let held = solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(r), &before, BoolOp::Intersect, 1e-9)?;
            if area(&held) <= tiny {
                return err(TAB_APART);
            }
        }
        let taken = crate::sheet_surface::planar_union(
            crate::sheet_surface::Regions::unknown(met.iter().map(|(_, c)| c.clone()).collect()),
            &mut FlatWork::new(),
        )?
        .geometry;
        let back = solidcraft_kernel::planar_regions_boolean(profile, &taken, BoolOp::Intersect, 1e-9)?;
        // What it gives back past a joint's line belongs to the pieces the cuts took it from:
        // the outline there would lie on them in the flat (past the trim, which ends a thickness
        // past the line, short of a bend's far side). A profile that runs on past what the cuts
        // took there lies on what is left past the line: it joins the outline whole, and the
        // checks below refuse it, as they refuse whatever runs past a cut.
        let past = solidcraft_kernel::planar_regions_boolean(&back, strips.1, BoolOp::Intersect, 1e-9)?;
        let outline =
            if area(&past) > tiny { solidcraft_kernel::planar_regions_boolean(profile, &past, BoolOp::Cut, 1e-9)? } else { profile.to_vec() };
        let (one, origins) = match outline.is_empty() {
            true => (region.clone(), self.panel_origins(i)),
            false => joined(region, &outline, self.panel_origins(i)).or_else(|_| joined(region, profile, self.panel_origins(i)))?,
        };
        // Past the far side of a bend it fills, what it gives back runs along the line where the
        // bend's other panel begins in the flat.
        for zone in &dev.zones {
            let far = match zone.panels {
                [a, _] if a == i => zone.far,
                [_, b] if b == i => zone.near,
                _ => continue,
            };
            if back.iter().any(|r| crate::sheet_surface::along(&here.region(r), far)) {
                return err(TAB_PAST_BEND);
            }
        }
        let mut cuts = Vec::with_capacity(self.sheet.cuts.len());
        for (k, c) in self.sheet.cuts.iter().enumerate() {
            let there = dev.placements.get(c.panel).copied().flatten();
            let (true, Some(there)) = (met.iter().any(|(m, _)| *m == k), there) else {
                cuts.push(c.clone());
                continue;
            };
            let onto = here.then(&there.inverse());
            let cover: Vec<Region2> = profile.iter().map(|r| oriented(onto.region(r))).collect();
            let left = solidcraft_kernel::planar_regions_boolean(std::slice::from_ref(&c.region), &cover, BoolOp::Cut, 1e-9)?;
            // What is left of the cut, however small, stays cut; only the booleans' slivers of no
            // width, where the profile's edge lies along the cut's, are none.
            cuts.extend(
                left.into_iter()
                    .map(oriented)
                    .filter(|r| crate::sheet_surface_features::width(r) > crate::sheet_surface_features::SLIVER)
                    .map(|r| Cut { panel: c.panel, region: r }),
            );
        }
        self.sheet.cuts = cuts;
        self.set_panel_region(i, one, origins)?;
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let (riding, rest_after) = riding_with(&dev, i)?;
        // No other piece changes.
        let changed = |past: bool| {
            rest.iter().chain(&rest_after).any(|(piece, _)| {
                let sum = |of: &[(Piece, f64)]| of.iter().filter(|(p, _)| p == piece).map(|(_, a)| a).sum::<f64>();
                matches!(piece, Piece::Zone(_)) != past && (sum(&rest) - sum(&rest_after)).abs() > tiny
            })
        };
        if changed(true) {
            return err(TAB_PAST_BEND);
        }
        if changed(false) {
            return err(TAB_IN_BEND);
        }
        // All it gives back rides with the panel.
        let after = crate::sheet_surface::planar_union(crate::sheet_surface::Regions::unknown(riding), &mut FlatWork::new())?.geometry;
        let lost = solidcraft_kernel::planar_regions_boolean(&back, &after, BoolOp::Cut, 1e-9)?;
        if area(&lost) > tiny {
            return err(TAB_CUT_AWAY);
        }
        let added = solidcraft_kernel::planar_regions_boolean(&after, &before, BoolOp::Cut, 1e-9)?;
        if area(&added) <= tiny {
            return err(TAB_ADDS_NOTHING);
        }
        self.clear_folded(i, &added, &others)?;
        self.flat_apart(i, &added)
    }
}

/// The sheet's other pieces, folded, as they were before the tab: each one's box in the body's
/// coordinates, its piece of the flat (`None` for a loose piece) and its metal (see
/// [`SurfaceSheet::piece_boxes_in_space`]); and, where a bend's zone is among them, the sheet's
/// development and its fold, which carry the zone into space.
struct Others {
    pieces: Vec<(solidcraft_geom::Aabb3, Option<Piece>, PieceMetal)>,
    fold: Option<(Development, solidcraft_feature_sheet_metal::Fold)>,
}

/// No part of `profile` lies in `strips`, the strips across its panel's joints (see
/// [`SurfaceSheet::tab_on`]).
fn clear_of(profile: &[Region2], strips: &[Region2]) -> Result<()> {
    for strip in strips {
        let inside = solidcraft_kernel::planar_regions_boolean(profile, std::slice::from_ref(strip), BoolOp::Intersect, 1e-9)?;
        if area(&inside) > 1e-6 {
            return err(TAB_IN_BEND);
        }
    }
    Ok(())
}

/// `region` joined with `profile`, which must make one region: the profile touches or overlaps
/// the outline.
fn joined(region: &Region2, profile: &[Region2], origin: RegionOrigins) -> Result<(Region2, RegionOrigins)> {
    let joined = compose_regions(
        solidcraft_kernel::planar_regions_boolean_with_history(std::slice::from_ref(region), profile, BoolOp::Union, 1e-9)?,
        &[origin],
        &[],
        &mut crate::sheet::FlatWork::new(),
    );
    let [one] = <[Region2; 1]>::try_from(joined.geometry).map_err(|_| DocError::Invalid(TAB_APART.into()))?;
    let origins = joined.origins.into_iter().next().unwrap_or_default();
    let origins = origins.oriented(!one.outer.is_ccw(), &one.holes.iter().map(Loop2::is_ccw).collect::<Vec<_>>());
    Ok((oriented(one), origins))
}

/// The pieces of `dev`'s flat that ride with panel `i` (its own and the pieces of zone left
/// joined to it only), in its chart; and the area of every other piece, by piece.
fn riding_with(dev: &Development, i: usize) -> Result<(Vec<Region2>, Vec<(Piece, f64)>)> {
    let back = dev.placements.get(i).copied().flatten().ok_or_else(|| DocError::Invalid(TAB_OFF_SHEET.into()))?.inverse();
    let mut riding = Vec::new();
    let mut rest: Vec<(Piece, f64)> = Vec::new();
    for (piece, r) in crate::sheet_surface::pieces(dev, &[], &[], &mut FlatWork::new())?.geometry {
        match piece {
            Piece::Panel(p) | Piece::Tab(_, p) if p == i => riding.push(back.region(&r)),
            _ => rest.push((piece, r.area().abs())),
        }
    }
    Ok((riding, rest))
}

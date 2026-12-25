//! A round across a flange gap changes each panel's own rim, with an
//! analytic arc on each side and the original rip continuing between them.
use crate::sheet_surface_features::lap_band;
use crate::{DocError, Result, SurfaceSheet};
use cad_geom::seam_round::{self, Rim};
use cad_values::{Seg2, Vec3};
use solidcraft_feature_sheet_metal::{JointKind, Lap, Rigid3, Surface};
use solidcraft_geom::prelude::*;
use std::collections::BTreeSet;

/// Two consecutive straight segments of a panel's outer loop. The seam
/// can run in either direction around the loop.
struct Side {
    panel: usize,
    seam: usize,
    rim: usize,
    to_tip: bool,
    line: Rim,
}

impl SurfaceSheet {
    fn gap_sides(&self, frames: &[Option<Rigid3>], joint: usize, end: usize, tol: f64) -> Option<[Side; 2]> {
        let j = self.sheet.joints.get(joint)?;
        let JointKind::Rip(rip) = &j.kind else { return None };
        if !matches!(rip.lap, Lap::Miter { gap } if gap > 0.0) || j.a.panel == j.b.panel {
            return None;
        }
        let side = |panel, first| {
            let p: &solidcraft_feature_sheet_metal::Panel = self.sheet.panels.get(panel)?;
            if p.surface != Surface::Plane {
                return None;
            }
            let inset = lap_band(rip, first, self.thickness)?.cut;
            let edge = if first { &rip.edges.0 } else { &rip.edges.1 };
            let (root, tip) = (*edge.get(1 - end)?, *edge.get(end)?);
            let segments = &p.region.outer.segs;
            let (seam, to_tip) = seam_round::seam_segment(segments, root, tip, tol)?;
            let rim = if to_tip { (seam + 1) % segments.len() } else { (seam + segments.len() - 1) % segments.len() };
            let Seg2::Line { a, b } = *segments.get(rim)? else { return None };
            let far = if to_tip { b } else { a };
            let line = Rim { frame: (*frames.get(panel)?)?, tip, root, far, inset };
            Some(Side { panel, seam, rim, to_tip, line })
        };
        Some([side(j.a.panel, true)?, side(j.b.panel, false)?])
    }

    /// The caller stages this sheet and only builds it after every pick succeeds.
    /// Return the pairs that grew and need checking against other panels.
    pub(crate) fn round_flange_gaps(&mut self, picks: &[Vec3], radius: f64, tol: f64) -> Result<Vec<[usize; 2]>> {
        if !(radius.is_finite() && radius > 0.0) || picks.is_empty() {
            return Err(DocError::Invalid("select a flange gap and enter a positive radius".into()));
        }
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let frames = crate::sheet_surface_cuts::frames(self, &dev)?;
        // The two thickness edges name one end. Resolve them all against the
        // unmodified body. A second corner can shorten a rim they share.
        let tol = tol.max(1e-6);
        let mut hits = vec![None; picks.len()];
        for j in 0..self.sheet.joints.len() {
            for end in 0..2 {
                let Some(sides) = self.gap_sides(&frames, j, end, tol) else { continue };
                let edges = sides.map(|side| side.line.pick_edge(self.thickness));
                for (&point, hit) in picks.iter().zip(&mut hits) {
                    if seam_round::hits_end(point, &edges, tol) && hit.replace((j, end)).is_some() {
                        return Err(DocError::Invalid("select a thickness edge belonging to just one flange gap".into()));
                    }
                }
            }
        }
        let selected = hits
            .into_iter()
            .collect::<Option<BTreeSet<_>>>()
            .ok_or_else(|| DocError::Invalid("select a thickness edge at the free end of a straight flange gap".into()))?;
        let sources = self.rip_origin_seeds();
        let mut grown = Vec::new();
        for (j, end) in selected {
            let sides = self
                .gap_sides(&frames, j, end, tol)
                .ok_or_else(|| DocError::Invalid("the selected rounds do not fit on the same flange rim".into()))?;
            if sides.iter().any(|side| {
                self.sheet.joints.iter().enumerate().any(|(other, joint)| {
                    other != j
                        && [joint.a, joint.b].iter().enumerate().any(|(index, a)| {
                            if a.panel != side.panel {
                                return false;
                            }
                            let length = match &joint.kind {
                                JointKind::Bend(bend) => Some(bend.length),
                                JointKind::Rip(rip) => lap_band(rip, index == 0, self.thickness).map(|band| band.length),
                                _ => None,
                            };
                            side.line.along(a.origin, a.dir, length, tol)
                        })
                })
            }) {
                return Err(DocError::Invalid("the flange gap must end at two free rims".into()));
            }
            let no_room = || DocError::Invalid("the radius must reach both rims and leave room before the next corner".into());
            let seam_round::Round { arcs, adds_material } = seam_round::round([sides[0].line, sides[1].line], radius).ok_or_else(no_room)?;
            // The panel can extend to the virtual sharp. Its bend trims say
            // where the metal actually ends after the rip has taken its gap.
            for (side, arc) in sides.iter().zip(&arcs) {
                let place = dev.placements.get(side.panel).copied().flatten().ok_or_else(no_room)?;
                let exposed = place.seg(&side.line.exposed_arc(arc).ok_or_else(no_room)?);
                for trim in dev.trims.iter().filter(|trim| trim.panel == side.panel) {
                    if crate::sheet_surface_cuts::reaches(&trim.region, &[exposed], tol).map_err(DocError::Invalid)? {
                        return Err(no_room());
                    }
                }
            }
            if adds_material {
                grown.push([sides[0].panel, sides[1].panel]);
            }
            for (side, arc) in sides.into_iter().zip(arcs) {
                self.install_rim_round(side, arc)?;
            }
            let joint = self.sheet.joints.get_mut(j).ok_or_else(|| DocError::Invalid("missing flange gap".into()))?;
            let JointKind::Rip(rip) = &mut joint.kind else { return Err(DocError::Invalid("missing rip".into())) };
            let ([a, b], [c, d]) = (rip.edges.0.as_mut_slice(), rip.edges.1.as_mut_slice()) else {
                return Err(DocError::Invalid("the flange gap must be straight".into()));
            };
            if end == 0 {
                *a = arcs[0].start();
                *c = arcs[1].start();
                joint.a.origin = *a;
                joint.b.origin = *c;
            } else {
                *b = arcs[0].start();
                *d = arcs[1].start();
            }
            rip.curves = (vec![Seg2::Line { a: *a, b: *b }], vec![Seg2::Line { a: *c, b: *d }]);
        }
        self.remember_rip_origins(&sources);
        Ok(grown)
    }

    fn install_rim_round(&mut self, side: Side, arc: Seg2) -> Result<()> {
        let mut origins = self.panel_origins(side.panel);
        let mut region = self.sheet.panels.get(side.panel).ok_or_else(|| DocError::Invalid("missing flange".into()))?.region.clone();
        let segs = &mut region.outer.segs;
        // Indices are from this exact loop. Only the new arc has no source.
        let (at, arc) = if side.to_tip {
            segs[side.seam] = Seg2::Line { a: side.line.root, b: arc.start() };
            segs[side.rim] = Seg2::Line { a: arc.end(), b: side.line.far };
            (side.seam + 1, arc)
        } else {
            segs[side.rim] = Seg2::Line { a: side.line.far, b: arc.end() };
            segs[side.seam] = Seg2::Line { a: arc.start(), b: side.line.root };
            (side.rim + 1, arc.reversed())
        };
        if origins.outer.len() == segs.len() {
            origins.outer.insert(at, None);
        }
        segs.insert(at, arc);
        self.set_panel_region(side.panel, region, origins)
    }
}

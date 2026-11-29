//! What a perforation field's holes take out of a sheet made from surfaces (#6748, #732). The
//! holes are not cut into the body: the sheet's physical properties take them off its measure.
//! A hole lies where its field's grid puts it on the developed flat, clear of the bends the sheet
//! had when the field was made (see [`SurfaceSheet::perforation_holes`]). On a flat panel it is a
//! cylinder through the thickness; a bend made after the field runs through it and bends it with
//! the sheet; a hole on a tab a cut left of a zone rides flat with the tab's panel. What each hole
//! takes out is solidcore's ([`solidcraft_develop::hole_masses`]): here the sheet's panels, their
//! material in the flat and its bends' zones are gathered for it, and its refusals are worded.

use solidcore_record::{Region2, Vec2};
use solidcraft_develop::prelude::*;
use solidcraft_develop::{HoleBend, HoleMass, HolePanel, HoleRefusal, Surface};

use crate::{DocError, Result, SurfaceSheet};

/// Every hole of `sk`'s perforation fields as what it takes out of the body, in the sheet's frame
/// at unit density. Refused: a field's numbers that make no grid, a hole on a roll, a hole two
/// bends reach, and one a bend's end runs through (not supported yet).
pub(crate) fn hole_masses(sk: &SurfaceSheet) -> Result<Vec<HoleMass>> {
    let invalid = || DocError::Invalid(format!("invalid perforation physical properties for `{}`", sk.body));
    let t = sk.thickness;
    if !(t.is_finite() && t > 0.0) {
        return Err(invalid());
    }
    // Each field's numbers before its grid is laid out: a pitch no wider than a hole makes none.
    let shown = sk.shown();
    for p in &shown.perforations {
        if !([p.diameter, p.pitch, p.margin].iter().all(|v| v.is_finite()) && p.diameter > 0.0 && p.pitch > p.diameter && p.margin >= 0.0) {
            return Err(invalid());
        }
    }
    // The holes in the flat as the sheet lays it out: the flat as it is read, mirrored back.
    let holes: Vec<(Vec2, f64)> = shown
        .perforations
        .iter()
        .flat_map(|p| shown.perforation_holes(p).into_iter().map(move |h| (Vec2::new(h.x, -h.y), p.diameter / 2.0)))
        .collect();
    if holes.is_empty() {
        return Ok(Vec::new());
    }
    let refused = |r: HoleRefusal| match r {
        HoleRefusal::Thickness | HoleRefusal::Hole | HoleRefusal::NoPanel => invalid(),
        HoleRefusal::OnRoll => DocError::Invalid(format!("not supported yet: perforation physical properties of a hole on a roll of `{}`", sk.body)),
        HoleRefusal::AcrossBendEnd => DocError::Invalid(format!("not supported yet: a perforation hole across the end of a bend of `{}`", sk.body)),
        HoleRefusal::TwoBends => DocError::Invalid(format!("not supported yet: a perforation hole two bends reach on `{}`", sk.body)),
        HoleRefusal::Unreadable => DocError::Invalid("a perforation hole in a bend can't be read".into()),
        HoleRefusal::NoVolume => DocError::Invalid("a perforation hole in a bend has no volume".into()),
    };
    // Laid out flat, the flat is one plane, the sheet's own flat frame (never a panel's, which a
    // cut can take away): every hole is a cylinder through it.
    if sk.unfolded {
        return solidcraft_develop::flat_hole_masses(&sk.flat, &holes, t).map_err(refused);
    }
    let dev = sk.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
    let fold = crate::sheet_surface_convert::fold_onto(&sk.sheet, &dev, &sk.places)?;
    let frames = crate::sheet_surface_cuts::frames(sk, &dev)?;
    let mut bends = Vec::with_capacity(dev.zones.len());
    for z in &dev.zones {
        let Some(bent) = fold.bends.get(z.joint).copied().flatten() else { continue };
        // The pieces the cuts left of the zone held by one panel: each runs along that panel's
        // tangent line, as the flat sorted them.
        let mut tabs = Vec::new();
        for tab in sk.bends.iter().filter(|b| b.joint == z.joint).flat_map(|b| &b.tabs) {
            let panel = match (crate::sheet_surface::along(tab, z.near), crate::sheet_surface::along(tab, z.far)) {
                (true, false) => z.panels[0],
                (false, true) => z.panels[1],
                _ => return Err(invalid()),
            };
            tabs.push((tab.clone(), panel));
        }
        bends.push(HoleBend { zone: z.clone(), bent, tabs });
    }
    // Each panel's material in the flat, and the loose pieces with the panels they lie in.
    let material: Vec<(usize, Region2)> = dev
        .panels
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.as_ref().map(|p| (i, p.region.clone())))
        .chain(sk.loose.iter().filter_map(|l| dev.placements.get(l.panel).copied().flatten().map(|at| (l.panel, at.region(&l.region)))))
        .collect();
    // Each panel: whether it lies on a plane, where its chart lies in space, and where the flat
    // lays the chart.
    let panels: Vec<HolePanel> = sk
        .sheet
        .panels
        .iter()
        .enumerate()
        .map(|(i, panel)| HolePanel {
            planar: panel.surface == Surface::Plane,
            place: frames.get(i).copied().flatten().zip(dev.placements.get(i).copied().flatten()),
        })
        .collect();
    solidcraft_develop::hole_masses(&panels, &material, &bends, &holes, t).map_err(refused)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use solidcore_record::{Loop2, Plane, Vec3};
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel::{BoolOp, boolean, extrude};

    use super::*;
    use crate::sheet::{BendReliefShape, PolyRegion, ReliefShape, SheetPerforation};
    use crate::sheet_surface_convert::{ConvertRule, SheetFaces, convert_surfaces};
    use crate::{IDENTITY, ModelBody};

    #[test]
    fn poly_region_matches_uncached_reference_and_bracket_holes_keep_their_volume() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let panel = Region2 {
            outer: rect(0.0, 0.0, 100.0, 60.0),
            holes: vec![Loop2::circle(Vec2::new(25.0, 30.0), 8.0).reversed(), Loop2::circle(Vec2::new(70.0, 25.0), 6.0).reversed()],
        };
        let cached = PolyRegion::from_region(&panel);
        for ix in -2..=52 {
            for iy in -2..=32 {
                let p = Vec2::new(ix as f64 * 2.0, iy as f64 * 2.0);
                assert_eq!(cached.contains(p), panel.contains(p), "point {p:?}");
            }
        }

        // Build a bent L-bracket with circular cutouts, attach a perforation field, and verify
        // `hole_masses` (solidcore's own tests check its zones' box early exit).
        let l_profile = Region2 {
            outer: Loop2::polygon(&[
                Vec2::new(0.0, 0.0),
                Vec2::new(80.0, 0.0),
                Vec2::new(80.0, 2.0),
                Vec2::new(2.0, 2.0),
                Vec2::new(2.0, 60.0),
                Vec2::new(0.0, 60.0),
            ]),
            holes: Vec::new(),
        };
        let mut solid = extrude(&Plane::XY, std::slice::from_ref(&l_profile), 0.0, 100.0).unwrap().remove(0);
        let horiz = Plane::new(Vec3::ZERO, Vec3::Z, Vec3::X).unwrap();
        let cutout = Region2 { outer: Loop2::circle(Vec2::new(50.0, 45.0), 8.0), holes: Vec::new() };
        let cutter = extrude(&horiz, std::slice::from_ref(&cutout), -5.0, 10.0).unwrap().remove(0);
        solid = boolean(&solid, &cutter, BoolOp::Cut).unwrap().unwrap();

        let mb = ModelBody::new("PerfBracket".into(), solid, 1);
        let rule = ConvertRule {
            thickness: 2.0,
            k_factor: 0.5,
            bend_radius: 2.0,
            gap: 0.1,
            corner_relief: ReliefShape::Notch,
            corner_relief_size: 1.0,
            relief_width: 1.0,
            relief_depth: 1.0,
            bend_relief: BendReliefShape::Rectangular,
        };
        let conv =
            convert_surfaces(&mb, &|_| Ok(rule), &[Vec3::new(0.0, 0.0, 50.0)], SheetFaces::Sheet { face: None, skip: &[] }, &[], false, &IDENTITY)
                .unwrap();
        let (mut sheet, _) = SurfaceSheet::converted("PerfBracket", "T1", &conv, 1).unwrap();
        let perf = SheetPerforation { feature: 10, diameter: 4.0, pitch: 10.0, margin: 3.0, square: true, from_right: false, outline: None };
        sheet.perforation_joints.push((10, sheet.sheet.joints.len()));
        sheet.perforations.push(perf.clone());

        let expected_holes = sheet.shown().perforation_holes(&perf).len();
        assert!(expected_holes > 20, "expected >20 perforation holes, got {expected_holes}");
        let masses = hole_masses(&sheet).unwrap();
        assert_eq!(masses.len(), expected_holes);
        let expected_vol = PI * 2.0 * 2.0 * 2.0;
        for m in &masses {
            assert!((m.volume - expected_vol).abs() < 1e-9, "volume {}", m.volume);
        }
    }
}

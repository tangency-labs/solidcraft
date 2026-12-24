//! What a perforation field's holes take out of a sheet made from surfaces (#6748, #732). The
//! holes are not cut into the body: the sheet's physical properties take them off its measure,
//! but those of a field cut into the solid (`cut: model`) that go through a flat panel, which the
//! body has ([`modelled_holes`]).
//! A hole lies where its field's grid puts it on the developed flat, clear of the bends the sheet
//! had when the field was made (see [`SurfaceSheet::perforation_holes`]). On a flat panel it is a
//! cylinder through the thickness; a bend made after the field runs through it and bends it with
//! the sheet; a hole on a tab a cut left of a zone rides flat with the tab's panel. What each hole
//! takes out, and which go into the solid, is solidcore's ([`solidcraft_feature_sheet_metal::hole_masses`],
//! [`solidcraft_feature_sheet_metal::cut_holes`]): here the sheet's panels, their material in the flat and its
//! bends' zones are gathered for it, and its refusals are worded.
//! Holes of two fields may overlap (a field left in the timeline, and one put over it): the metal
//! is gone once, so they take out their union ([`cad_geom::disk_union`]), those the solid has first.

use std::collections::HashSet;

use cad_geom::disk_union::{Disk, DiskShare, disk_shares};
use cad_values::{Loop2, Region2, Vec2};
use solidcraft_feature_sheet_metal::{Development, HoleBend, HoleMass, HolePanel, HoleRefusal, Surface};

use crate::{DocError, Result, SurfaceSheet};

/// The least margin of a perforation cut into the solid (mm): no hole touches an edge, a cut-out
/// or a bend's zone there.
pub(crate) const MODEL_MARGIN: f64 = 0.01;

/// The most holes one sheet's solid takes cut into it (#732). A round hole is two walls of four edges
/// and an edge on each cap, twelve edges as the faces use them, and the kernel's sew takes 500 000
/// (`solidcraft_kernel::sew`), with room left for the sheet's own faces.
pub(crate) const MAX_CUT_HOLES: usize = 40_000;

/// A hole of a perforation field cut into the solid (`cut: model`): the field's feature, the
/// hole's place in the field's grid, the flat panel it goes through, and its centre and outline
/// (a cut-out's loop, as solidcore gives it) in the developed flat.
#[derive(Clone, Debug)]
pub(crate) struct ModelledHole {
    pub(crate) feature: u64,
    pub(crate) index: usize,
    pub(crate) panel: usize,
    pub(crate) centre: Vec2,
    pub(crate) outline: Loop2,
}

/// The holes of `sk`'s fields that go into its solid (#732), in the flat of `dev`: each hole of a
/// field cut into the solid that lies in a flat panel's material clear of every bend's zone
/// (solidcore's [`solidcraft_feature_sheet_metal::cut_holes`] says which). One on a loose piece stays out, as
/// one on a bend does: the solid adds the piece whole after its panels. Refused: holes of two such
/// fields that meet, and one that meets a region of `keep_out` (a bead's footprint).
pub(crate) fn modelled_holes(sk: &SurfaceSheet, dev: &Development, keep_out: &[Region2]) -> Result<Vec<ModelledHole>> {
    if !sk.perforations.iter().any(|p| p.model) {
        return Ok(Vec::new());
    }
    let holes = flat_holes(sk);
    let (panels, material, bends) = hole_sheet(sk, dev, false)?;
    let asked: Vec<((Vec2, f64), u64, bool)> = holes.iter().map(|h| ((h.centre, h.radius), h.feature, h.model)).collect();
    let on = solidcraft_feature_sheet_metal::cut_holes(&panels, &material, &bends, &asked, keep_out).map_err(|r| refused(sk, r))?;
    let n = on.iter().filter(|p| p.is_some()).count();
    if n > MAX_CUT_HOLES {
        return Err(DocError::Invalid(format!(
            "the perforations cut into the solid of `{}` put {n} holes in it, more than one solid takes ({MAX_CUT_HOLES}): cut fewer into the solid, or leave a field in the flat pattern only (cut: annotate)",
            sk.body
        )));
    }
    Ok(holes
        .iter()
        .zip(on)
        .filter_map(|(h, on)| {
            let (panel, outline) = on?;
            Some(ModelledHole { feature: h.feature, index: h.index, panel, centre: h.centre, outline })
        })
        .collect())
}

/// A hole of a perforation field in the developed flat: its field, its place in the field's grid,
/// whether the field is cut into the solid, and its circle.
struct FlatHole {
    feature: u64,
    index: usize,
    model: bool,
    centre: Vec2,
    radius: f64,
}

/// Every hole of `sk`'s fields in the developed flat: the flat as it is read, mirrored back.
fn flat_holes(sk: &SurfaceSheet) -> Vec<FlatHole> {
    let shown = sk.shown();
    shown
        .perforations
        .iter()
        .flat_map(|p| {
            shown.perforation_holes(p).into_iter().enumerate().map(move |(index, h)| FlatHole {
                feature: p.feature,
                index,
                model: p.model,
                centre: Vec2::new(h.x, -h.y),
                radius: p.diameter / 2.0,
            })
        })
        .collect()
}

/// What each hole of `sk`'s fields answers for where they overlap, the holes in the solid (marked)
/// first. One field's holes are a pitch apart, wider than a hole, so they are whole.
fn shares(sk: &SurfaceSheet, holes: &[(Disk, bool)]) -> Vec<DiskShare> {
    match sk.perforations.len() {
        0 | 1 => vec![DiskShare::Whole; holes.len()],
        _ => disk_shares(holes),
    }
}

/// What a perforation field makes in the sheet's flat, each hole of the sheet once however many
/// fields have it (see [`SurfaceSheet::perforation_fields`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerforationField {
    /// Its holes' centres, but for those that are, or lie inside, another field's hole.
    pub holes: Vec<Vec2>,
    /// How many holes are left out for that.
    pub repeated: usize,
    /// The area its holes open, less what another field's holes open of it (mm²).
    pub open_area: f64,
}

/// `sk`'s fields in their order and what each makes, in `sk`'s own flat.
pub(crate) fn fields(sk: &SurfaceSheet) -> Vec<PerforationField> {
    let holes: Vec<Vec<Vec2>> = sk.perforations.iter().map(|p| sk.perforation_holes(p)).collect();
    let disks: Vec<(Disk, bool)> =
        sk.perforations.iter().zip(&holes).flat_map(|(p, holes)| holes.iter().map(|&c| ((c, p.diameter / 2.0), false))).collect();
    let mut shares = shares(sk, &disks).into_iter();
    sk.perforations
        .iter()
        .zip(holes)
        .map(|(p, holes)| {
            let mut field = PerforationField::default();
            let mut whole = 0usize;
            for (centre, share) in holes.into_iter().zip(shares.by_ref()) {
                match share {
                    DiskShare::Within => {
                        field.repeated += 1;
                        continue;
                    }
                    DiskShare::Whole => whole += 1,
                    DiskShare::Less(_) => field.open_area += share.area((centre, p.diameter / 2.0)),
                }
                field.holes.push(centre);
            }
            field.open_area += whole as f64 * DiskShare::Whole.area((Vec2::ZERO, p.diameter / 2.0));
            field
        })
        .collect()
}

/// What to say of `sk`'s last field when holes of it overlap holes of the fields before it, as when
/// Perforate is run again over a field left in the timeline: how many do, and whose they are. The
/// holes are where the measure and the flat pattern have them, in the flat as it is read: a field's
/// grid starts at its outline's lowest point there.
pub(crate) fn overlap_note(sk: &SurfaceSheet) -> Option<String> {
    if sk.perforations.len() < 2 {
        return None;
    }
    let shown = sk.shown();
    let (last, before) = shown.perforations.split_last()?;
    let disks = |p: &crate::sheet::SheetPerforation, fixed: bool| -> Vec<(Disk, bool)> {
        shown.perforation_holes(p).into_iter().map(|c| ((c, p.diameter / 2.0), fixed)).collect()
    };
    let own = disks(last, false);
    let overlapping = |fixed: Vec<(Disk, bool)>| {
        let n = fixed.len();
        let all: Vec<(Disk, bool)> = fixed.into_iter().chain(own.iter().copied()).collect();
        disk_shares(&all).into_iter().skip(n).filter(|share| *share != DiskShare::Whole).count()
    };
    let count = overlapping(before.iter().flat_map(|p| disks(p, true)).collect());
    if count == 0 {
        return None;
    }
    let mut met: Vec<String> = before.iter().filter(|p| overlapping(disks(p, true)) > 0).map(|p| format!("F{}", p.feature)).collect();
    met.dedup();
    Some(format!(
        "{count} of its {} holes overlap holes of an earlier perforation ({}): what they share is measured once, and a hole both have is in the flat pattern once; suppress the perforation you don't need",
        own.len(),
        met.join(", ")
    ))
}

/// Why `sk`'s holes have no masses or cannot go into its solid, worded.
fn refused(sk: &SurfaceSheet, r: HoleRefusal) -> DocError {
    match r {
        HoleRefusal::Thickness | HoleRefusal::Hole | HoleRefusal::NoPanel => {
            DocError::Invalid(format!("invalid perforation physical properties for `{}`", sk.body))
        }
        HoleRefusal::OnRoll => DocError::Invalid(format!("not supported yet: perforation physical properties of a hole on a roll of `{}`", sk.body)),
        HoleRefusal::AcrossBendEnd => DocError::Invalid(format!("not supported yet: a perforation hole across the end of a bend of `{}`", sk.body)),
        HoleRefusal::TwoBends => DocError::Invalid(format!("not supported yet: a perforation hole two bends reach on `{}`", sk.body)),
        HoleRefusal::Unreadable => DocError::Invalid("a perforation hole in a bend can't be read".into()),
        HoleRefusal::NoVolume => DocError::Invalid("a perforation hole in a bend has no volume".into()),
        HoleRefusal::Meet { fields: [a, b] } => {
            DocError::Invalid(format!("the perforations F{a} and F{b} are both cut into the solid and their holes meet: keep their fields apart"))
        }
        HoleRefusal::KeepOut { field } => {
            DocError::Invalid(format!("the perforation F{field} is cut into the solid and a hole of it meets a bead: keep the field off the bead"))
        }
    }
}

/// `sk`'s panels, their material in the flat of `dev` and its bends' zones, as solidcore takes
/// them for the holes: the panels' material, with the loose pieces where `loose` says (the
/// measure's, which has them all).
fn hole_sheet(sk: &SurfaceSheet, dev: &Development, loose: bool) -> Result<(Vec<HolePanel>, Vec<(usize, Region2)>, Vec<HoleBend>)> {
    let invalid = || DocError::Invalid(format!("invalid perforation physical properties for `{}`", sk.body));
    let fold = crate::sheet_surface_convert::fold_onto(&sk.sheet, dev, &sk.places)?;
    let frames = crate::sheet_surface_cuts::frames(sk, dev)?;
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
    let loose = sk.loose.iter().filter(|_| loose);
    let material: Vec<(usize, Region2)> = dev
        .panels
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.as_ref().map(|p| (i, p.region.clone())))
        .chain(loose.filter_map(|l| dev.placements.get(l.panel).copied().flatten().map(|at| (l.panel, at.region(&l.region)))))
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
    Ok((panels, material, bends))
}

/// Every hole of `sk`'s perforation fields as what it takes out of the body, in the sheet's frame
/// at unit density, but those the solid has ([`modelled_holes`]). Refused: a field's numbers that
/// make no grid, a hole on a roll, a hole two bends reach, and one a bend's end runs through (not
/// supported yet).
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
    let holes = flat_holes(sk);
    if holes.is_empty() {
        return Ok(Vec::new());
    }
    // Laid out flat with nothing cut into the solid, the sheet needs no development.
    let dev = match !sk.unfolded || holes.iter().any(|h| h.model) {
        true => Some(sk.develop().map_err(|e| DocError::Invalid(e.to_string()))?),
        false => None,
    };
    // The body has the holes cut into it: only the others come off its measure, and of those only
    // what the holes in the body, and one another, leave of them.
    let mut cut: HashSet<(u64, usize)> = HashSet::new();
    if let Some(dev) = dev.as_ref().filter(|_| holes.iter().any(|h| h.model)) {
        cut.extend(modelled_holes(sk, dev, &[])?.into_iter().map(|h| (h.feature, h.index)));
    }
    let disks: Vec<(Disk, bool)> = holes.iter().map(|h| ((h.centre, h.radius), cut.contains(&(h.feature, h.index)))).collect();
    let (circles, shares): (Vec<Disk>, Vec<DiskShare>) =
        disks.iter().zip(shares(sk, &disks)).filter(|((_, cut), _)| !cut).map(|((disk, _), share)| (*disk, share)).unzip();
    // Laid out flat, the flat is one plane, the sheet's own flat frame (never a panel's, which a
    // cut can take away): every hole is a cylinder through it.
    let masses = match dev.filter(|_| !sk.unfolded) {
        None => solidcraft_feature_sheet_metal::flat_hole_masses(&sk.flat, &circles, &shares, t),
        Some(dev) => {
            let (panels, material, bends) = hole_sheet(sk, &dev, true)?;
            solidcraft_feature_sheet_metal::hole_masses(&panels, &material, &bends, &circles, &shares, t)
        }
    };
    scaled(sk, masses.map_err(|r| refused(sk, r))?)
}

/// `masses`, scaled as Scale scaled the body since the sheet built it (see
/// [`SurfaceSheet::scaled`]). Refused: factors that differ, which turn a hole's round wall into
/// one with no exact area.
fn scaled(sk: &SurfaceSheet, mut masses: Vec<HoleMass>) -> Result<Vec<HoleMass>> {
    // Holes cut into the solid were scaled with it: nothing is left to scale or refuse.
    let Some(m) = sk.scaled.as_ref().filter(|_| !masses.is_empty()) else { return Ok(masses) };
    let k = m[0][0];
    let uniform = k.is_finite() && k > 0.0 && (0..3).all(|c| (0..3).all(|r| (m[c][r] - if c == r { k } else { 0.0 }).abs() <= 1e-9 * k));
    if !uniform {
        return Err(DocError::Invalid(format!(
            "not supported yet: perforation physical properties of `{}` under a scale whose factors differ",
            sk.body
        )));
    }
    for h in &mut masses {
        h.centroid = crate::apply_point(m, h.centroid);
        h.volume *= k * k * k;
        h.area *= k * k;
        for value in h.inertia.iter_mut().flatten() {
            *value *= k * k * k * k * k;
        }
    }
    Ok(masses)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use cad_values::{Plane, Vec3};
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
        let (mut sheet, _) = SurfaceSheet::converted("PerfBracket", "T1", &conv, 1, &crate::naming::face_names(&mb)).unwrap();
        let perf =
            SheetPerforation { feature: 10, diameter: 4.0, pitch: 10.0, margin: 3.0, square: true, from_right: false, outline: None, model: false };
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

    /// #732: a hole on a loose piece (one a cut parted from its panel, which stays where it was)
    /// stays out of the solid, which adds the piece whole after its panels: it stays in the flat
    /// pattern and comes off the measure, as a hole on a bend does.
    #[test]
    fn a_hole_on_a_loose_piece_stays_out_of_the_solid() {
        // A 100 x 60 x 1 plate with a 40 x 40 window, and in the window a loose 30 x 30 piece.
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let plate = Region2 { outer: rect(0.0, 0.0, 100.0, 60.0), holes: vec![rect(30.0, 10.0, 70.0, 50.0).reversed()] };
        let solid = extrude(&Plane::XY, std::slice::from_ref(&plate), 0.0, 1.0).unwrap().remove(0);
        let mb = ModelBody::new("Window".into(), solid, 1);
        let rule = ConvertRule {
            thickness: 1.0,
            k_factor: 0.5,
            bend_radius: 1.0,
            gap: 0.1,
            corner_relief: ReliefShape::Notch,
            corner_relief_size: 1.0,
            relief_width: 1.0,
            relief_depth: 1.0,
            bend_relief: BendReliefShape::Rectangular,
        };
        let conv = convert_surfaces(&mb, &|_| Ok(rule), &[], SheetFaces::Sheet { face: None, skip: &[] }, &[], false, &IDENTITY).unwrap();
        let (mut sheet, _) = SurfaceSheet::converted("Window", "T1", &conv, 1, &crate::naming::face_names(&mb)).unwrap();
        // The loose piece in the panel's chart, 5 inside the window's edges.
        let window = sheet.sheet.panels[0].region.holes[0].segs.iter().map(|g| g.point_at(0.0)).collect::<Vec<_>>();
        let lo = window.iter().fold(Vec2::new(f64::MAX, f64::MAX), |m, p| Vec2::new(m.x.min(p.x), m.y.min(p.y)));
        let hi = window.iter().fold(Vec2::new(f64::MIN, f64::MIN), |m, p| Vec2::new(m.x.max(p.x), m.y.max(p.y)));
        let piece = Region2 { outer: rect(lo.x + 5.0, lo.y + 5.0, hi.x - 5.0, hi.y - 5.0), holes: Vec::new() };
        let dev = sheet.develop().unwrap();
        let at = dev.placements[0].unwrap();
        let in_flat = at.region(&piece);
        sheet.loose.push(crate::Loose { panel: 0, region: piece });
        sheet.regions.push(in_flat.clone());
        let perf =
            SheetPerforation { feature: 10, diameter: 2.0, pitch: 5.0, margin: 1.0, square: true, from_right: false, outline: None, model: true };
        sheet.perforation_joints.push((10, sheet.sheet.joints.len()));
        sheet.perforations.push(perf);

        let all = flat_holes(&sheet);
        let on_piece = |c: Vec2| in_flat.contains(c);
        let loose = all.iter().filter(|h| on_piece(h.centre)).count();
        assert!(loose > 0, "the field reaches the loose piece");
        let cut = modelled_holes(&sheet, &dev, &[]).unwrap();
        assert_eq!(cut.len(), all.len() - loose, "every hole but the loose piece's in the solid");
        assert!(cut.iter().all(|h| !on_piece(h.centre)));
        assert_eq!(hole_masses(&sheet).unwrap().len(), loose, "the loose piece's holes come off the measure");
    }
}

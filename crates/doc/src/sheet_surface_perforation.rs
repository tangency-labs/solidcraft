//! What a perforation field's holes take out of a sheet made from surfaces (#6748, #732). The
//! holes are not cut into the body: the sheet's physical properties take them off its measure,
//! but those of a field cut into the solid (`cut: model`) that go through a flat panel, which the
//! body has ([`modelled_holes`]).
//! A hole lies where its field's grid puts it on the developed flat, clear of the bends the sheet
//! had when the field was made (see [`SurfaceSheet::perforation_holes`]). The grid's rows are laid
//! out from the panel the flat is taken from ([`SurfaceSheet::perforation_rows`]), so nothing made
//! later moves them on it. On a flat panel a hole is a cylinder through the thickness; a bend made
//! after the field runs through it and bends it with the sheet; a hole on a tab a cut left of a
//! zone rides flat with the tab's panel. What each hole takes out, and which go into the solid, is
//! solidcore's ([`solidcraft_feature_sheet_metal::hole_masses`],
//! [`solidcraft_feature_sheet_metal::cut_holes`]): here the sheet's panels, their material in the flat and its
//! bends' zones are gathered for it, and its refusals are worded.

use std::collections::HashSet;

use cad_values::{Loop2, Region2, Vec2};
use solidcraft_feature_sheet_metal::{Development, HoleBend, HoleMass, HolePanel, HoleRefusal, Rigid2, Rigid3, Surface};
use solidcraft_geom::Aabb2;

use crate::sheet::{PerforationRows, SheetPerforation};
use crate::{DocError, Result, SurfaceSheet};

impl SurfaceSheet {
    /// The corner of the panel the flat is taken from, its lower left as the flat is read: what the
    /// rows of a field over the whole sheet are laid out from. None where a cut took the panel.
    pub(crate) fn rows_corner(&self) -> Result<Option<Vec2>> {
        let dev = self.develop().map_err(|e| DocError::Invalid(e.to_string()))?;
        let panel = self.places.iter().position(|p| *p == Some(self.flat)).and_then(|i| dev.panels.get(i)?.as_ref());
        Ok(panel.and_then(|p| lower_left(&crate::sheet_surface_cuts::loop_box(&p.region.outer))))
    }

    /// The lower left corner, as the flat is read, of what field `p` spans: the whole flat, or its
    /// outline's part of it.
    pub(crate) fn field_corner(&self, p: &SheetPerforation) -> Option<Vec2> {
        lower_left(&crate::sheet::perforated_box(&self.regions, &self.zones_before(p.feature), p.outline.as_deref()))
    }

    /// The corner that the start of field `p`'s rows is measured from: that of its outline, or for a
    /// field over the whole sheet that of the panel the flat is taken from.
    fn start_corner(&self, p: &SheetPerforation) -> Result<Option<Vec2>> {
        if p.outline.is_some() { Ok(self.field_corner(p)) } else { self.rows_corner() }
    }

    /// Where the rows of a new field `p` lie in the flat: the first hole is margin clear of the
    /// point `start` along and across the rows from the field's corner (see
    /// [`Self::start_corner`]). With no `start` (a design from before fields kept one, until it is
    /// opened) they start from the lower left corner of what the field spans.
    pub(crate) fn perforation_rows(&self, p: &SheetPerforation, start: Option<[f64; 2]>) -> Result<PerforationRows> {
        let corner = match start {
            Some([u, v]) => self.start_corner(p)?.map(|c| c + Vec2::new(u, v)),
            None => None,
        };
        let clear = p.diameter / 2.0 + p.margin;
        let read = corner
            .or_else(|| self.field_corner(p))
            .map_or(PerforationRows::default(), |c| PerforationRows { at: c + Vec2::new(clear, clear), ..PerforationRows::default() });
        Ok(read.moved(as_read))
    }

    /// The start (see [`Self::perforation_rows`]) that lays the rows of field `feature`, made on this
    /// sheet with none, where the lower left corner of the finished flat `last` had them. Read along
    /// and across the rows, so it holds whichever panel either flat is taken from. None where the
    /// field, or a corner, is gone.
    pub(crate) fn start_as_before(&self, last: &SurfaceSheet, feature: u64) -> Option<[f64; 2]> {
        let made = self.perforations.iter().find(|p| p.feature == feature)?;
        let now = last.perforations.iter().find(|p| p.feature == feature)?;
        let clear = now.diameter / 2.0 + now.margin;
        let first = as_read(last.field_corner(now)? + Vec2::new(clear, clear));
        // The place of that first hole in the rows: along them, and across.
        let rows = Rigid2::onto(now.rows.at, now.rows.along, Vec2::ZERO, Vec2::X)?;
        let turned_over = rows.vector(now.rows.across).y < 0.0;
        let off = if turned_over { as_read(rows.point(first)) } else { rows.point(first) };
        let Vec2 { x, y } = self.field_corner(made)? - self.start_corner(made).ok()?? + off;
        Some([x, y])
    }

    /// Takes the flat from the panel placed at `flat`, held at its point `held`. Each perforation field stays where it is on
    /// the sheet: its rows and its outline go with the flat.
    pub(crate) fn take_flat_from(&mut self, flat: Rigid3, held: Vec2) {
        let taken_from = self.places.iter().position(|p| *p == Some(self.flat));
        let laid = |s: &Self| s.develop().ok()?.placements.get(taken_from?).copied().flatten();
        let before = laid(self);
        self.flat = flat;
        self.held = Some(held);
        let (Some(before), Some(after)) = (before, laid(self)) else { return };
        let moved = before.inverse().then(&after);
        for p in &mut self.perforations {
            p.rows = p.rows.moved(|q| moved.point(q));
            if let Some(outline) = &mut p.outline {
                *outline = outline.iter().map(|r| moved.region(r)).collect();
            }
        }
    }
}

/// A point of the flat as the flat is read, or one of that in the flat (see [`SurfaceSheet::shown`]).
fn as_read(p: Vec2) -> Vec2 {
    Vec2::new(p.x, -p.y)
}

/// The lower left corner, as the flat is read, of the box `b` in the flat.
fn lower_left(b: &Aabb2) -> Option<Vec2> {
    (b.min.x <= b.max.x && b.min.y <= b.max.y).then(|| as_read(Vec2::new(b.min.x, b.max.y)))
}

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

/// Every hole of `sk`'s fields in the developed flat.
fn flat_holes(sk: &SurfaceSheet) -> Vec<FlatHole> {
    sk.perforations
        .iter()
        .flat_map(|p| {
            sk.perforation_holes(p).into_iter().enumerate().map(move |(index, centre)| FlatHole {
                feature: p.feature,
                index,
                model: p.model,
                centre,
                radius: p.diameter / 2.0,
            })
        })
        .collect()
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
    for p in &sk.perforations {
        if !([p.diameter, p.pitch, p.margin].iter().all(|v| v.is_finite()) && p.diameter > 0.0 && p.pitch > p.diameter && p.margin >= 0.0) {
            return Err(invalid());
        }
    }
    let mut holes = flat_holes(sk);
    if holes.is_empty() {
        return Ok(Vec::new());
    }
    // Laid out flat with nothing cut into the solid, the sheet needs no development.
    let dev = match !sk.unfolded || holes.iter().any(|h| h.model) {
        true => Some(sk.develop().map_err(|e| DocError::Invalid(e.to_string()))?),
        false => None,
    };
    // The body has the holes cut into it: only the others come off its measure.
    if let Some(dev) = dev.as_ref().filter(|_| holes.iter().any(|h| h.model)) {
        let cut: HashSet<(u64, usize)> = modelled_holes(sk, dev, &[])?.into_iter().map(|h| (h.feature, h.index)).collect();
        holes.retain(|h| !cut.contains(&(h.feature, h.index)));
    }
    let circles: Vec<(Vec2, f64)> = holes.iter().map(|h| (h.centre, h.radius)).collect();
    // Laid out flat, the flat is one plane, the sheet's own flat frame (never a panel's, which a
    // cut can take away): every hole is a cylinder through it.
    let masses = match dev.filter(|_| !sk.unfolded) {
        None => solidcraft_feature_sheet_metal::flat_hole_masses(&sk.flat, &circles, t),
        Some(dev) => {
            let (panels, material, bends) = hole_sheet(sk, &dev, true)?;
            solidcraft_feature_sheet_metal::hole_masses(&panels, &material, &bends, &circles, t)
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
    use crate::sheet::{BendReliefShape, PolyRegion, ReliefShape};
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
        let conv = convert_surfaces(
            &mb,
            &|_| Ok(rule),
            &[Vec3::new(0.0, 0.0, 50.0)],
            SheetFaces::Sheet { face: None, skip: &[], keep_radii: false },
            &[],
            false,
            &IDENTITY,
        )
        .unwrap();
        let (mut sheet, _) = SurfaceSheet::converted("PerfBracket", "T1", &conv, 1, &crate::naming::face_names(&mb)).unwrap();
        let mut perf = SheetPerforation {
            feature: 10,
            diameter: 4.0,
            pitch: 10.0,
            margin: 3.0,
            square: true,
            rows: PerforationRows::default(),
            outline: None,
            model: false,
        };
        sheet.perforation_joints.push((10, sheet.sheet.joints.len()));
        perf.rows = sheet.perforation_rows(&perf, Some([0.0, 0.0])).unwrap();
        sheet.perforations.push(perf.clone());

        let expected_holes = sheet.perforation_holes(&perf).len();
        assert!(expected_holes > 20, "expected >20 perforation holes, got {expected_holes}");
        let shown = sheet.shown();
        assert_eq!(shown.perforation_holes(&shown.perforations[0]).len(), expected_holes, "the flat as it is read has the same holes");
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
        let conv =
            convert_surfaces(&mb, &|_| Ok(rule), &[], SheetFaces::Sheet { face: None, skip: &[], keep_radii: false }, &[], false, &IDENTITY).unwrap();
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
        let mut perf = SheetPerforation {
            feature: 10,
            diameter: 2.0,
            pitch: 5.0,
            margin: 1.0,
            square: true,
            rows: PerforationRows::default(),
            outline: None,
            model: true,
        };
        sheet.perforation_joints.push((10, sheet.sheet.joints.len()));
        perf.rows = sheet.perforation_rows(&perf, Some([0.0, 0.0])).unwrap();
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

    /// A field cut into the solid makes the build lay out the holes of every field of the sheet. A field over the hole limit is
    /// refused by the build itself, before any hole is laid out, with the limit's message.
    #[test]
    fn a_field_over_the_hole_limit_is_refused_by_the_build_before_its_holes_are_laid_out() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let plate = Region2 { outer: rect(0.0, 0.0, 100.0, 60.0), holes: Vec::new() };
        let solid = extrude(&Plane::XY, std::slice::from_ref(&plate), 0.0, 1.0).unwrap().remove(0);
        let mb = ModelBody::new("Plate".into(), solid, 1);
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
        let conv =
            convert_surfaces(&mb, &|_| Ok(rule), &[], SheetFaces::Sheet { face: None, skip: &[], keep_radii: false }, &[], false, &IDENTITY).unwrap();
        let (mut sheet, _) = SurfaceSheet::converted("Plate", "T1", &conv, 1, &crate::naming::face_names(&mb)).unwrap();
        let field = |feature, diameter, pitch, model| SheetPerforation {
            feature,
            diameter,
            pitch,
            margin: 0.5,
            square: true,
            rows: PerforationRows::default(),
            outline: None,
            model,
        };
        // A small field cut into the solid, and an annotation field of about 10.4 million holes.
        sheet.perforations.push(field(10, 2.0, 20.0, true));
        sheet.perforations.push(field(11, 0.02, 0.024, false));
        sheet.perforation_joints.push((10, sheet.sheet.joints.len()));
        sheet.perforation_joints.push((11, sheet.sheet.joints.len()));
        let refusal = sheet.build().expect_err("a field over the limit is refused");
        assert!(refusal.to_string().contains("too many holes for one sheet"), "{refusal}");
        // The same sheet without the field over the limit builds.
        sheet.perforations.pop();
        assert!(sheet.build().is_ok());
    }
}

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
//! A body linked from a design carries what the holes take off it there ([`HolesTakenOff`]), and
//! comes off what it measures the same way ([`PerforationHoles`]).

use std::collections::HashSet;

use cad_values::{Loop2, Region2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_feature_sheet_metal::{Development, HoleBend, HoleMass, HolePanel, HoleRefusal, Surface};
use solidcraft_geom::inertia::{self, Tensor3};
use solidcraft_geom::prelude::*;

use crate::{DocError, ModelBody, Result, SurfaceSheet};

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

/// What the perforation holes a body does not have take off what it measures, as one: their
/// volume, the area their walls add to the body's faces less the area they open in them, their
/// centroid, and their inertia about it at unit density, in the body's frame. A body linked from
/// a design carries it from there, where its sheet's holes come off it (`Feature::link_holes`),
/// so it weighs what it weighs in its design.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HolesTakenOff {
    pub volume: f64,
    pub area: f64,
    pub centroid: Vec3,
    pub inertia: Tensor3,
}

impl HolesTakenOff {
    /// Whether it can be what holes take off a body: every number is one, and there is a volume.
    pub fn is_readable(&self) -> bool {
        self.volume.is_finite()
            && self.volume > 0.0
            && self.area.is_finite()
            && self.centroid.is_finite()
            && self.inertia.iter().flatten().all(|v| v.is_finite())
    }

    /// The same holes where the rigid motion `m` takes them; `None` when `m` is not one.
    pub(crate) fn moved(&self, m: &crate::Mat) -> Option<Self> {
        if !crate::eval::placed_mesh::proper_rigid(m) {
            return None;
        }
        let rotation = [0, 1, 2].map(|r| [0, 1, 2].map(|c| m[c][r]));
        Some(Self { centroid: crate::apply_point(m, self.centroid), inertia: inertia::transformed(&self.inertia, &rotation), ..*self })
    }
}

/// The holes perforation fields leave out of a body, which come off what it measures: those of
/// the fields of its own sheet, or what it carries from the design it is linked from.
#[derive(Clone, Copy, Debug)]
pub enum PerforationHoles<'a> {
    /// The fields of the body's sheet.
    Sheet(&'a SurfaceSheet),
    /// What the body, named first, carries.
    Carried(&'a str, &'a HolesTakenOff),
}

impl<'a> PerforationHoles<'a> {
    /// The holes that come off what `b` measures, a body that the sheets in `sheets` know as
    /// `name`: those of its sheet's fields, or what it carries. `None` when it has neither.
    pub fn of(sheets: &'a crate::SurfaceSheets, name: &str, b: &'a ModelBody) -> Option<Self> {
        match sheets.iter().find(|sheet| sheet.body == name && !sheet.perforations.is_empty()) {
            Some(sheet) => Some(Self::Sheet(sheet)),
            None => b.holes_taken_off.as_deref().map(|holes| Self::Carried(&b.name, holes)),
        }
    }

    fn body(&self) -> &str {
        match self {
            Self::Sheet(sheet) => &sheet.body,
            Self::Carried(name, _) => name,
        }
    }

    fn invalid(&self) -> DocError {
        DocError::Invalid(format!("invalid perforation physical properties for `{}`", self.body()))
    }

    /// Each hole as what it takes out of the body, in the body's frame at unit density.
    fn holes(&self) -> Result<Vec<HoleMass>> {
        match self {
            Self::Sheet(sheet) => hole_masses(sheet),
            Self::Carried(_, h) => Ok(vec![HoleMass { volume: h.volume, area: h.area, centroid: h.centroid, inertia: h.inertia }]),
        }
    }

    /// The holes' volume, in the body's frame.
    pub fn volume(&self) -> Result<f64> {
        Ok(self.holes()?.iter().map(|hole| hole.volume).sum())
    }

    /// Each hole as what it takes out of the body, in the frame `placement` maps the body into:
    /// its centroid, volume, the area its walls add to the body's faces less the area it opens
    /// in them, and its inertia about its centroid at unit density. Refused: a placement that
    /// scales or shears, and the holes `hole_masses` refuses.
    fn visit(&self, placement: &crate::Mat, mut visit: impl FnMut(Vec3, f64, f64, Tensor3)) -> Result<()> {
        if let Self::Sheet(sheet) = self
            && sheet.perforations.is_empty()
        {
            return Ok(());
        }
        if placement.iter().flatten().any(|v| !v.is_finite()) {
            return Err(self.invalid());
        }
        let [x, y, z] = [0, 1, 2].map(|i| Vec3::new(placement[i][0], placement[i][1], placement[i][2]));
        let rigid = placement[0][3] == 0.0
            && placement[1][3] == 0.0
            && placement[2][3] == 0.0
            && placement[3][3] == 1.0
            && [x, y, z].iter().all(|a| (a.dot(*a) - 1.0).abs() < 1e-9)
            && x.dot(y).abs() < 1e-9
            && x.dot(z).abs() < 1e-9
            && y.dot(z).abs() < 1e-9;
        if !rigid {
            return Err(DocError::Invalid("not supported yet: perforation physical properties under scale or shear".into()));
        }
        let rotation = [0, 1, 2].map(|r| [0, 1, 2].map(|c| placement[c][r]));
        for hole in self.holes()? {
            visit(crate::apply_point(placement, hole.centroid), hole.volume, hole.area, inertia::transformed(&hole.inertia, &rotation));
        }
        Ok(())
    }

    /// `measured`, the B-rep's measure of the body, with the holes taken off where `placement`
    /// puts them, `placement` mapping the body's geometry into the measurement's frame. The
    /// bounds and the topology stay as measured.
    pub fn correct_properties(&self, measured: &mut solidcraft_kernel::BodyMeasure, placement: &crate::Mat) -> Result<()> {
        let (mut removed, mut area_delta, mut moment_delta) = (0.0, 0.0, Vec3::ZERO);
        self.visit(placement, |center, volume, area, _| {
            removed += volume;
            area_delta += area;
            // From the measured centre, so that a far placement keeps its digits.
            moment_delta += (measured.centroid - center) * volume;
        })?;
        if removed == 0.0 {
            return Ok(());
        }
        let volume = measured.volume - removed;
        let area = measured.area + area_delta;
        let centroid = measured.centroid + moment_delta / volume;
        if !(volume.is_finite() && volume > 0.0 && area.is_finite() && area >= 0.0 && centroid.is_finite()) {
            return Err(self.invalid());
        }
        measured.volume = volume;
        measured.area = area;
        measured.centroid = centroid;
        Ok(())
    }

    /// `measured`, the mass properties of the body at unit density (its inertia about its
    /// centroid), with the same holes taken off as [`Self::correct_properties`] takes.
    pub fn correct_mass_properties(&self, measured: &mut solidcraft_geom::MassProperties, placement: &crate::Mat) -> Result<()> {
        let (mut removed, mut moment_delta, mut removed_inertia) = (0.0, Vec3::ZERO, [[0.0; 3]; 3]);
        self.visit(placement, |center, volume, _, own| {
            let delta = measured.centroid - center;
            removed += volume;
            moment_delta += delta * volume;
            let about_center = inertia::shifted(&own, volume, delta);
            for (row, hole) in removed_inertia.iter_mut().zip(about_center) {
                for (value, h) in row.iter_mut().zip(hole) {
                    *value += h;
                }
            }
        })?;
        if removed == 0.0 {
            return Ok(());
        }
        let volume = measured.volume - removed;
        let delta = moment_delta / volume;
        let centroid = measured.centroid + delta;
        let mut tensor = measured.inertia;
        for (row, hole) in tensor.iter_mut().zip(removed_inertia) {
            for (value, h) in row.iter_mut().zip(hole) {
                *value -= h;
            }
        }
        // From the old centre to the new one: the parallel-axis term taken back.
        let tensor = inertia::shifted(&tensor, -volume, delta);
        if !(volume.is_finite() && volume > 0.0 && centroid.is_finite() && tensor.iter().flatten().all(|v| v.is_finite())) {
            return Err(DocError::Invalid(format!("invalid perforation inertia for `{}`", self.body())));
        }
        measured.volume = volume;
        measured.centroid = centroid;
        measured.inertia = tensor;
        Ok(())
    }

    /// What the holes take off the body, as one, in the frame `placement` maps the body into:
    /// what a link carries of it ([`HolesTakenOff`]). `None` when there are none.
    pub fn taken_off(&self, placement: &crate::Mat) -> Result<Option<HolesTakenOff>> {
        let mut holes: Vec<(Vec3, f64, f64, Tensor3)> = Vec::new();
        self.visit(placement, |center, volume, area, own| holes.push((center, volume, area, own)))?;
        let Some(&(first, ..)) = holes.first() else { return Ok(None) };
        let volume: f64 = holes.iter().map(|hole| hole.1).sum();
        let area: f64 = holes.iter().map(|hole| hole.2).sum();
        // From the first hole's centre, so that a far placement keeps its digits.
        let moment = holes.iter().fold(Vec3::ZERO, |sum, (center, v, ..)| sum + (*center - first) * *v);
        let centroid = first + moment / volume;
        let mut taken = [[0.0; 3]; 3];
        for (center, v, _, own) in &holes {
            for (row, hole) in taken.iter_mut().zip(inertia::shifted(own, *v, centroid - *center)) {
                for (value, h) in row.iter_mut().zip(hole) {
                    *value += h;
                }
            }
        }
        let taken = HolesTakenOff { volume, area, centroid, inertia: taken };
        if !taken.is_readable() {
            return Err(self.invalid());
        }
        Ok(Some(taken))
    }
}

impl crate::ModelState {
    /// The holes that come off what `b` measures, `b` one of this state's bodies or a placed
    /// copy of one ([`PerforationHoles::of`], by the name of its definition).
    pub fn perforation_holes<'a>(&'a self, b: &'a ModelBody) -> Option<PerforationHoles<'a>> {
        PerforationHoles::of(&self.surface_sheets, b.definition_name(), b)
    }

    /// What maps the geometry of the definition of `b` into `b`'s, `b` one of this state's bodies
    /// or a placed copy of one: a body transfer moves a body and what it says of its holes
    /// together, so only the placement since the definition is left to apply to them.
    pub fn placed_from_definition(&self, b: &ModelBody) -> Result<crate::Mat> {
        let name = b.definition_name();
        let definition = self.body(name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?;
        let inverse = crate::mat_inverse(&definition.source_transform)
            .ok_or_else(|| DocError::Invalid(format!("invalid placement of the definition of `{}`", b.name)))?;
        Ok(crate::mat_mul(&b.source_transform, &inverse))
    }

    /// What the holes that come off what `b` measures take off it, as one, in `b`'s frame (see
    /// [`Self::perforation_holes`], [`Self::placed_from_definition`]): what a link to the design
    /// carries. `None` when it has none.
    pub fn holes_taken_off(&self, b: &ModelBody) -> Result<Option<HolesTakenOff>> {
        let Some(holes) = self.perforation_holes(b) else { return Ok(None) };
        holes.taken_off(&self.placed_from_definition(b)?)
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use cad_values::{Plane, Vec3};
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

    /// A 100 x 60 x 2 plate with a square field of 3 mm holes every 10 mm, 3.5 mm clear of its
    /// edges: centres 1.5 + 3.5 = 5 in from them, x = 5, 15, ..., 95 and y = 5, ..., 55, 60 holes
    /// set symmetrically about the plate's centre (50, 30, 1), whichever way the flat is read.
    /// Taken off as one ([`HolesTakenOff`], what a link carries), they are, by hand, with
    /// v = pi r^2 t = 4.5 pi for each hole: 60 v = 270 pi of volume; walls of 2 pi r t = 6 pi less
    /// two caps of pi r^2 = 2.25 pi each, 1.5 pi of area each; the centroid (50, 30, 1); about it,
    /// each hole's own v (3 r^2 + t^2) / 12 = 10.75 v / 12 across and v r^2 / 2 = 1.125 v along its
    /// axis, plus v |d|^2 over the grid's offsets: sum of dx^2 = 6 x 2 (45^2 + 35^2 + 25^2 +
    /// 15^2 + 5^2) = 49500 and of dy^2 = 10 x 2 (25^2 + 15^2 + 5^2) = 17500, no product. A body
    /// carrying them comes to the same measure as the sheet that has them, and they move with it.
    #[test]
    fn what_a_link_carries_of_a_sheets_holes_takes_them_off_as_the_sheet_does() {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let plate = Region2 { outer: rect(0.0, 0.0, 100.0, 60.0), holes: Vec::new() };
        let solid = extrude(&Plane::XY, std::slice::from_ref(&plate), 0.0, 2.0).unwrap().remove(0);
        let mb = ModelBody::new("Plate".into(), solid, 1);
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
            convert_surfaces(&mb, &|_| Ok(rule), &[], SheetFaces::Sheet { face: None, skip: &[], keep_radii: false }, &[], false, &IDENTITY).unwrap();
        let (mut sheet, _) = SurfaceSheet::converted("Plate", "T1", &conv, 1, &crate::naming::face_names(&mb)).unwrap();
        let perf =
            SheetPerforation { feature: 10, diameter: 3.0, pitch: 10.0, margin: 3.5, square: true, from_right: false, outline: None, model: false };
        sheet.perforation_joints.push((10, sheet.sheet.joints.len()));
        sheet.perforations.push(perf);

        let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
        let v = 4.5 * PI;
        let own = [10.75 / 12.0 * v * 60.0, 10.75 / 12.0 * v * 60.0, 1.125 * v * 60.0];
        let want = [[own[0] + v * 17500.0, 0.0, 0.0], [0.0, own[1] + v * 49500.0, 0.0], [0.0, 0.0, own[2] + v * (49500.0 + 17500.0)]];
        let taken = PerforationHoles::Sheet(&sheet).taken_off(&IDENTITY).unwrap().unwrap();
        assert!(near(taken.volume, 60.0 * v), "{taken:?}");
        assert!(near(taken.area, 60.0 * 1.5 * PI), "{taken:?}");
        assert!(taken.centroid.dist(Vec3::new(50.0, 30.0, 1.0)) < 1e-9, "{taken:?}");
        let scale = want.iter().flatten().fold(1.0_f64, |m, w| m.max(w.abs()));
        for (got, want) in taken.inertia.iter().flatten().zip(want.iter().flatten()) {
            assert!((got - want).abs() <= 1e-9 * scale, "{:?}", taken.inertia);
        }

        // The plate's own measure, by hand: 12000 mm^3, 2 x 6000 + 2 x 320 mm^2, its centre, and a
        // box's inertia, V (b^2 + c^2) / 12 about each axis.
        let box_inertia = |a: f64, b: f64, c: f64| {
            [[12000.0 * (b * b + c * c) / 12.0, 0.0, 0.0], [0.0, 12000.0 * (a * a + c * c) / 12.0, 0.0], [0.0, 0.0, 12000.0 * (a * a + b * b) / 12.0]]
        };
        let measured = solidcraft_kernel::measure(&sheet.build().unwrap()).unwrap();
        let carried = PerforationHoles::Carried("Plate", &taken);
        let (mut by_sheet, mut by_link) = (measured.clone(), measured);
        PerforationHoles::Sheet(&sheet).correct_properties(&mut by_sheet, &IDENTITY).unwrap();
        carried.correct_properties(&mut by_link, &IDENTITY).unwrap();
        for m in [&by_sheet, &by_link] {
            assert!(near(m.volume, 12000.0 - 270.0 * PI), "{}", m.volume);
            assert!(near(m.area, 12640.0 + 90.0 * PI), "{}", m.area);
            assert!(m.centroid.dist(Vec3::new(50.0, 30.0, 1.0)) < 1e-9, "{:?}", m.centroid);
        }
        let plate_mass =
            solidcraft_geom::MassProperties { volume: 12000.0, centroid: Vec3::new(50.0, 30.0, 1.0), inertia: box_inertia(100.0, 60.0, 2.0) };
        let (mut by_sheet, mut by_link) = (plate_mass, plate_mass);
        PerforationHoles::Sheet(&sheet).correct_mass_properties(&mut by_sheet, &IDENTITY).unwrap();
        carried.correct_mass_properties(&mut by_link, &IDENTITY).unwrap();
        for m in [&by_sheet, &by_link] {
            assert!(near(m.volume, 12000.0 - 270.0 * PI) && m.centroid.dist(Vec3::new(50.0, 30.0, 1.0)) < 1e-9, "{m:?}");
            for ((got, plate), holes) in m.inertia.iter().flatten().zip(plate_mass.inertia.iter().flatten()).zip(want.iter().flatten()) {
                assert!((got - (plate - holes)).abs() <= 1e-6, "{:?}", m.inertia);
            }
        }

        // Turned a quarter about z and moved: what is carried moves as the sheet's holes are placed.
        let turned: crate::Mat = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [7.0, -3.0, 11.0, 1.0]];
        let placed = PerforationHoles::Sheet(&sheet).taken_off(&turned).unwrap().unwrap();
        let moved = taken.moved(&turned).unwrap();
        assert!(near(moved.volume, placed.volume) && moved.centroid.dist(placed.centroid) < 1e-9, "{moved:?} {placed:?}");
        assert!(moved.centroid.dist(Vec3::new(7.0 - 30.0, -3.0 + 50.0, 12.0)) < 1e-9, "{moved:?}");
        for (a, b) in moved.inertia.iter().flatten().zip(placed.inertia.iter().flatten()) {
            assert!((a - b).abs() <= 1e-6, "{moved:?} {placed:?}");
        }
        assert_eq!(
            taken.moved(&[[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [0.0, 0.0, 0.0, 1.0]]),
            None,
            "a scale is no motion"
        );

        // Kept in a design as it is, and refused unreadable.
        let saved: HolesTakenOff = serde_json::from_value(serde_json::to_value(taken).unwrap()).unwrap();
        assert_eq!(saved, taken);
        assert!(taken.is_readable());
        for spoiled in [
            HolesTakenOff { volume: 0.0, ..taken },
            HolesTakenOff { area: f64::NAN, ..taken },
            HolesTakenOff { centroid: Vec3::new(f64::INFINITY, 0.0, 0.0), ..taken },
        ] {
            assert!(!spoiled.is_readable(), "{spoiled:?}");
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
            from_right: false,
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

//! Whether a sheet, folded, runs through itself (#28885): a flange too long or too steep for the
//! part comes down through a wall it is not joined to, and no folding makes that.

use solidcraft_feature_sheet_metal::Surface;
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{Body, BoolOp};
use solidcraft_values::{Region2, Seg2, Vec3};

use crate::sheet::FlatWork;
use crate::sheet_surface::{Piece, PieceSource};
use crate::{Feature, FeatureKind, ModelState, Result, SurfaceSheet};

/// What a flange, a path flange and a hem say of metal that, folded, runs through the sheet.
pub const RUNS_THROUGH: &str = "runs through another part of the sheet";

/// Evaluates the sheet metal feature `f` by `eval`. Where it folds metal off a sheet and that metal,
/// folded, runs through the sheet, the feature's warning says where. It is built as asked: what
/// gives way is the designer's choice.
pub(crate) fn watched(
    f: &Feature,
    st: &mut ModelState,
    warning: &mut Option<String>,
    eval: impl FnOnce(&mut ModelState, &mut Option<String>) -> Result<()>,
) -> Result<()> {
    let what = match f.kind {
        FeatureKind::SheetFlange { .. } => "flange",
        FeatureKind::SheetPath { .. } => "path flange",
        FeatureKind::SheetHem { .. } => "hem",
        _ => return eval(st, warning),
    };
    // A sheet the feature starts comes after these.
    let before: Vec<usize> = st.surface_sheets.iter().map(|s| s.sheet.panels.len()).collect();
    eval(st, warning)?;
    for (sheet, first) in st.surface_sheets.iter().zip(before) {
        if let Some(at) = sheet.runs_through(first) {
            let near =
                crate::kernel::warned_at(format!("({:.3}, {:.3}, {:.3})", at.x, at.y, at.z), crate::kernel::failure::location::Site::point(at));
            crate::eval::append_warning(warning, format!("folded, this {what} {RUNS_THROUGH} near {near}: make it shorter or turn it away"));
        }
    }
    Ok(())
}

/// How thin (mm) metal shared by two pieces of a sheet `t` thick may be and still be a face on a
/// face.
pub(crate) fn touch(t: f64) -> f64 {
    (t * 1e-3).max(1e-6)
}

/// A box round the metal `a` and `b` share, where it spans more than `touch` across every
/// direction (a face on a face shares none).
pub(crate) fn shared(a: &Body, b: &Body, touch: f64) -> Result<Option<Aabb3>> {
    let Some(common) = solidcraft_kernel::boolean(a, b, BoolOp::Intersect)? else { return Ok(None) };
    let mass = solidcraft_kernel::measure_mass(&common)?;
    let size = mass.bbox.size();
    Ok((mass.volume > 0.0 && size.x.min(size.y).min(size.z) > touch).then_some(mass.bbox))
}

/// A flat panel or a bend of a folded sheet as the quick look sees it: the panels it belongs to,
/// points whose hull holds it, and the ways its faces and straight edges face.
struct Hull {
    piece: Piece,
    panels: [usize; 2],
    points: Vec<Vec3>,
    ways: Vec<Vec3>,
}

impl SurfaceSheet {
    /// Where, folded, the sheet's panels from `first` on, or the bends that hold them, run through
    /// a panel or a bend they are not joined to: the middle of the metal the two share. Pieces of
    /// one panel, and panels a joint joins, keep clear by their joint's own rules and are not
    /// looked at; nor are panels on curved surfaces. The hulls of the pieces are looked at first,
    /// and the sheet is laid out again, and two pieces built, only where two hulls meet.
    pub(crate) fn runs_through(&self, first: usize) -> Option<Vec3> {
        if self.unfolded || first >= self.sheet.panels.len() {
            return None;
        }
        let t = self.thickness;
        let touch = touch(t);
        let dev = self.develop().ok()?;
        let fold = crate::sheet_surface_convert::fold_onto(&self.sheet, &dev, &self.places).ok()?;
        let mut hulls: Vec<Hull> = Vec::new();
        for (i, flat) in dev.panels.iter().enumerate() {
            let (Some(flat), Some(Some(at)), Some(Some(frame))) = (flat, dev.placements.get(i), fold.places.get(i)) else { continue };
            if !matches!(self.sheet.panels.get(i)?.surface, Surface::Plane) {
                continue;
            }
            let outer = at.inverse().region(&flat.region).outer;
            let points = outer.polyline(touch).into_iter().flat_map(|p| [0.0, t].map(|z| frame.point(Vec3::new(p.x, p.y, z)))).collect();
            let square = outer.segs.iter().filter_map(|s| match s {
                Seg2::Line { a, b } => Some((*b - *a).perp()),
                _ => None,
            });
            let ways = std::iter::once(frame.z).chain(square.map(|n| frame.vector(Vec3::new(n.x, n.y, 0.0)))).collect();
            hulls.push(Hull { piece: Piece::Panel(i), panels: [i, i], points, ways });
        }
        for (k, zone) in dev.zones.iter().enumerate() {
            let Some(bent) = fold.bends.get(zone.joint).copied().flatten() else { continue };
            // A box round the bend, along it and square to its first panel.
            let frame = bent.frame();
            let back = frame.inverse();
            let b = crate::sheet_surface_features::bent_box(&bent, &zone.region, t, |p| back.point(p));
            if b.is_empty() {
                continue;
            }
            let mut points = Vec::with_capacity(8);
            for x in [b.min.x, b.max.x] {
                for y in [b.min.y, b.max.y] {
                    points.extend([b.min.z, b.max.z].map(|z| frame.point(Vec3::new(x, y, z))));
                }
            }
            hulls.push(Hull { piece: Piece::Zone(k), panels: zone.panels, points, ways: vec![frame.x, frame.y, frame.z] });
        }
        let joined =
            |a: usize, b: usize| a == b || self.sheet.joints.iter().any(|j| [j.a.panel, j.b.panel] == [a, b] || [j.a.panel, j.b.panel] == [b, a]);
        let new = |h: &Hull| h.panels.iter().any(|p| *p >= first);
        let mut meet: Vec<(Piece, Piece)> = Vec::new();
        for (k, a) in hulls.iter().enumerate().filter(|(_, h)| new(h)) {
            // Two new pieces are looked at once.
            for (_, b) in hulls.iter().enumerate().filter(|(l, h)| *l < k || !new(h)) {
                let kin = a.panels.iter().any(|p| b.panels.iter().any(|q| joined(*p, *q)));
                if !kin && !solidcraft_math::parted::parted(&a.points, &b.points, &[a.ways.as_slice(), &b.ways].concat(), touch) {
                    meet.push((a.piece, b.piece));
                }
            }
        }
        if meet.is_empty() {
            return None;
        }
        // As they are built: less their trims, the reliefs and the sheet's cuts.
        let flat = crate::sheet_surface::pieces(&dev, &[], &[], &mut FlatWork::new()).ok()?.geometry;
        let metal = |piece: Piece| {
            let own: Vec<(Piece, Region2)> = flat.iter().filter(|(p, _)| *p == piece).cloned().collect();
            let source = PieceSource { geometry: &own, origins: &[] };
            let built = crate::sheet_surface_fold::solid(&dev, &fold, t, source, &[], &[], &mut FlatWork::new(), &|_, _| None);
            built.ok().map(|(body, _)| body)
        };
        meet.into_iter().find_map(|(a, b)| shared(&metal(a)?, &metal(b)?, touch).ok().flatten().map(|common| common.center()))
    }
}

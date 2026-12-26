//! References from a feature to the rest of the design: the sketches it is built from (by id),
//! the features it names (patterned and mirrored features and construction planes by id since
//! #1134, construction axes and points since #28953; frame corner members, still by name) and the bodies it
//! works on (by name). The walk (`crate::walk`) is behind
//! `input_sketches`, `remap_refs` and `remap_bodies`.

use std::collections::BTreeMap;

use crate::walk::Walk;
use crate::{BodyName, Document, FeatureId, FeatureKind, FeatureName, PathEntry, PatternKind, SketchId, SweepRail};

/// A reference a feature holds: `S` is `&SketchId` or `&mut SketchId`, and so on. `Feature`
/// carries a feature id (pattern and mirror seeds, construction planes, axes and points);
/// `FeatureName` carries a feature name, for the references that are still keyed by name (frame
/// corner members).
pub(crate) enum Ref<S, F, N, B> {
    Sketch(S),
    Feature(F),
    FeatureName(N),
    Body(B),
}

impl Document {
    /// A Break or Trim cut curve `curve` of sketch `sketch` into `pieces`: every feature that
    /// lists the curve now lists all of them.
    pub fn follow_split_curve(&mut self, sketch: u64, curve: &str, pieces: &[String]) {
        let changed: Vec<(u64, FeatureKind)> = self
            .features
            .iter()
            .filter_map(|f| {
                let mut kind = f.kind.clone();
                kind.follow_split_curve(sketch, curve, pieces);
                (kind != f.kind).then_some((f.id, kind))
            })
            .collect();
        for (id, kind) in changed {
            if let Some(f) = self.feature_mut(id) {
                f.kind = kind;
            }
        }
    }
}

impl FeatureKind {
    /// The sheet metal body that a feature working on one sheet names, `Some(None)` where it leaves
    /// it to its pick. `None` for another feature, and for a tab, a bead and a corner join, which
    /// find their sheet by trying each.
    pub(crate) fn sheet_body(&self) -> Option<&Option<BodyName>> {
        match self {
            FeatureKind::SheetFlange { body, .. }
            | FeatureKind::SheetHem { body, .. }
            | FeatureKind::SheetPath { body, .. }
            | FeatureKind::SheetFold { body, .. }
            | FeatureKind::SheetJog { body, .. }
            | FeatureKind::SheetPerforate { body, .. }
            | FeatureKind::SheetUnfold { body, .. } => Some(body),
            _ => None,
        }
    }

    /// [`Self::sheet_body`], to change.
    pub(crate) fn sheet_body_mut(&mut self) -> Option<&mut Option<BodyName>> {
        match self {
            FeatureKind::SheetFlange { body, .. }
            | FeatureKind::SheetHem { body, .. }
            | FeatureKind::SheetPath { body, .. }
            | FeatureKind::SheetFold { body, .. }
            | FeatureKind::SheetJog { body, .. }
            | FeatureKind::SheetPerforate { body, .. }
            | FeatureKind::SheetUnfold { body, .. } => Some(body),
            _ => None,
        }
    }

    /// A Break or Trim cut curve `curve` of sketch `sketch` into `pieces` (in order along it):
    /// every list of curves that names it names all the pieces instead, so a path, a wall or a
    /// sheet drawn along it keeps its whole run.
    fn follow_split_curve(&mut self, sketch: u64, curve: &str, pieces: &[String]) {
        let ids = |of: u64, list: &mut Vec<String>| {
            if of == sketch
                && let Some(i) = list.iter().position(|c| c == curve)
            {
                list.splice(i..=i, pieces.iter().cloned());
            }
        };
        let entries = |path_sketch: SketchId, list: &mut Vec<PathEntry>| {
            let found = list.iter().position(|e| {
                let (of, c) = e.split(path_sketch);
                of.0 == sketch && c == curve
            });
            if let Some(i) = found {
                let new: Vec<PathEntry> = match list.get(i) {
                    Some(PathEntry::OfSketch { sketch: of, .. }) => {
                        pieces.iter().map(|c| PathEntry::OfSketch { sketch: *of, curve: c.clone() }).collect()
                    }
                    _ => pieces.iter().map(|c| PathEntry::OfPathSketch(c.clone())).collect(),
                };
                list.splice(i..=i, new);
            }
        };
        let rails = |rails: &mut Vec<SweepRail>| {
            for r in rails {
                entries(r.sketch, &mut r.curves);
            }
        };
        match self {
            FeatureKind::Extrude { sketch: s, thin: Some(thin), .. } => ids(s.0, &mut thin.curves),
            FeatureKind::Loft { rails: r, centerline, .. } => {
                rails(r);
                if let Some(line) = centerline {
                    entries(line.sketch, &mut line.curves);
                }
            }
            FeatureKind::Sweep { path_sketch, path, rails: r, .. } => {
                entries(*path_sketch, path);
                rails(r);
            }
            FeatureKind::SurfaceSweep { sketch: s, curves, path_sketch, path, rails: r, .. } => {
                ids(s.0, curves);
                ids(path_sketch.0, path);
                rails(r);
            }
            FeatureKind::Pipe { path_sketch, path, .. } | FeatureKind::Pattern { pattern: PatternKind::Path { path_sketch, path, .. }, .. } => {
                ids(path_sketch.0, path)
            }
            FeatureKind::SolidSweep { path_sketch: Some(path_sketch), path, .. } => ids(path_sketch.0, path),
            FeatureKind::Split { sketch: Some(s), line, curves, .. } => {
                if s.0 == sketch && line.as_deref() == Some(curve) {
                    // `line` stays one of the pieces; the others join its chain.
                    let mut rest = pieces.to_vec();
                    if let Some(i) = rest.iter().position(|p| p == curve) {
                        rest.remove(i);
                    } else if !rest.is_empty() {
                        *line = Some(rest.remove(0));
                    } else if !curves.is_empty() {
                        *line = Some(curves.remove(0));
                    }
                    curves.extend(rest);
                } else {
                    ids(s.0, curves);
                }
            }
            FeatureKind::Rib { sketch: s, curves, .. }
            | FeatureKind::SheetContour { sketch: s, curves, .. }
            | FeatureKind::SheetPath { sketch: s, curves, .. }
            | FeatureKind::SheetBead { sketch: s, curves, .. }
            | FeatureKind::SurfaceExtrude { sketch: s, curves, .. }
            | FeatureKind::SurfaceRevolve { sketch: s, curves, .. } => ids(s.0, curves),
            // A loop of three or four sides. A bridge between two curves can't take a side in
            // pieces, so it is left as it is.
            FeatureKind::SurfaceBoundary { sketch: s, curves, orders, .. } if curves.len() >= 3 => {
                if s.0 == sketch
                    && orders.len() == curves.len()
                    && let Some(i) = curves.iter().position(|c| c == curve)
                    && let Some(order) = orders.get(i).copied()
                {
                    orders.splice(i..=i, pieces.iter().map(|_| order));
                }
                ids(s.0, curves);
            }
            FeatureKind::SurfaceNetwork { u, v, .. } => {
                for c in u.iter_mut().chain(v) {
                    if let Some(s) = c.sketch {
                        ids(s.0, &mut c.curves);
                    }
                }
            }
            FeatureKind::SurfaceLoft { sections, rails: r, centerline, .. } => {
                for section in sections {
                    ids(section.sketch.0, &mut section.curves);
                }
                rails(r);
                if let Some(line) = centerline {
                    entries(line.sketch, &mut line.curves);
                }
            }
            FeatureKind::SurfaceTrim { curves: Some(t), .. } => ids(t.sketch.0, &mut t.curves),
            // A T-spline side along sketch curves keeps its whole run: the pieces take the cut
            // curve's place, and the kernel puts them end to end.
            FeatureKind::SurfaceTspline { attached, .. } => {
                for a in attached {
                    if let crate::tspline_surface::AttachTo::Curves { curves } = &mut a.to
                        && let Some(i) = curves.iter().position(|c| c.sketch.0 == sketch && c.curve == curve)
                    {
                        let named = pieces.iter().map(|p| crate::tspline_surface::AttachedCurve { sketch: SketchId(sketch), curve: p.clone() });
                        curves.splice(i..=i, named);
                    }
                }
            }
            // Separate members would become more members; only a continuous chain stays one.
            FeatureKind::FrameMember { path_sketch: Some(s), lines, continuous: true, .. } => ids(s.0, lines),
            _ => {}
        }
    }

    /// Sketches the feature is built from (profiles, paths, points): deleting one of them
    /// deletes the feature.
    pub fn input_sketches(&self) -> Vec<u64> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| {
            if let Ref::Sketch(id) = r {
                v.push(id.0);
            }
        });
        v
    }

    /// The sketches whose deletion deletes the feature with them ([`crate::Document::delete_feature`]):
    /// its [`FeatureKind::input_sketches`], but a T-spline Surface's. Its sides only run along
    /// sketch curves: the sheet, and its hand-shaped cage, stay, and such a side asks for its curves
    /// to be picked again ([`crate::tspline_surface`]).
    pub fn deleted_with_sketches(&self) -> Vec<u64> {
        match self {
            FeatureKind::SurfaceTspline { .. } => Vec::new(),
            _ => self.input_sketches(),
        }
    }

    /// Whether the feature refers to the feature `id` (by id: a patterned or mirrored feature,
    /// the construction plane a plane is built on) or names it (`name`: a construction axis or
    /// point it is built from). Used to refuse a feature built on itself (#3567).
    pub fn names_feature(&self, id: u64, name: &str) -> bool {
        let mut found = false;
        self.walk_refs(&mut |r| match r {
            Ref::Feature(x) => found |= x.0 == id,
            Ref::FeatureName(n) => found |= n.as_ref() == name,
            _ => {}
        });
        found
    }

    /// Bodies the feature works on (by name).
    pub fn input_bodies(&self) -> Vec<String> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| {
            if let Ref::Body(name) = r {
                v.push(name.as_ref().to_string());
            }
        });
        v
    }

    /// Sketches and features referenced by ID (`SketchId` / `FeatureId`).
    pub fn referenced_features(&self) -> Vec<u64> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| match r {
            Ref::Sketch(id) => v.push(id.0),
            Ref::Feature(id) => v.push(id.0),
            _ => {}
        });
        v
    }

    /// Feature names referenced by name (`FeatureName`).
    pub fn referenced_feature_names(&self) -> Vec<String> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| {
            if let Ref::FeatureName(name) = r {
                v.push(name.as_ref().to_string());
            }
        });
        v
    }

    /// Point references to sketches and features (both by id) at their copies, and references
    /// that are still keyed by name at a feature's new name (`timeline.rename`).
    pub fn remap_refs(&mut self, ids: &BTreeMap<u64, u64>, names: &BTreeMap<String, String>) {
        self.walk_refs_mut(&mut |r| match r {
            Ref::Sketch(id) => {
                if let Some(n) = ids.get(&id.0) {
                    *id = SketchId(*n);
                }
            }
            Ref::Feature(id) => {
                if let Some(n) = ids.get(&id.0) {
                    *id = FeatureId(*n);
                }
            }
            Ref::FeatureName(name) => {
                if let Some(n) = names.get(name.as_ref()) {
                    *name = FeatureName(n.clone());
                }
            }
            Ref::Body(_) => {}
        });
        // The axis a revolve or coil turns about can be a line of another sketch. The feature is not
        // built from that sketch (`input_sketches`), so the walk does not list it.
        if let FeatureKind::Revolve { axis, .. } | FeatureKind::SurfaceRevolve { axis, .. } | FeatureKind::Coil { axis_ref: Some(axis), .. } = self {
            axis.remap_owner(ids);
        }
    }

    /// Point references to bodies (by name) at their copies.
    pub fn remap_bodies(&mut self, bodies: &BTreeMap<String, String>) {
        self.walk_refs_mut(&mut |r| {
            if let Ref::Body(name) = r
                && let Some(n) = bodies.get(name.as_ref())
            {
                *name = BodyName(n.clone());
            }
        });
    }
}
